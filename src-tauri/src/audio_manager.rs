//! Microphone capture manager.
//!
//! cpal::Stream is `!Send` on Windows (WASAPI handles), so the stream is
//! owned by a dedicated audio thread that receives commands over a channel;
//! the Tauri-managed state holds only Send types (pipeline Arc, metadata,
//! command sender). Always-on streams stay open between recordings for zero
//! start latency (lesson from Handy #1283). Loopback (system audio) is #5.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(not(target_os = "linux"))]
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use vd_core::audio::{AudioPipeline, CaptureConfig, DeviceInfo, Source};

#[cfg(target_os = "linux")]
use crate::linux_audio;

pub struct AudioManager {
    pub(crate) inner: Arc<Mutex<Inner>>,
    watchdog_started: Arc<AtomicBool>,
    lazy_close_started: Arc<AtomicBool>,
}

/// True while a capture session is active. Read by the global keyboard
/// hook without touching the audio lock.
pub(crate) static CAPTURE_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Whether holding Space during a recording mutes the capture. Mirrored
/// from settings so the hook never reads the settings file.
pub(crate) static HOLD_SPACE_MUTE: AtomicBool = AtomicBool::new(true);

/// Serializes the start of dictation and meeting capture without taking both
/// managers' locks in opposite order. `MEETING_ACTIVE` and `CAPTURE_ACTIVE`
/// are published before this guard is released.
static SESSION_STARTING: AtomicBool = AtomicBool::new(false);

pub(crate) struct SessionStartGuard;

impl Drop for SessionStartGuard {
    fn drop(&mut self) {
        SESSION_STARTING.store(false, Ordering::Release);
    }
}

pub(crate) fn try_begin_session_start() -> Option<SessionStartGuard> {
    SESSION_STARTING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
        .ok()
        .map(|_| SessionStartGuard)
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn capture_active() -> bool {
    CAPTURE_ACTIVE.load(Ordering::Relaxed)
}

/// Silence the capture input without stopping the session (hold-Space
/// mute). Called from the keyboard-hook worker, never from the hook.
pub(crate) fn set_capture_muted(app: &AppHandle, muted: bool) {
    let Some(am) = app.try_state::<AudioManager>() else {
        return;
    };
    let pipeline = {
        let Ok(inner) = am.inner.lock() else {
            return;
        };
        inner.pipeline.clone()
    };
    if let Some(p) = pipeline {
        if let Ok(mut pl) = p.lock() {
            pl.set_muted(muted);
        }
    }
}

pub(crate) struct Inner {
    pub sys_stop: Option<Arc<AtomicBool>>,
    pub sys_join: Option<std::thread::JoinHandle<()>>,
    pub pipeline: Option<Arc<Mutex<AudioPipeline>>>,
    /// Which source owns `pipeline`/`sys_stop`; prevents reusing a mic
    /// pipeline as system audio after a source switch.
    pub source: Option<Source>,
    pub cfg: CaptureConfig,
    pub recording: bool,
    /// Name of the device currently feeding the pipeline. Shared with the
    /// audio thread so a hot-plug fallback is visible to commands.
    pub device_name: Arc<Mutex<String>>,
    pub last_clip: Option<Vec<f32>>,
    /// Recovery session paired with `last_clip`, so transcription commits or
    /// discards only the spool of that dictation (#589).
    pub last_clip_session: Option<u64>,
    /// Silence/speech analysis of `last_clip` made before the clip was
    /// normalized. Peak normalization amplifies room noise up to ten times,
    /// which makes a click or a hum look like speech to the check that
    /// decides whether a transcript is a phantom (#663).
    pub last_clip_utterance: Option<vd_core::audio::utterance::UtteranceAnalysis>,
    pub cmd_tx: Option<std::sync::mpsc::Sender<AudioCmd>>,
    /// Set by a stream error callback or the watchdog; the audio thread
    /// rebuilds the input stream on the next available priority device.
    pub lost: Arc<AtomicBool>,
    pub level_thread_stop: Arc<AtomicBool>,
    pub last_callback_ms: Arc<AtomicU64>,
    pub last_stop_ms: Arc<AtomicU64>,
    pub muted: Option<bool>,
    /// Output volume before this session ducked it; restored on stop.
    pub duck_prev: Option<f32>,
    /// Media was paused by this session and must be resumed on stop.
    pub media_paused: bool,
    /// The 30-minute capture cap has already ended this session.
    pub limit_notified: bool,
    pub vad_enabled: bool,
    pub vad_backend: String,
    /// Monotonic session id: finish must only act on the session it saw
    /// before the tail sleep (audit 0.1.112).
    pub session: u64,
    /// Session id read by callbacks of the current audio stream. A reused
    /// always-on stream is re-armed with the new dictation's id (#589).
    pub stream_session: Arc<AtomicU64>,
    silero: Option<transcribe_cpp::VadSession>,
}

pub(crate) enum AudioCmd {
    Close,
}

impl Inner {
    fn fresh(cfg: CaptureConfig) -> Self {
        Self {
            sys_stop: None,
            sys_join: None,
            pipeline: None,
            source: None,
            cfg,
            recording: false,
            device_name: Arc::new(Mutex::new(String::new())),
            last_clip: None,
            last_clip_session: None,
            last_clip_utterance: None,
            cmd_tx: None,
            lost: Arc::new(AtomicBool::new(false)),
            level_thread_stop: Arc::new(AtomicBool::new(false)),
            last_callback_ms: Arc::new(AtomicU64::new(0)),
            last_stop_ms: Arc::new(AtomicU64::new(0)),
            muted: None,
            duck_prev: None,
            session: 0,
            stream_session: Arc::new(AtomicU64::new(0)),
            media_paused: false,
            limit_notified: false,
            vad_enabled: true,
            vad_backend: "auto".into(),
            silero: None,
        }
    }
}

impl Default for AudioManager {
    fn default() -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner::fresh(CaptureConfig::default()))),
            watchdog_started: Arc::new(AtomicBool::new(false)),
            lazy_close_started: Arc::new(AtomicBool::new(false)),
        }
    }
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Load the optional Silero VAD model from a runtime component. When absent,
/// the energy VAD remains the fallback.
pub(crate) fn silero_model_path(app: &AppHandle) -> Option<std::path::PathBuf> {
    let local = crate::paths::runtime_dir()
        .map(|d| d.join("vad"))
        .map(|d| d.join("silero-vad-v6.2-F32.gguf"));
    let app_data = app
        .path()
        .app_data_dir()
        .ok()
        .map(|d| d.join("models").join("silero-vad-v6.2-F32.gguf"));
    local
        .filter(|p| p.is_file())
        .or_else(|| app_data.filter(|p| p.is_file()))
}

pub fn init_silero_vad(app: &AppHandle) {
    let Some(path) = silero_model_path(app) else {
        log::info!("silero VAD model not installed; using energy VAD");
        return;
    };
    match transcribe_cpp::Model::load(&path) {
        Ok(model) => match model.vad_session_with(&transcribe_cpp::VadSessionOptions::default()) {
            Ok(session) => {
                if let Ok(mut inner) = app.state::<AudioManager>().inner.lock() {
                    inner.silero = Some(session);
                    log::info!("silero VAD loaded: {}", path.display());
                }
            }
            Err(e) => log::warn!("silero VAD session failed: {e}"),
        },
        Err(e) => log::warn!("silero VAD load failed: {e}"),
    }
}

#[derive(Serialize, Clone)]
pub struct MicLevel {
    pub rms: f32,
    pub peak: f32,
    pub speech: bool,
}

#[derive(Serialize, Clone)]
pub struct CaptureState {
    pub recording: bool,
    pub device: String,
    pub stream_open: bool,
    pub speech: bool,
}

/// Speech segments for long-form chunk planning (#142). Uses the already
/// loaded Silero VAD; `None` when it is unavailable, so callers fall back to
/// the energy-based boundary.
pub(crate) fn vad_segments(manager: &AudioManager, samples: &[f32]) -> Option<Vec<(usize, usize)>> {
    // Run the model outside the audio lock: a 30-minute clip must not block
    // capture_state, start/stop or the status writer.
    let mut vad = {
        let mut inner = manager.inner.lock().ok()?;
        inner.silero.take()?
    };
    let result = vad.run(samples, &transcribe_cpp::VadOptions::default());
    if let Ok(mut inner) = manager.inner.lock() {
        inner.silero = Some(vad);
    }
    let result = result.ok()?;
    Some(
        result
            .segments
            .into_iter()
            .map(|s| (s.start_sample.max(0) as usize, s.end_sample.max(0) as usize))
            .collect(),
    )
}

/// Render devices for the start/stop cue and audio feedback (#136).
#[tauri::command]
pub fn list_output_devices() -> Result<Vec<DeviceInfo>, String> {
    #[cfg(target_os = "linux")]
    {
        Ok(linux_audio::output_devices())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let host = cpal::default_host();
        let default_name = host.default_output_device().and_then(|d| d.name().ok());
        let mut out = Vec::new();
        for d in host.output_devices().map_err(|e| e.to_string())? {
            let name = d.name().map_err(|e| e.to_string())?;
            let (max_channels, default_rate) = d
                .default_output_config()
                .map(|c| (c.channels(), c.sample_rate().0))
                .unwrap_or((0, 0));
            out.push(DeviceInfo {
                is_default: default_name.as_deref() == Some(name.as_str()),
                max_channels,
                default_rate,
                name,
            });
        }
        Ok(out)
    }
}

/// Enumerating ALSA devices opens every PCM definition, so the UI must never
/// wait for it on the command thread. The short cache also keeps the setup
/// check and the Input tab from probing the same devices twice in a row.
#[tauri::command]
pub async fn list_mics() -> Result<Vec<DeviceInfo>, String> {
    tauri::async_runtime::spawn_blocking(list_mics_blocking)
        .await
        .map_err(|e| e.to_string())?
}

pub(crate) fn list_mics_blocking() -> Result<Vec<DeviceInfo>, String> {
    if let Ok(cache) = MICS_CACHE.lock() {
        if let Some((at, list)) = cache.as_ref() {
            if at.elapsed() < std::time::Duration::from_secs(3) {
                return Ok(list.clone());
            }
        }
    }
    let list = enumerate_mics()?;
    if let Ok(mut cache) = MICS_CACHE.lock() {
        *cache = Some((std::time::Instant::now(), list.clone()));
    }
    Ok(list)
}

static MICS_CACHE: Mutex<Option<(std::time::Instant, Vec<DeviceInfo>)>> = Mutex::new(None);

fn enumerate_mics() -> Result<Vec<DeviceInfo>, String> {
    #[cfg(target_os = "linux")]
    {
        Ok(linux_audio::input_devices())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let host = cpal::default_host();
        let default_name = host.default_input_device().and_then(|d| d.name().ok());
        let mut out = Vec::new();
        for d in host.input_devices().map_err(|e| e.to_string())? {
            let name = d.name().map_err(|e| e.to_string())?;
            let (max_channels, default_rate) = match d.default_input_config() {
                Ok(c) => (c.channels(), c.sample_rate().0),
                Err(e) => {
                    log::debug!("input {name}: not a capture device ({e})");
                    (0, 0)
                }
            };
            out.push(DeviceInfo {
                is_default: default_name.as_deref() == Some(name.as_str()),
                max_channels,
                default_rate,
                name,
            });
        }
        Ok(out)
    }
}

/// Ordered capture candidates: explicit device first, then the user's
/// fallback list, then the system default. Empty/duplicate names are removed.
/// Explicit `mic_device` is a strict binding: only that device is tried.
/// The priority list and the system default are used only when no explicit
/// device is selected. This prevents a disconnected selected microphone from
/// silently switching to another device mid-dictation (#357).
fn capture_candidates(explicit: Option<&str>, priority: &[String]) -> (Vec<Option<String>>, bool) {
    if let Some(name) = explicit.map(str::trim).filter(|name| !name.is_empty()) {
        return (vec![Some(name.to_string())], true);
    }
    (mic_candidates(None, priority), false)
}

/// True when the candidate list is one explicitly chosen device: a strict
/// binding must never fall back to another microphone (#357). Used on Linux
/// by the fallback over ALSA capture hints and by the tests on every platform.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn strict_capture_candidates(candidates: &[Option<String>]) -> bool {
    candidates.len() == 1 && candidates[0].is_some()
}

fn mic_candidates(primary: Option<&str>, priority: &[String]) -> Vec<Option<String>> {
    fn push(out: &mut Vec<Option<String>>, name: Option<&str>) {
        match name.map(str::trim).filter(|n| !n.is_empty()) {
            Some(name) => {
                if !out.iter().any(|c| c.as_deref() == Some(name)) {
                    out.push(Some(name.to_string()));
                }
            }
            None => {
                if !out.iter().any(Option::is_none) {
                    out.push(None);
                }
            }
        }
    }
    let mut out = Vec::new();
    if let Some(name) = primary {
        push(&mut out, Some(name));
    }
    for name in priority {
        push(&mut out, Some(name));
    }
    push(&mut out, None);
    out
}

fn available_input_names(host: &cpal::Host) -> Vec<String> {
    #[cfg(target_os = "linux")]
    {
        let _ = host;
        linux_audio::input_names()
    }
    #[cfg(not(target_os = "linux"))]
    {
        host.input_devices()
            .map(|devices| devices.filter_map(|d| d.name().ok()).collect())
            .unwrap_or_default()
    }
}

/// Highest-priority candidate that is currently enumerated. A missing
/// preferred device therefore falls through to the next fallback.
fn first_available_input(
    host: &cpal::Host,
    candidates: &[Option<String>],
) -> Result<String, String> {
    let names = available_input_names(host);
    for candidate in candidates {
        match candidate {
            Some(name) if names.iter().any(|n| n == name) => return Ok(name.clone()),
            Some(_) => {}
            None => {
                #[cfg(target_os = "linux")]
                {
                    return Ok("default".to_string());
                }
                #[cfg(not(target_os = "linux"))]
                {
                    if let Some(name) = host.default_input_device().and_then(|d| d.name().ok()) {
                        return Ok(name);
                    }
                }
            }
        }
    }
    Err("no input device available".into())
}

fn stop_mic_stream(inner: &mut Inner) {
    inner.level_thread_stop.store(true, Ordering::Relaxed);
    if let Some(tx) = inner.cmd_tx.take() {
        let _ = tx.send(AudioCmd::Close);
    }
}

fn stop_system_stream(inner: &mut Inner) {
    if let Some(stop) = inner.sys_stop.take() {
        stop.store(true, Ordering::Relaxed);
    }
    // On macOS the loopback loop wakes every 50 ms and checks the stop flag;
    // joining guarantees the old generation released ScreenCaptureKit before
    // a new capture starts. WASAPI/Linux callbacks can stay blocked in a
    // silent system stream, so they keep detaching as before.
    #[cfg(target_os = "macos")]
    if let Some(join) = inner.sys_join.take() {
        if join.thread().id() != std::thread::current().id() {
            let _ = join.join();
        }
    }
}

fn validate_capture_config(mut config: CaptureConfig) -> Result<CaptureConfig, String> {
    if !config.input_gain.is_finite() {
        return Err("input_gain must be finite".into());
    }
    if !config.vad_margin_db.is_finite() {
        return Err("vad_margin_db must be finite".into());
    }
    config.tail_ms = config.tail_ms.min(2_000);
    config.auto_stop_silence_ms = config.auto_stop_silence_ms.min(30_000);
    config.pre_roll_ms = config.pre_roll_ms.min(3_000);
    config.lazy_close_secs = config.lazy_close_secs.min(3_600);
    config.input_gain = config.input_gain.clamp(0.1, 8.0);
    config.vad_margin_db = config.vad_margin_db.clamp(1.0, 30.0);
    Ok(config)
}

pub(crate) fn start_capture(
    app: &AppHandle,
    manager: &AudioManager,
    config: CaptureConfig,
    private: bool,
) -> Result<String, String> {
    start_capture_with(app, manager, config, private, true)
}

/// Start capture without touching the dictation status file, capture-state
/// events or the recording island. Live captions own their own window and
/// must not make the app look like a dictation is running (#391).
pub(crate) fn start_capture_quiet(
    app: &AppHandle,
    manager: &AudioManager,
    config: CaptureConfig,
    private: bool,
) -> Result<String, String> {
    start_capture_with(app, manager, config, private, false)
}

fn start_capture_with(
    app: &AppHandle,
    manager: &AudioManager,
    config: CaptureConfig,
    private: bool,
    announce: bool,
) -> Result<String, String> {
    if announce && crate::live_captions::is_active(app) {
        return Err("live captions are active".into());
    }
    if crate::meeting::is_active(app) {
        return Err("meeting recording is active".into());
    }
    if crate::mic_take::is_active() {
        return Err("a word wizard take is recording".into());
    }
    #[cfg(target_os = "linux")]
    linux_audio::silence_errors();
    let config = validate_capture_config(config)?;
    // Settings and device enumeration must not run under the audio lock: a
    // slow disk or device open would stall every audio command (audit
    // 0.1.112, L15). The lock is taken only for state installation.
    let prefs = crate::settings::load(app);
    let pause_media = announce && prefs.pause_media_while_recording.unwrap_or(false);
    let host = cpal::default_host();
    let system = config.source == vd_core::audio::Source::System;
    let (candidates, desired) = if system {
        (Vec::new(), String::new())
    } else {
        let (candidates, strict) = capture_candidates(
            config.device.as_deref(),
            prefs.mic_priority.as_deref().unwrap_or(&[]),
        );
        let desired = first_available_input(&host, &candidates).map_err(|e| {
            if strict {
                format!(
                    "selected microphone unavailable: {}",
                    config.device.as_deref().unwrap_or("")
                )
            } else {
                format!("microphone: {e}")
            }
        })?;
        (candidates, desired)
    };

    enum SystemSetup {
        Reuse,
        New(
            Arc<Mutex<AudioPipeline>>,
            Arc<AtomicBool>,
            std::sync::mpsc::Receiver<
                std::result::Result<crate::wasapi_loopback::LoopbackInfo, String>,
            >,
            std::thread::JoinHandle<()>,
        ),
    }
    enum MicSetup {
        Reuse,
        New(
            std::sync::mpsc::Receiver<std::result::Result<String, String>>,
            Arc<AtomicBool>,
            Arc<Mutex<AudioPipeline>>,
            std::sync::mpsc::Sender<AudioCmd>,
            Arc<AtomicBool>,
        ),
    }

    let session: u64;
    let (sys_setup, mic_setup) = {
        let mut inner = manager.inner.lock().map_err(|_| "audio state poisoned")?;
        inner.vad_enabled = prefs.vad_enabled.unwrap_or(true);
        inner.vad_backend = prefs.vad_backend.unwrap_or_else(|| "auto".into());
        inner.limit_notified = false;
        // Every dictation start gets a fresh session id, even when the
        // always-on audio stream is reused. Stop guards and recovery spool
        // commits then stay scoped to one dictation (#589).
        session = inner.session.wrapping_add(1);
        inner.session = session;
        // A source switch must not inherit the previous stream's timestamp:
        // the watchdog would see a stale value and report a false stall.
        inner.last_callback_ms.store(now_ms(), Ordering::Relaxed);
        if system {
            let reuse = inner.pipeline.is_some()
                && inner.sys_stop.is_some()
                && inner.source == Some(Source::System);
            if !reuse {
                // A source switch must release both stream kinds before the
                // new pipeline is installed; otherwise a stale mic
                // pipeline/sys_stop can be mistaken for a loopback stream.
                stop_mic_stream(&mut inner);
                stop_system_stream(&mut inner);
                inner.pipeline = None;
            }
            if reuse {
                inner.stream_session.store(session, Ordering::SeqCst);
                (Some(SystemSetup::Reuse), None)
            } else {
                let stream_session = Arc::new(AtomicU64::new(session));
                inner.stream_session = Arc::clone(&stream_session);
                let stop = Arc::new(AtomicBool::new(false));
                let stop_thread = Arc::clone(&stop);
                let pipeline = Arc::new(Mutex::new(AudioPipeline::new(&config, 48_000, 2)));
                let (info_tx, info_rx) = std::sync::mpsc::channel();
                let cb_pipeline = Arc::clone(&pipeline);
                let cb_stamp = Arc::clone(&inner.last_callback_ms);
                let cb_app = app.clone();
                let cb_session = Arc::clone(&stream_session);
                let handle = std::thread::spawn(move || {
                    crate::wasapi_loopback::run_loopback(
                        move |samples| {
                            if stop_thread.load(Ordering::Relaxed) {
                                return false;
                            }
                            // An idle poll: nothing is playing, so the loopback
                            // has no data. It must not count as a heartbeat.
                            if samples.is_empty() {
                                return true;
                            }
                            cb_stamp.store(now_ms(), Ordering::Relaxed);
                            if let Ok(mut pl) = cb_pipeline.lock() {
                                let spool = pl.is_recording() && !pl.is_muted();
                                pl.push_interleaved(samples);
                                if spool {
                                    crate::recovery::append(
                                        &cb_app,
                                        cb_session.load(Ordering::SeqCst),
                                        "system",
                                        samples,
                                        pl.input_rate(),
                                        pl.input_channels(),
                                    );
                                }
                            }
                            true
                        },
                        info_tx,
                    );
                });
                (
                    Some(SystemSetup::New(pipeline, stop, info_rx, handle)),
                    None,
                )
            }
        } else {
            let current = inner
                .device_name
                .lock()
                .map_err(|_| "device name poisoned")?
                .clone();
            let reuse = inner.pipeline.is_some()
                && inner.cmd_tx.is_some()
                && inner.source == Some(Source::Mic)
                && current == desired;
            if !reuse {
                // Release the previous mic thread and any stale loopback
                // stream.
                stop_mic_stream(&mut inner);
                stop_system_stream(&mut inner);
                inner.pipeline = None;
                inner.level_thread_stop = Arc::new(AtomicBool::new(false));
            }
            if reuse {
                inner.stream_session.store(session, Ordering::SeqCst);
                (None, Some(MicSetup::Reuse))
            } else {
                // The real rate/channels are negotiated by the audio thread;
                // this placeholder is replaced before the first callback.
                let pipeline = Arc::new(Mutex::new(AudioPipeline::new(&config, 48_000, 1)));
                let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<AudioCmd>();
                let (reply_tx, reply_rx) = std::sync::mpsc::channel::<Result<String, String>>();
                let stamp = Arc::clone(&inner.last_callback_ms);
                let cb_pipeline = Arc::clone(&pipeline);
                let cb_device = Arc::clone(&inner.device_name);
                let lost = Arc::new(AtomicBool::new(false));
                let cb_lost = Arc::clone(&lost);
                let abort = Arc::new(AtomicBool::new(false));
                let cb_abort = Arc::clone(&abort);
                let cb_app = app.clone();
                let stream_session = Arc::new(AtomicU64::new(session));
                inner.stream_session = Arc::clone(&stream_session);
                std::thread::spawn(move || {
                    run_audio_thread(
                        &cb_app,
                        candidates,
                        stream_session,
                        cb_pipeline,
                        stamp,
                        cb_device,
                        cb_lost,
                        cb_abort,
                        cmd_rx,
                        reply_tx,
                    );
                });
                (
                    None,
                    Some(MicSetup::New(reply_rx, abort, pipeline, cmd_tx, lost)),
                )
            }
        }
    };

    {
        let source = if system { "system" } else { "mic" };
        // Read the history policy under the settings lock and arm the spool in
        // the same critical section: a save_history=false write that already
        // returned must never be followed by a stale start re-arming it (#488).
        let begun = crate::settings::with_current(app, |current| {
            crate::recovery::begin(session, source, private || !current.save_history_enabled());
        });
        if let Err(e) = begun {
            log::warn!("capture start: cannot read history policy ({e}); crash spool suppressed");
            crate::recovery::begin(session, source, true);
        }
    }

    // The audio lock is released here: the device-open wait below must not
    // block capture_state, capture_stop or the watchdog.
    if let Some(SystemSetup::New(pipeline, stop, info_rx, _)) = sys_setup.as_ref() {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let info = match info_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(info)) => info,
            Ok(Err(e)) => {
                stop.store(true, Ordering::Relaxed);
                return Err(format!("system audio: {e}"));
            }
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                return Err("system audio: loopback init timed out".into());
            }
        };
        if let Ok(mut pl) = pipeline.lock() {
            pl.reconfigure(info.rate, info.channels);
        }
        log::info!(
            "loopback capture ready: {} Hz, {} ch",
            info.rate,
            info.channels
        );
        // WASAPI Initialize success does not mean the stream runs: the thread
        // confirms again after Start() (audit 0.1.112).
        let remaining = deadline
            .checked_duration_since(std::time::Instant::now())
            .unwrap_or(Duration::from_millis(1))
            .max(Duration::from_millis(1));
        match info_rx.recv_timeout(remaining) {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => {
                stop.store(true, Ordering::Relaxed);
                return Err(format!("system audio: {e}"));
            }
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                return Err("system audio: loopback did not start".into());
            }
        }
    }
    if let Some(MicSetup::New(reply_rx, abort, ..)) = mic_setup.as_ref() {
        match reply_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => {
                abort.store(true, Ordering::Relaxed);
                return Err(e);
            }
            Err(_) => {
                abort.store(true, Ordering::Relaxed);
                return Err("audio start timed out".into());
            }
        }
    }

    let started = {
        let mut inner = manager.inner.lock().map_err(|_| "audio state poisoned")?;
        if system {
            if let Some(SystemSetup::New(pipeline, stop, _, handle)) = sys_setup {
                inner.pipeline = Some(Arc::clone(&pipeline));
                inner.sys_stop = Some(Arc::clone(&stop));
                inner.sys_join = Some(handle);
                inner.source = Some(Source::System);
                inner.level_thread_stop = Arc::new(AtomicBool::new(false));
                spawn_level_emitter(
                    app,
                    Arc::clone(&manager.inner),
                    Arc::clone(&inner.level_thread_stop),
                );
                spawn_watchdog(
                    app.clone(),
                    Arc::clone(&manager.inner),
                    Arc::clone(&manager.watchdog_started),
                );
                spawn_lazy_close(
                    Arc::clone(&manager.inner),
                    Arc::clone(&manager.lazy_close_started),
                );
                *inner
                    .device_name
                    .lock()
                    .map_err(|_| "device name poisoned")? = "System Audio".into();
            }
        } else if let Some(MicSetup::New(_, _, pipeline, cmd_tx, lost)) = mic_setup.as_ref() {
            inner.pipeline = Some(Arc::clone(pipeline));
            inner.cmd_tx = Some(cmd_tx.clone());
            inner.lost = Arc::clone(lost);
            inner.source = Some(Source::Mic);
            inner.level_thread_stop = Arc::new(AtomicBool::new(false));
            spawn_level_emitter(
                app,
                Arc::clone(&manager.inner),
                Arc::clone(&inner.level_thread_stop),
            );
            spawn_watchdog(
                app.clone(),
                Arc::clone(&manager.inner),
                Arc::clone(&manager.watchdog_started),
            );
            spawn_lazy_close(
                Arc::clone(&manager.inner),
                Arc::clone(&manager.lazy_close_started),
            );
        }
        if let Some(p) = &inner.pipeline {
            let mut pipeline = p.lock().map_err(|_| "pipeline poisoned")?;
            pipeline.apply_config(&config);
            pipeline.set_recording(true);
            pipeline.set_muted(false);
        }
        inner.cfg = config;
        if let Some(vad) = inner.silero.as_mut() {
            vad.stream_reset();
        }
        inner.recording = true;
        CAPTURE_ACTIVE.store(true, Ordering::Relaxed);
        if !system && pause_media {
            app.state::<crate::media_pause::MediaPause>().pause();
            inner.media_paused = true;
        }
        let started = inner
            .device_name
            .lock()
            .map_err(|_| "device name poisoned")?
            .clone();
        started
    };
    // Status-file validation and fsync stay outside the audio lock (L15),
    // mirroring the finish path.
    if announce {
        crate::status_file::write(app, "recording");
        let _ = app.emit("capture-state", "recording");
        crate::overlay::set_state(app, "recording", None, None);
    }
    Ok(started)
}
/// Build one input stream for a candidate and point the shared pipeline at
/// its negotiated format. `None` means the system default device.
#[cfg(target_os = "linux")]
type InputStream = linux_audio::LinuxCapture;
#[cfg(not(target_os = "linux"))]
type InputStream = cpal::Stream;

fn build_input_stream(
    app: &tauri::AppHandle,
    candidate: &Option<String>,
    session: &Arc<AtomicU64>,
    pipeline: &Arc<Mutex<AudioPipeline>>,
    stamp: &Arc<AtomicU64>,
    lost: &Arc<AtomicBool>,
) -> Result<(InputStream, String), String> {
    #[cfg(target_os = "linux")]
    {
        let name = candidate.as_deref().unwrap_or("default");
        let prepared = linux_audio::prepare_capture(name)?;
        pipeline
            .lock()
            .map_err(|_| "pipeline poisoned")?
            .reconfigure(prepared.rate(), prepared.channels());
        let pl = Arc::clone(pipeline);
        let st = Arc::clone(stamp);
        let el = Arc::clone(lost);
        let cb_app = app.clone();
        let cb_session = Arc::clone(session);
        let err_name = name.to_string();
        let stream = prepared.start(
            move |samples| {
                st.store(now_ms(), Ordering::Relaxed);
                if let Ok(mut p) = pl.lock() {
                    let spool = p.is_recording() && !p.is_muted();
                    p.push_interleaved(samples);
                    if spool {
                        crate::recovery::append(
                            &cb_app,
                            cb_session.load(Ordering::SeqCst),
                            "mic",
                            samples,
                            p.input_rate(),
                            p.input_channels(),
                        );
                    }
                }
            },
            move |err| {
                log::error!("capture stream error ({err_name}): {err}");
                el.store(true, Ordering::Relaxed);
            },
        )?;
        Ok((stream, name.to_string()))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let host = cpal::default_host();
        let device = match candidate {
            Some(name) => host
                .input_devices()
                .map_err(|e| e.to_string())?
                .find(|d| d.name().map(|n| n == *name).unwrap_or(false))
                .ok_or_else(|| format!("input device not found: {name}"))?,
            None => host
                .default_input_device()
                .ok_or("no default input device")?,
        };
        let name = device.name().map_err(|e| e.to_string())?;
        let stream_cfg = device.default_input_config().map_err(|e| e.to_string())?;
        let rate = stream_cfg.sample_rate().0;
        let channels = stream_cfg.channels();
        pipeline
            .lock()
            .map_err(|_| "pipeline poisoned")?
            .reconfigure(rate, channels);
        let fmt = stream_cfg.sample_format();
        let sconf: cpal::StreamConfig = stream_cfg.into();
        let stream = match fmt {
            cpal::SampleFormat::F32 => {
                let pl = Arc::clone(pipeline);
                let st = Arc::clone(stamp);
                let el = Arc::clone(lost);
                let cb_app = app.clone();
                let cb_session = Arc::clone(session);
                let err_name = name.clone();
                device.build_input_stream(
                    &sconf,
                    move |d: &[f32], _| {
                        st.store(now_ms(), Ordering::Relaxed);
                        if let Ok(mut p) = pl.lock() {
                            let spool = p.is_recording() && !p.is_muted();
                            p.push_interleaved(d);
                            if spool {
                                crate::recovery::append(
                                    &cb_app,
                                    cb_session.load(Ordering::SeqCst),
                                    "mic",
                                    d,
                                    p.input_rate(),
                                    p.input_channels(),
                                );
                            }
                        }
                    },
                    move |err| {
                        log::error!("capture stream error ({err_name}): {err}");
                        el.store(true, Ordering::Relaxed);
                    },
                    None,
                )
            }
            cpal::SampleFormat::I16 => {
                let pl = Arc::clone(pipeline);
                let st = Arc::clone(stamp);
                let el = Arc::clone(lost);
                let cb_app = app.clone();
                let cb_session = Arc::clone(session);
                let err_name = name.clone();
                device.build_input_stream(
                    &sconf,
                    move |d: &[i16], _| {
                        st.store(now_ms(), Ordering::Relaxed);
                        let f: Vec<f32> = d.iter().map(|s| *s as f32 / 32768.0).collect();
                        if let Ok(mut p) = pl.lock() {
                            let spool = p.is_recording() && !p.is_muted();
                            p.push_interleaved(&f);
                            if spool {
                                crate::recovery::append(
                                    &cb_app,
                                    cb_session.load(Ordering::SeqCst),
                                    "mic",
                                    &f,
                                    p.input_rate(),
                                    p.input_channels(),
                                );
                            }
                        }
                    },
                    move |err| {
                        log::error!("capture stream error ({err_name}): {err}");
                        el.store(true, Ordering::Relaxed);
                    },
                    None,
                )
            }
            fmt => return Err(format!("unsupported sample format: {fmt}")),
        }
        .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok((stream, name))
    }
}

/// Try candidates in priority order. On a hot-plug recovery the device that
/// just failed is tried last, so a still-enumerated but broken device cannot
/// starve the other fallbacks.
fn build_first_available(
    app: &tauri::AppHandle,
    candidates: &[Option<String>],
    session: &Arc<AtomicU64>,
    skip: Option<&str>,
    pipeline: &Arc<Mutex<AudioPipeline>>,
    stamp: &Arc<AtomicU64>,
    lost: &Arc<AtomicBool>,
) -> Result<(InputStream, String), String> {
    let mut errors: Vec<String> = Vec::new();
    let mut passes = vec![true];
    if skip.is_some() {
        passes.push(false);
    }
    for skip_current in passes {
        for candidate in candidates {
            if skipped_for_recovery(candidate, skip, skip_current) {
                continue;
            }
            match build_input_stream(app, candidate, session, pipeline, stamp, lost) {
                Ok(ok) => return Ok(ok),
                Err(e) => errors.push(format!(
                    "{}: {e}",
                    candidate.as_deref().unwrap_or("system default")
                )),
            }
        }
    }
    // ALSA's "default" PCM can point at a playback-only or otherwise broken
    // device while a real capture device exists under another name. Try the
    // remaining capture hints before reporting that no microphone works.
    #[cfg(target_os = "linux")]
    {
        // A strict explicit-device binding must never fall back to another
        // microphone: no foreign audio may enter the session (#357).
        if !strict_capture_candidates(candidates) {
            for name in linux_audio::input_names() {
                let candidate = Some(name);
                if candidates.iter().any(|c| c == &candidate) {
                    continue;
                }
                match build_input_stream(app, &candidate, session, pipeline, stamp, lost) {
                    Ok(ok) => {
                        log::info!(
                            "audio input fallback: {} (default failed)",
                            candidate.as_deref().unwrap_or("")
                        );
                        return Ok(ok);
                    }
                    Err(e) => errors.push(format!(
                        "{}: {e}",
                        candidate.as_deref().unwrap_or("system default")
                    )),
                }
            }
        }
    }
    if errors.is_empty() {
        Err("no input device available".into())
    } else {
        Err(errors.join("; "))
    }
}

/// A failed device is skipped only on the first recovery pass. `None` means
/// "system default"; it must never match a missing skip token.
fn skipped_for_recovery(candidate: &Option<String>, skip: Option<&str>, first_pass: bool) -> bool {
    first_pass && skip.is_some() && candidate.as_deref() == skip
}

/// Actual microphone name selected for the last/current session.
pub(crate) fn last_input_device(app: &AppHandle) -> Option<String> {
    let am = app.try_state::<AudioManager>()?;
    let inner = am.inner.lock().ok()?;
    if inner.source != Some(Source::Mic) {
        return None;
    }
    let name = inner.device_name.lock().ok()?.clone();
    (!name.is_empty()).then_some(name)
}

/// Owns the cpal stream (which is !Send on Windows) on this dedicated
/// thread; builds it, reports the result, then serves commands until Close.
/// A stream error or watchdog request rebuilds on the next priority device.
fn run_audio_thread(
    app: &tauri::AppHandle,
    candidates: Vec<Option<String>>,
    session: Arc<AtomicU64>,
    pipeline: Arc<Mutex<AudioPipeline>>,
    stamp: Arc<AtomicU64>,
    device_name: Arc<Mutex<String>>,
    lost: Arc<AtomicBool>,
    abort: Arc<AtomicBool>,
    cmd_rx: std::sync::mpsc::Receiver<AudioCmd>,
    reply_tx: std::sync::mpsc::Sender<Result<String, String>>,
) {
    let (stream, name) =
        match build_first_available(app, &candidates, &session, None, &pipeline, &stamp, &lost) {
            Ok(ok) => ok,
            Err(e) => {
                let _ = reply_tx.send(Err(e));
                return;
            }
        };
    if abort.load(Ordering::Relaxed) {
        drop(stream);
        return;
    }
    if let Ok(mut current) = device_name.lock() {
        *current = name.clone();
    }
    let _ = reply_tx.send(Ok(name));
    let mut stream = Some(stream);
    let mut last_attempt = std::time::Instant::now() - Duration::from_secs(5);

    loop {
        if abort.load(Ordering::Relaxed) {
            break;
        }
        match cmd_rx.recv_timeout(Duration::from_millis(250)) {
            Ok(AudioCmd::Close) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
        if !(lost.swap(false, Ordering::Relaxed) || stream.is_none()) {
            continue;
        }
        // Failed rebuilds retry at most every two seconds while the watchdog
        // keeps the session alive.
        if stream.is_none() && last_attempt.elapsed() < Duration::from_secs(2) {
            continue;
        }
        last_attempt = std::time::Instant::now();
        let failed = device_name.lock().ok().map(|name| name.clone());
        drop(stream.take());
        match build_first_available(
            app,
            &candidates,
            &session,
            failed.as_deref(),
            &pipeline,
            &stamp,
            &lost,
        ) {
            Ok((next, next_name)) => {
                log::info!("audio input switched to {next_name}");
                if let Ok(mut current) = device_name.lock() {
                    *current = next_name;
                }
                // A late error callback from the stream we just dropped must
                // not trigger another rebuild on the next tick.
                lost.store(false, Ordering::Relaxed);
                stream = Some(next);
            }
            Err(e) => log::error!("audio input recovery failed: {e}"),
        }
    }
    drop(stream);
}

pub(crate) fn stop_capture(app: &AppHandle, manager: &AudioManager) -> Result<usize, String> {
    finish_capture(app, manager, true, true)
}

pub(crate) fn cancel_capture(app: &AppHandle, manager: &AudioManager) -> Result<usize, String> {
    finish_capture(app, manager, false, true)
}

/// Stop a quiet (non-dictation) capture without writing the dictation status
/// file, emitting capture-state or hiding the recording island.
pub(crate) fn stop_capture_quiet(app: &AppHandle, manager: &AudioManager) -> Result<usize, String> {
    finish_capture(app, manager, true, false)
}

/// Resume media only when this session paused it. Called after the capture
/// tail so resumed playback cannot leak into the last syllable.
fn resume_media_if_paused(app: &AppHandle, inner: &mut Inner) {
    if inner.media_paused {
        inner.media_paused = false;
        app.state::<crate::media_pause::MediaPause>().resume();
    }
}

/// Finalize a session. `keep_clip=false` discards the audio (cancel path:
/// no transcription, island hides immediately).
fn finish_capture(
    app: &tauri::AppHandle,
    manager: &AudioManager,
    keep_clip: bool,
    announce: bool,
) -> Result<usize, String> {
    // Read before any lock is taken: the settings file is disk I/O and must
    // never stall the audio lock (audit 0.1.112, L15). The policy is read
    // only for a kept clip, so it is `Some` exactly when `keep_clip` holds.
    let utterance_policy = keep_clip.then(|| crate::settings::load(app).utterance_policy());
    let (tail_ms, session) = {
        let mut inner = manager.inner.lock().map_err(|_| "audio state poisoned")?;
        if !inner.recording {
            CAPTURE_ACTIVE.store(false, Ordering::Relaxed);
            resume_media_if_paused(app, &mut inner);
            return Ok(0);
        }
        (inner.cfg.tail_ms as u64, inner.session)
    };
    // Keep recording for the configured tail so the clip does not cut the
    // last word. Do not hold the audio lock while sleeping: a slow stop must
    // not freeze capture_state, the status file or the next UI command.
    std::thread::sleep(Duration::from_millis(tail_ms));

    let mut inner = manager.inner.lock().map_err(|_| "audio state poisoned")?;
    // A stop racing a newer start must not steal that session's audio: only
    // finalize the session observed before the tail sleep (audit 0.1.112).
    if !inner.recording || inner.session != session {
        resume_media_if_paused(app, &mut inner);
        return Ok(0);
    }
    let pipeline = inner.pipeline.clone();
    let mut stored = 0usize;
    // Decided under the lock, applied after it is released: the settings
    // read/write behind the gain tuning is disk I/O and must not stall
    // capture_state, the watchdog or the next start (audit 0.1.112, L15).
    let mut tune_peak: Option<f32> = None;
    if let Some(p) = pipeline {
        let mut pl = p.lock().map_err(|_| "pipeline poisoned")?;
        pl.set_recording(false);
        pl.set_muted(false);
        let mut samples = pl.take_store().drain();
        stored = samples.len();
        if let Some(policy) = utterance_policy {
            // Quiet mics starve ASR: peak-normalize the finished clip. The
            // utterance check that guards against phantom transcripts must
            // see the clip as the microphone delivered it, not amplified.
            let raw_utterance = vd_core::audio::utterance::analyze_utterance(&samples, policy);
            let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            tune_peak = Some(peak);
            if peak > 0.0005 && peak < 0.7 {
                let gain = (0.7 / peak).min(10.0);
                for s in samples.iter_mut() {
                    *s = (*s * gain).clamp(-1.0, 1.0);
                }
                log::info!("clip normalized: peak {peak:.4} gain x{gain:.1}");
            }
            inner.last_clip = Some(samples);
            inner.last_clip_session = Some(session);
            inner.last_clip_utterance = Some(raw_utterance);
        }
    }
    inner.recording = false;
    CAPTURE_ACTIVE.store(false, Ordering::Relaxed);
    inner.last_stop_ms.store(now_ms(), Ordering::Relaxed);
    resume_media_if_paused(app, &mut inner);
    drop(inner);
    // Joining the spool writer must not run under the audio lock: a slow
    // disk would otherwise block capture_state, pause and the next start.
    // A normal stop seals the recovery spool until History or the delivery
    // journal publishes the result; cancel discards this session's spool,
    // active or already sealed, and never a spool of another session (#589,
    // #660): a dictation that starts in the cancel window seals the spool of
    // the cancelled one before its cancel path runs, and that recording must
    // not stay recoverable. The seal is bound to the session: a newer one may
    // have started after the capture went idle above and must not be sealed
    // by this stop (#660).
    if keep_clip {
        crate::recovery::seal(session);
    } else {
        crate::recovery::discard_session(session);
    }
    if announce {
        if let Some(peak) = tune_peak {
            maybe_tune_input_gain(app, peak);
        }
    }

    // Validation + fsync of the status file must stay outside the audio lock.
    if announce {
        crate::status_file::write(app, "idle");
        let _ = app.emit("capture-state", "idle");
        if !keep_clip {
            crate::overlay::set_state(app, "hidden", None, None);
        }
    }
    Ok(stored)
}

/// Close any idle microphone/loopback stream before a meeting opens its own
/// capture pair (an always-on stream could hold the device exclusively).
pub(crate) fn release_idle_streams(app: &AppHandle) -> Result<(), String> {
    let am = app.state::<AudioManager>();
    let mut inner = am.inner.lock().map_err(|_| "audio state poisoned")?;
    if inner.recording {
        return Err("audio capture is active".into());
    }
    stop_mic_stream(&mut inner);
    stop_system_stream(&mut inner);
    inner.pipeline = None;
    inner.source = None;
    inner.cmd_tx = None;
    inner.sys_stop = None;
    drop(inner);
    std::thread::sleep(Duration::from_millis(120));
    Ok(())
}

/// Drain audio captured since the previous call (streaming dictation).
pub(crate) fn drain_stream(manager: &AudioManager) -> Result<(Vec<f32>, bool), String> {
    let pipeline = {
        let inner = manager.inner.lock().map_err(|_| "audio state poisoned")?;
        inner
            .pipeline
            .clone()
            .ok_or_else(|| "capture is not running".to_string())?
    };
    let mut pl = pipeline.lock().map_err(|_| "pipeline poisoned")?;
    let level = pl.last_level();
    // A quiet pause must end the phrase even if the VAD still reports speech.
    let energy_speech = level.speech && level.rms > 0.0015;
    let samples = pl.take_store().drain();
    drop(pl);
    let (vad_enabled, use_silero) = {
        let guard = manager.inner.lock().map_err(|_| "audio state poisoned")?;
        (
            guard.vad_enabled,
            guard.vad_backend != "energy" && guard.silero.is_some(),
        )
    };
    if !vad_enabled {
        let speech = !samples.is_empty();
        return Ok((samples, speech));
    }
    let silero_speech = if samples.is_empty() || !use_silero {
        None
    } else {
        // Run the VAD outside the audio lock, mirroring vad_segments: a large
        // streamed chunk must not block capture_state/stop (audit 0.1.112).
        let mut taken = manager
            .inner
            .lock()
            .ok()
            .and_then(|mut guard| guard.silero.take());
        let result = taken.as_mut().and_then(|vad| {
            vad.stream_feed(&samples)
                .ok()
                .and_then(|result| result.probs.last().copied())
                .map(|p| p > 0.3)
        });
        if let Some(vad) = taken {
            if let Ok(mut guard) = manager.inner.lock() {
                guard.silero = Some(vad);
            }
        }
        result
    };
    Ok((samples, silero_speech.unwrap_or(energy_speech)))
}

/// Flip pause for the active recording and return the new state, or `None`
/// when nothing is recording. The audio lock is taken only for the state
/// read: `is_capture_paused` and `set_capture_muted` lock it themselves, so
/// a caller must never hold the guard across this call (the pause hotkey
/// handler did, and froze the app).
pub(crate) fn toggle_pause(app: &AppHandle) -> Option<bool> {
    let am = app.try_state::<AudioManager>()?;
    let recording = am.inner.lock().map(|i| i.recording).unwrap_or(false);
    if !recording {
        return None;
    }
    let paused = !is_capture_paused(&am);
    set_capture_muted(app, paused);
    let msg = if paused {
        crate::overlay::localized_message(app, "Пауза", "Paused")
    } else {
        crate::overlay::localized_message(app, "Запись", "Recording")
    };
    crate::overlay::set_state(app, "recording", None, Some(&msg));
    log::info!("capture pause: {paused}");
    Some(paused)
}

#[tauri::command(rename_all = "snake_case")]
pub fn toggle_capture_pause(app: tauri::AppHandle, window: tauri::Window) -> Result<bool, String> {
    crate::require_studio(&window)?;
    toggle_pause(&app).ok_or_else(|| "no active recording".to_string())
}

pub(crate) fn is_capture_paused(manager: &AudioManager) -> bool {
    manager
        .inner
        .lock()
        .ok()
        .and_then(|inner| inner.pipeline.clone())
        .and_then(|p| p.lock().ok().map(|pl| pl.is_muted()))
        .unwrap_or(false)
}

#[tauri::command]
pub fn capture_state(manager: State<'_, AudioManager>) -> Result<CaptureState, String> {
    let inner = manager.inner.lock().map_err(|_| "audio state poisoned")?;
    let speech = inner
        .pipeline
        .as_ref()
        .and_then(|p| p.lock().ok().map(|pl| pl.last_level().speech))
        .unwrap_or(false);
    let device = inner
        .device_name
        .lock()
        .map_err(|_| "device name poisoned")?
        .clone();
    Ok(CaptureState {
        recording: inner.recording,
        device,
        stream_open: inner.cmd_tx.is_some() && inner.pipeline.is_some(),
        speech,
    })
}

/// Below this input level the microphone is considered silent.
const SILENCE_RMS: f32 = 0.0025;
/// Cadence of the level thread that drives the silence timer.
const LEVEL_TICK_MS: u32 = 33;
/// One run of voice shorter than this is a click of the hotkey or of a key,
/// not a word; a word is a hundred milliseconds of voicing at least.
const MIN_VOICE_RUN_MS: u32 = 100;
/// A microphone so quiet that the voice never crosses the speech level still
/// counts as speech once its signal stood above the recent floor for this
/// long; otherwise a quiet speaker would be discarded as noise. A short
/// word from a very quiet microphone only lasts 150-250 ms (#742).
const MIN_SIGNAL_MS: u32 = 200;
/// Levels remembered as the recent floor: about one second.
const FLOOR_TICKS: usize = 30;
/// At least this many ticks of history before anything can stand out.
const FLOOR_MIN_TICKS: usize = 5;
/// A quiet signal must stand this far above the quietest recent level, so
/// steady room noise does not count as a speaker.
const SIGNAL_FLOOR_RATIO: f32 = 2.5;

/// How much speech-like input a recording has heard, tick by tick. A single
/// click of the hotkey or of a key is one or two ticks; it used to arm the
/// silence timer, which then stopped the dictation five seconds later and a
/// phantom "Okay." was inserted for the click (#663).
///
/// Two things count as speech, and both need more than a click:
/// - a run of at least [`MIN_VOICE_RUN_MS`] of consecutive voice ticks (the
///   energy VAD or a level above the speech threshold). One run is one word,
///   so a short "да" counts while two clicks a moment apart do not;
/// - [`MIN_SIGNAL_MS`] of signal that stands well above the quietest level of
///   the last second, for the very quiet microphone. Room noise does not
///   stand above itself.
#[derive(Default)]
struct SpeechMeter {
    /// Length of the current run of voice ticks; any other tick resets it.
    voice_run_ms: u32,
    /// The longest run of voice ticks seen so far.
    best_voice_run_ms: u32,
    /// Quiet signal that stood above the recent floor.
    signal_ms: u32,
    /// Current run of ticks whose level stood well above the recent floor:
    /// a quiet voice over the room holds the silence timer (#741).
    signal_run_ms: u32,
    /// Highest level seen during the recording (#742).
    peak_rms: f32,
    /// Quietest tick level of the recording (after the warm-up ticks).
    floor_min: f32,
    /// Longest run of ticks that stood above the quiet floor.
    best_signal_run_ms: u32,
    /// Ring buffer of the last [`FLOOR_TICKS`] levels.
    history: [f32; FLOOR_TICKS],
    history_len: usize,
    history_pos: usize,
}

impl SpeechMeter {
    fn observe(&mut self, rms: f32, speech: bool) {
        if rms > self.peak_rms {
            self.peak_rms = rms;
        }
        let voice = speech || rms > 0.01;
        self.voice_run_ms = if voice {
            self.voice_run_ms.saturating_add(LEVEL_TICK_MS)
        } else {
            0
        };
        self.best_voice_run_ms = self.best_voice_run_ms.max(self.voice_run_ms);
        // Only the ticks seen so far: the untouched slots of the buffer are
        // zeros and would make a floor of zero out of nothing.
        let floor = self.history[..self.history_len]
            .iter()
            .copied()
            .fold(f32::MAX, f32::min);
        if self.history_len >= FLOOR_MIN_TICKS {
            self.floor_min = self.floor_min.min(rms);
        }
        if self.history_len >= FLOOR_MIN_TICKS
            && rms >= SILENCE_RMS
            && rms >= floor * SIGNAL_FLOOR_RATIO
        {
            self.signal_ms = self.signal_ms.saturating_add(LEVEL_TICK_MS);
            self.signal_run_ms = self.signal_run_ms.saturating_add(LEVEL_TICK_MS);
        } else {
            self.signal_run_ms = 0;
        }
        self.best_signal_run_ms = self.best_signal_run_ms.max(self.signal_run_ms);
        self.history[self.history_pos] = rms;
        self.history_pos = (self.history_pos + 1) % FLOOR_TICKS;
        self.history_len = (self.history_len + 1).min(FLOOR_TICKS);
    }

    fn speech_seen(&self) -> bool {
        self.best_voice_run_ms >= MIN_VOICE_RUN_MS || self.signal_ms >= MIN_SIGNAL_MS
    }

    /// True while the level has stood well above the recent floor for
    /// [`MIN_SIGNAL_MS`]: a quiet voice over a noisy room (#741).
    fn quiet_voice_active(&self) -> bool {
        self.signal_run_ms >= MIN_SIGNAL_MS
    }

    /// True when the recording carried real signal for a couple of ticks
    /// (#742): the peak rose noticeably above digital silence and above the
    /// recording's own quietest level, and stayed there for at least two
    /// ticks. A short word from a very quiet microphone may never reach the
    /// speech rules, yet it must be transcribed; a single-tick hotkey click
    /// and a steady room tone stay without signal and are discarded.
    fn has_signal(&self) -> bool {
        const MIN_SIGNAL_RUN_MS: u32 = 2 * LEVEL_TICK_MS;
        self.best_signal_run_ms >= MIN_SIGNAL_RUN_MS
            && self.peak_rms >= SILENCE_RMS * SIGNAL_FLOOR_RATIO
            && self.floor_min.is_finite()
            && self.peak_rms >= self.floor_min * SIGNAL_FLOOR_RATIO
    }
}

/// What one level tick means for the silence timer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LevelTick {
    /// The user paused: the timer restarts and does not count.
    Muted,
    /// Speech: the timer restarts.
    Speech,
    /// Below the silence floor: the timer runs.
    Silent,
    /// Quiet background noise, between the silence floor and the speech
    /// level. It is neither: the timer keeps whatever state it has, so a
    /// noisy room still auto-stops instead of resetting on every rustle.
    Noise,
}

fn classify_tick(rms: f32, speech: bool, muted: bool) -> LevelTick {
    if muted {
        LevelTick::Muted
    } else if speech || rms > 0.01 {
        LevelTick::Speech
    } else if rms < SILENCE_RMS {
        LevelTick::Silent
    } else {
        LevelTick::Noise
    }
}

/// The silence timer after one tick. Noise counts as silence, like a level
/// below the silence floor: a steady room must not keep the timer from ever
/// starting (#741). A quiet voice that stands above the recent floor holds
/// the timer like speech does, so a quiet speaker over a noisy room is not
/// cut off.
fn next_silent_since(
    silent_since: Option<std::time::Instant>,
    tick: LevelTick,
    quiet_voice: bool,
    now: std::time::Instant,
) -> Option<std::time::Instant> {
    match tick {
        LevelTick::Muted | LevelTick::Speech => None,
        LevelTick::Silent => Some(silent_since.unwrap_or(now)),
        LevelTick::Noise if quiet_voice => None,
        LevelTick::Noise => Some(silent_since.unwrap_or(now)),
    }
}

fn spawn_level_emitter(app: &AppHandle, inner: Arc<Mutex<Inner>>, stop: Arc<AtomicBool>) {
    let app = app.clone();
    std::thread::spawn(move || {
        let mut last: Option<MicLevel> = None;
        let mut ticks = 0usize;
        let mut was_recording = false;
        let mut speech_meter = SpeechMeter::default();
        let mut silent_since: Option<std::time::Instant> = None;
        let mut auto_stop_done = false;
        // The dictation this recording belongs to: a silence discard names
        // it, not a newer dictation that started after it was judged.
        let mut judged_session: Option<u64> = None;
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(33));
            let (pipeline, recording, auto_stop_ms) = {
                let guard = match inner.lock() {
                    Ok(g) => g,
                    Err(_) => break,
                };
                match &guard.pipeline {
                    Some(p) => (
                        Arc::clone(p),
                        guard.recording,
                        guard.cfg.auto_stop_silence_ms,
                    ),
                    None => continue,
                }
            };
            let (level, muted) = match pipeline.lock() {
                Ok(p) => {
                    let l = p.last_level();
                    (
                        MicLevel {
                            rms: l.rms,
                            peak: l.peak,
                            speech: l.speech,
                        },
                        p.is_muted(),
                    )
                }
                Err(_) => continue,
            };
            if recording {
                let reached = pipeline
                    .lock()
                    .map(|pipeline| pipeline.truncated())
                    .unwrap_or(false);
                let notify = reached
                    && inner
                        .lock()
                        .map(|mut guard| {
                            if guard.recording && !guard.limit_notified {
                                guard.limit_notified = true;
                                true
                            } else {
                                false
                            }
                        })
                        .unwrap_or(false);
                if notify {
                    log::warn!(
                        "capture reached the {}-minute limit; stopping and transcribing the captured part",
                        vd_core::audio::MAX_CAPTURE_SECONDS / 60
                    );
                    let _ = app.emit(
                        "capture-error",
                        format!(
                            "Recording stopped at the {}-minute limit; the captured audio will be transcribed.",
                            vd_core::audio::MAX_CAPTURE_SECONDS / 60
                        ),
                    );
                    let handled = crate::hotkey_manager::finish_from_limit(&app, "limit");
                    if !handled {
                        let am = app.state::<AudioManager>();
                        let _ = stop_capture(&app, &am);
                        crate::overlay::set_state(&app, "hidden", None, None);
                        let _ = app.emit("capture-state", "idle");
                    }
                }
            }
            if recording && !was_recording {
                speech_meter = SpeechMeter::default();
                silent_since = None;
                auto_stop_done = false;
                judged_session = crate::hotkey_manager::active_session(&app);
            }
            if recording && auto_stop_ms > 0 && !auto_stop_done {
                let now = std::time::Instant::now();
                let tick = classify_tick(level.rms, level.speech, muted);
                if tick != LevelTick::Muted {
                    speech_meter.observe(level.rms, level.speech);
                }
                let quiet_voice = speech_meter.quiet_voice_active();
                silent_since = next_silent_since(silent_since, tick, quiet_voice, now);
                let silent_ms = silent_since
                    .map(|started| now.saturating_duration_since(started).as_millis() as u32);
                // True silence and a steady room both run the timer (#741).
                if matches!(tick, LevelTick::Silent | LevelTick::Noise)
                    && silent_ms.is_some_and(|ms| ms >= auto_stop_ms)
                {
                    auto_stop_done = true;
                    if speech_meter.speech_seen() {
                        log::info!("capture: auto-stop after {} ms of silence", auto_stop_ms);
                        let handled = crate::hotkey_manager::finish_from_limit(&app, "vad_silence");
                        if !handled {
                            let am = app.state::<AudioManager>();
                            let _ = stop_capture(&app, &am);
                            crate::overlay::set_state(&app, "hidden", None, None);
                            let _ = app.emit("capture-state", "idle");
                        }
                    } else if speech_meter.has_signal() {
                        // No speech rule fired, but the recording carried real
                        // signal above digital silence: a short word from a
                        // very quiet microphone (#742). Transcribe it instead
                        // of throwing it away.
                        log::info!(
                            "capture: auto-stop after {} ms; quiet signal present, transcribing",
                            auto_stop_ms
                        );
                        let handled = crate::hotkey_manager::finish_from_limit(&app, "vad_silence");
                        if !handled {
                            let am = app.state::<AudioManager>();
                            let _ = stop_capture(&app, &am);
                            crate::overlay::set_state(&app, "hidden", None, None);
                            let _ = app.emit("capture-state", "idle");
                        }
                    } else {
                        // Nothing but room noise or the click of the hotkey
                        // itself: transcribing that clip produced a phantom
                        // "Okay." (#663); discard it instead.
                        log::info!(
                            "capture: {} ms of silence without any signal; discarding",
                            auto_stop_ms
                        );
                        let handled =
                            crate::hotkey_manager::discard_silent_session(&app, judged_session);
                        if !handled {
                            let am = app.state::<AudioManager>();
                            let _ = cancel_capture(&app, &am);
                            crate::overlay::set_state(&app, "hidden", None, None);
                            let _ = app.emit("capture-state", "idle");
                        }
                    }
                }
            }
            // ~30 FPS steady while recording; when idle, emit only on
            // meaningful change (2% rms or speech flip) to avoid churn.
            let changed = recording
                || match &last {
                    None => true,
                    Some(prev) => {
                        (prev.rms - level.rms).abs() > 0.02 || prev.speech != level.speech
                    }
                };
            if changed {
                last = Some(level.clone());
                let _ = app.emit("mic-level", level.clone());
            }
            was_recording = recording;
            ticks += 1;
            if recording && ticks.is_multiple_of(15) {
                log::info!(
                    "mic: rms={:.3} peak={:.3} speech={}",
                    level.rms,
                    level.peak,
                    level.speech
                );
            }
        }
    });
}

/// Whether the "no callbacks" watchdog judges the current capture. It only
/// understands a microphone, which delivers a steady stream while it works.
/// System audio (a loopback of what the speakers play) legitimately delivers
/// nothing while nothing plays: a silent meeting or a pause between tracks
/// is not a stalled device, and aborting the session there threw the whole
/// recording away (#662).
fn watchdog_applies(recording: bool, has_pipeline: bool, source: Option<Source>) -> bool {
    recording && has_pipeline && source == Some(Source::Mic)
}

fn spawn_watchdog(app: AppHandle, inner: Arc<Mutex<Inner>>, started: Arc<AtomicBool>) {
    if started.swap(true, Ordering::Relaxed) {
        return;
    }
    std::thread::spawn(move || {
        let mut stale_ticks = 0u32;
        loop {
            std::thread::sleep(Duration::from_secs(5));
            let stalled = {
                let mut guard = match inner.lock() {
                    Ok(g) => g,
                    Err(_) => break,
                };
                if !watchdog_applies(guard.recording, guard.pipeline.is_some(), guard.source) {
                    stale_ticks = 0;
                    continue;
                }
                let last = guard.last_callback_ms.load(Ordering::Relaxed);
                let stale_ms = now_ms().saturating_sub(last);
                if last > 0 && stale_ms > 5_000 {
                    // Ask the audio thread to rebuild on the next priority
                    // device; only give up after three failed watchdog ticks.
                    guard.lost.store(true, Ordering::Relaxed);
                    stale_ticks += 1;
                    if stale_ticks < 3 {
                        log::warn!(
                            "audio watchdog: no callbacks for {stale_ms} ms; requesting fallback ({stale_ticks}/3)"
                        );
                        continue;
                    }
                    log::error!(
                        "audio watchdog: no callbacks for {stale_ms} ms and no fallback recovered; aborting session"
                    );
                    // Release the stream first; the hotkey session is cancelled
                    // below after this guard is dropped.
                    guard.level_thread_stop.store(true, Ordering::Relaxed);
                    if let Some(tx) = guard.cmd_tx.take() {
                        let _ = tx.send(AudioCmd::Close);
                    }
                    stop_system_stream(&mut guard);
                    guard.pipeline = None;
                    guard.source = None;
                    Some(stale_ms)
                } else {
                    stale_ticks = 0;
                    None
                }
            };
            if let Some(stale_ms) = stalled {
                let _ = app.emit("capture-state", "idle");
                let _ = app.emit(
                    "capture-error",
                    format!("audio device stalled ({stale_ms} ms without data); no fallback microphone recovered"),
                );
                // Clear the hotkey session, Escape registration and mute state.
                let had_hotkey_session = crate::hotkey_manager::abort_session(&app);
                if !had_hotkey_session {
                    // Direct capture_start sessions have no hotkey state; clear
                    // the backend recording flag themselves.
                    if let Ok(mut guard) = inner.lock() {
                        guard.recording = false;
                        CAPTURE_ACTIVE.store(false, Ordering::Relaxed);
                        resume_media_if_paused(&app, &mut guard);
                    }
                    crate::status_file::write(&app, "idle");
                    crate::audio_mute::restore(&app);
                    crate::overlay::set_state(&app, "hidden", None, None);
                    let _ = app.emit("capture-state", "idle");
                }
            }
        }
    });
}

fn spawn_lazy_close(inner: Arc<Mutex<Inner>>, started: Arc<AtomicBool>) {
    if started.swap(true, Ordering::Relaxed) {
        return;
    }
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let mut guard = match inner.lock() {
                Ok(g) => g,
                Err(_) => break,
            };
            if guard.pipeline.is_none() || guard.recording || guard.cfg.always_on {
                continue;
            }
            let last = guard.last_stop_ms.load(Ordering::Relaxed);
            let idle_ms = now_ms().saturating_sub(last);
            if last > 0 && idle_ms > guard.cfg.lazy_close_secs.saturating_mul(1000) {
                log::info!("lazy stream close after {idle_ms} ms idle");
                guard.level_thread_stop.store(true, Ordering::Relaxed);
                if let Some(tx) = guard.cmd_tx.take() {
                    let _ = tx.send(AudioCmd::Close);
                }
                stop_system_stream(&mut guard);
                guard.pipeline = None;
                guard.source = None;
                break;
            }
        }
        // Allow a later capture session to start a fresh lazy-close thread.
        started.store(false, Ordering::Relaxed);
    });
}

#[tauri::command]
pub async fn capture_start(app: AppHandle, config: CaptureConfig) -> Result<String, String> {
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Manager;
        let preflight_app = app2.clone();
        if let Err(block) = crate::setup::dictation_preflight(&preflight_app) {
            crate::setup::report_blocked(&preflight_app, &block);
            return Err(format!("{}: {}", block.reason, block.detail));
        }
        let manager = app2.state::<AudioManager>();
        let target_window = crate::paste::foreground_window();
        let target_exe = crate::app_modes::target_exe(target_window);
        let private = crate::app_modes::is_private_app(&crate::settings::load(&app2), &target_exe);
        start_capture(&app2, &manager, config, private)
    })
    .await
    .map_err(|e| format!("join: {e}"))?
}

#[tauri::command]
pub async fn capture_stop(app: AppHandle) -> Result<usize, String> {
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Manager;
        let manager = app2.state::<AudioManager>();
        stop_capture(&app2, &manager)
    })
    .await
    .map_err(|e| format!("join: {e}"))?
}

#[tauri::command]
pub async fn capture_cancel(app: AppHandle) -> Result<usize, String> {
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Manager;
        let manager = app2.state::<AudioManager>();
        cancel_capture(&app2, &manager)
    })
    .await
    .map_err(|e| format!("join: {e}"))?
}

/// Next input gain so a raw capture lands near the target peak.
///
/// The step is capped at ×2 / ÷2 per dictation so the level never jumps, and
/// the result stays inside the slider range (0.5..8, 0.1 steps). Returns
/// `None` for silence and when the current value is close enough.
pub(crate) fn auto_gain_step(current: f32, peak: f32) -> Option<f32> {
    const TARGET_PEAK: f32 = 0.5;
    if !peak.is_finite() || peak <= 0.0005 {
        return None;
    }
    let factor = (TARGET_PEAK / peak).clamp(0.5, 2.0);
    let next = (current * factor).clamp(0.5, 8.0);
    let next = (next * 10.0).round() / 10.0;
    if (next - current).abs() < 0.05 {
        return None;
    }
    Some(next)
}

/// Persist a tuned input gain after a capture unless the owner switched the
/// auto mode off. Failures are logged and never break the dictation.
fn maybe_tune_input_gain(app: &tauri::AppHandle, peak: f32) {
    let settings = crate::settings::load(app);
    if settings.input_gain_auto == Some(false) {
        return;
    }
    let current = settings.input_gain.unwrap_or(1.0).clamp(0.5, 8.0);
    if let Some(next) = auto_gain_step(current, peak) {
        if crate::settings::update(app, |s| s.input_gain = Some(next)).is_ok() {
            log::info!("input gain auto-tuned: peak {peak:.4} {current:.1} -> {next:.1}");
            let _ = tauri::Emitter::emit(app, "settings-changed", ());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        capture_candidates, mic_candidates, strict_capture_candidates, validate_capture_config,
    };
    use vd_core::audio::CaptureConfig;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn auto_gain_moves_toward_the_target_in_small_steps() {
        use super::auto_gain_step;
        // The real quiet microphone: peak 0.078 while the gain is 1.0.
        assert_eq!(auto_gain_step(1.0, 0.078), Some(2.0));
        assert_eq!(auto_gain_step(2.0, 0.078), Some(4.0));
        // The step is capped at x2 per dictation and at the slider ceiling.
        assert_eq!(auto_gain_step(8.0, 0.02), None);
        assert_eq!(auto_gain_step(4.0, 0.01), Some(8.0));
        // A loud capture moves the gain down.
        assert_eq!(auto_gain_step(2.0, 0.9), Some(1.1));
        // Close enough: no change. Silence: no change.
        assert_eq!(auto_gain_step(1.0, 0.52), None);
        assert_eq!(auto_gain_step(1.0, 0.0), None);
    }

    #[test]
    fn the_stall_watchdog_judges_the_microphone_only() {
        // #662: a loopback of system audio delivers nothing while nothing
        // plays; a microphone that delivers nothing is a stalled device.
        use super::watchdog_applies;
        use vd_core::audio::Source;
        assert!(watchdog_applies(true, true, Some(Source::Mic)));
        assert!(!watchdog_applies(true, true, Some(Source::System)));
        assert!(!watchdog_applies(false, true, Some(Source::Mic)));
        assert!(!watchdog_applies(true, false, Some(Source::Mic)));
        assert!(!watchdog_applies(true, true, None));
    }

    #[test]
    fn a_click_does_not_count_as_speech() {
        // #663: one or two loud ticks are the hotkey or a key click; they
        // must not arm the silence timer that ends the dictation.
        use super::SpeechMeter;
        let mut meter = SpeechMeter::default();
        meter.observe(0.4, true);
        meter.observe(0.3, true);
        for _ in 0..20 {
            meter.observe(0.0001, false);
        }
        assert!(!meter.speech_seen());

        // Two clicks a moment apart are still not a word.
        let mut meter = SpeechMeter::default();
        for _ in 0..6 {
            meter.observe(0.3, false);
            for _ in 0..4 {
                meter.observe(0.0001, false);
            }
        }
        assert!(!meter.speech_seen());
    }

    #[test]
    fn a_short_word_right_at_the_start_is_speech() {
        // "Да" is about 200 ms of voicing: a handful of ticks. Asking for a
        // quarter of a second of speech discarded it as silence and the
        // word was lost.
        use super::SpeechMeter;
        let mut meter = SpeechMeter::default();
        for _ in 0..5 {
            meter.observe(0.03, false);
        }
        assert!(meter.speech_seen());
        for _ in 0..20 {
            meter.observe(0.0001, false);
        }
        assert!(meter.speech_seen(), "speech stays seen once heard");
    }

    #[test]
    fn a_quiet_voice_over_a_quiet_floor_counts_as_speech() {
        // A very quiet microphone never reaches the voice level; a signal
        // that stands above the recent floor for 400 ms is its user speaking.
        use super::SpeechMeter;
        let mut meter = SpeechMeter::default();
        for _ in 0..30 {
            meter.observe(0.0005, false);
        }
        for _ in 0..13 {
            meter.observe(0.004, false);
        }
        assert!(meter.speech_seen(), "about 430 ms of quiet signal");
    }

    #[test]
    fn steady_room_noise_is_not_speech() {
        // Room tone just above the silence floor is what a phantom "Okay."
        // was made of (#663): it must not arm the silence timer.
        use super::SpeechMeter;
        for level in [0.003, 0.004, 0.008] {
            let mut meter = SpeechMeter::default();
            for _ in 0..600 {
                meter.observe(level, false);
            }
            assert!(!meter.speech_seen(), "steady {level}");
        }
        // Pure silence is not speech either, however long.
        let mut meter = SpeechMeter::default();
        for _ in 0..600 {
            meter.observe(0.0005, false);
        }
        assert!(!meter.speech_seen());
    }

    /// One dictation as the level thread sees it (#662, #663): the real
    /// pipeline measures the level and the VAD from device callbacks, and
    /// every 33 ms one tick is classified and observed until the auto-stop.
    #[derive(Debug)]
    struct Dictation {
        /// Speech heard by the time the recording ended.
        speech_seen: bool,
        /// Milliseconds of recording before the auto-stop fired.
        stopped_after_ms: u32,
        /// Longest run of voice ticks.
        voice_run_ms: u32,
        /// Quiet signal that stood above the recent floor.
        quiet_signal_ms: u32,
        /// The recording carried signal above digital silence (#742).
        has_signal: bool,
        /// One character per tick: `S` speech, `s` silent, `n` noise.
        trace: String,
    }

    const DEVICE_RATE: u32 = 48_000;

    /// Brown noise of the given RMS: the colour of room tone.
    fn room_tone(samples: usize, seed: u64, rms: f32) -> Vec<f32> {
        let mut state = seed | 1;
        let mut brown = 0.0f32;
        let mut out = Vec::with_capacity(samples);
        for _ in 0..samples {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let white = ((state >> 33) as f32 / 2147483648.0) - 1.0;
            brown = 0.995 * brown + white * 0.1;
            out.push(brown);
        }
        let energy = (out.iter().map(|s| s * s).sum::<f32>() / samples.max(1) as f32).sqrt();
        if energy > 0.0 {
            for s in &mut out {
                *s *= rms / energy;
            }
        }
        out
    }

    /// Resample a 16 kHz mono clip to the device rate (linear interpolation).
    fn to_device_rate(word: &[f32]) -> Vec<f32> {
        let ratio = (DEVICE_RATE / 16_000) as usize;
        let step = 16_000.0 / DEVICE_RATE as f32;
        (0..word.len() * ratio)
            .map(|i| {
                let pos = i as f32 * step;
                let a = (pos.floor() as usize).min(word.len().saturating_sub(1));
                let b = (a + 1).min(word.len() - 1);
                let f = pos - a as f32;
                word[a] * (1.0 - f) + word[b] * f
            })
            .collect()
    }

    /// Speak `word` (16 kHz mono, scaled by `gain`) into a room with the
    /// given tone and run what the level thread does with it.
    fn dictate(
        word: &[f32],
        gain: f32,
        idle_ms: u32,
        pre_word_ms: u32,
        room_rms: f32,
        auto_stop_ms: u32,
    ) -> Dictation {
        use super::{classify_tick, next_silent_since, LevelTick, SpeechMeter, LEVEL_TICK_MS};
        use std::time::{Duration, Instant};
        use vd_core::audio::{AudioPipeline, CaptureConfig};
        let per_ms = DEVICE_RATE as usize / 1000;
        let idle = idle_ms as usize * per_ms;
        let start = idle + pre_word_ms as usize * per_ms;
        // A minute is longer than any auto-stop.
        let mut input = room_tone(60 * DEVICE_RATE as usize, 7, room_rms);
        let spoken = to_device_rate(word);
        for (i, s) in spoken.iter().enumerate() {
            if let Some(slot) = input.get_mut(start + i) {
                *slot += s * gain;
            }
        }
        let mut pipeline = AudioPipeline::new(&CaptureConfig::default(), DEVICE_RATE, 1);
        let mut meter = SpeechMeter::default();
        let mut silent_since = None;
        let mut trace = String::new();
        let mut t_ms = 0u32;
        let mut next_tick = 0u32;
        // One clock for the whole dictation: simulated time only. Taking a
        // fresh `Instant::now()` per tick added the real processing time of
        // the chunks to the silence timer, which on a slow runner stopped a
        // room-tone recording 140 ms before the limit (#760).
        let base = Instant::now();
        for chunk in input.chunks(DEVICE_RATE as usize / 100) {
            pipeline.push_interleaved(chunk);
            t_ms += 10;
            if t_ms < next_tick {
                continue;
            }
            next_tick += LEVEL_TICK_MS;
            if (t_ms as usize) < idle_ms as usize {
                continue;
            }
            let level = pipeline.last_level();
            let now = base + Duration::from_millis(t_ms as u64);
            let tick = classify_tick(level.rms, level.speech, false);
            meter.observe(level.rms, level.speech);
            silent_since = next_silent_since(silent_since, tick, meter.quiet_voice_active(), now);
            trace.push(match tick {
                LevelTick::Speech => 'S',
                LevelTick::Silent => 's',
                LevelTick::Noise => 'n',
                LevelTick::Muted => 'm',
            });
            let silent_ms = silent_since
                .map(|since| now.saturating_duration_since(since).as_millis() as u32)
                .unwrap_or(0);
            let done = matches!(tick, LevelTick::Silent | LevelTick::Noise)
                && silent_ms >= auto_stop_ms
                || trace.len() >= 30_000 / LEVEL_TICK_MS as usize;
            if done {
                break;
            }
        }
        Dictation {
            speech_seen: meter.speech_seen(),
            stopped_after_ms: t_ms.saturating_sub(idle_ms),
            voice_run_ms: meter.best_voice_run_ms,
            quiet_signal_ms: meter.signal_ms,
            has_signal: meter.has_signal(),
            trace,
        }
    }

    /// A voicing of the given length with soft edges: the shape of a word.
    fn voiced(ms: u32, amplitude: f32) -> Vec<f32> {
        let n = ms as usize * 16;
        (0..n)
            .map(|i| {
                let edge = (i.min(n - 1 - i) as f32 / 160.0).min(1.0);
                amplitude * edge * (2.0 * std::f32::consts::PI * 190.0 * i as f32 / 16_000.0).sin()
            })
            .collect()
    }

    #[test]
    fn a_word_through_the_real_pipeline_is_heard_and_a_room_is_not() {
        use super::SILENCE_RMS;
        // A short word right after the hotkey press, in a quiet room. The
        // VAD holds the speech flag for its hangover after the word, so the
        // silence timer starts about a third of a second later.
        let word = dictate(&voiced(180, 0.05), 1.0, 0, 200, 0.001, 5000);
        assert!(word.speech_seen, "{word:?}");
        assert!((5300..5900).contains(&word.stopped_after_ms), "{word:?}");

        // The same word from a quiet microphone: three times quieter than
        // the speech level, with the room tone not far below.
        let quiet = dictate(&voiced(180, 0.05), 0.2, 1000, 200, 0.001, 5000);
        assert!(quiet.speech_seen, "{quiet:?}");

        // A very quiet, short word (#742): even when the speech rules are
        // missed, the clip carries signal above digital silence and is
        // transcribed instead of being discarded.
        // Peak about 0.012, rms about 0.009: below the 0.01 speech level
        // but well above the 0.00625 digital-silence guard.
        let faint = dictate(&voiced(180, 0.05), 0.25, 1000, 200, 0.001, 5000);
        assert!(faint.has_signal, "quiet word must carry signal: {faint:?}");

        // Room tone alone is not a speaker: the recording is discarded at
        // the auto-stop. A steady room above the silence floor stops at the
        // limit too (#741): its ticks count as silence.
        for room in [SILENCE_RMS / 2.0, 0.002, 0.003, 0.006] {
            let alone = dictate(&[], 1.0, 0, 0, room, 5000);
            assert!(!alone.speech_seen, "room {room}: {alone:?}");
            assert!(!alone.has_signal, "room {room} has no word: {alone:?}");
            assert!(
                (4900..5900).contains(&alone.stopped_after_ms),
                "room {room}: {alone:?}"
            );
        }

        // A word said in a noisy room still stops the recording five seconds
        // after it (#741).
        let noisy = dictate(&voiced(180, 0.05), 1.0, 1000, 200, 0.004, 5000);
        assert!(noisy.speech_seen, "{noisy:?}");
        assert!((5500..6600).contains(&noisy.stopped_after_ms), "{noisy:?}");

        // A click of the hotkey is not a word either.
        let mut click = vec![0.0; 16 * 8];
        for (i, s) in click.iter_mut().enumerate() {
            *s = 0.6 * (1.0 - i as f32 / 128.0);
        }
        let click = dictate(&click, 1.0, 0, 200, 0.001, 5000);
        assert!(!click.speech_seen, "{click:?}");
        assert!(
            !click.has_signal,
            "the hotkey click is not a word: {click:?}"
        );
    }

    #[test]
    #[ignore = "needs recorded words: point VD_SPEECH_FIXTURES at a folder of 16-bit mono PCM WAV files"]
    fn recorded_words_are_heard_through_the_real_pipeline() {
        use std::time::Instant;
        let dir = std::env::var("VD_SPEECH_FIXTURES").expect("VD_SPEECH_FIXTURES");
        let trace = std::env::var("VD_SPEECH_TRACE").is_ok();
        let mut words: Vec<(std::path::PathBuf, Vec<f32>)> = std::fs::read_dir(&dir)
            .expect("read fixtures folder")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "wav"))
            .filter(|p| {
                !p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("room"))
            })
            .map(|p| {
                let samples = crate::history::read_wav_samples(&p).expect("read wav");
                (p, samples)
            })
            .collect();
        words.sort_by(|a, b| a.0.file_name().cmp(&b.0.file_name()));
        assert!(!words.is_empty(), "no word recordings in {dir}");
        let start = Instant::now();
        let mut failures = Vec::new();
        for (path, samples) in &words {
            let name = path.file_name().unwrap().to_string_lossy();
            let peak = samples.iter().fold(0.0f32, |p, s| p.max(s.abs()));
            for (gain, idle_ms, pre_word_ms, room) in [
                (1.0, 0, 200, 0.001),
                (1.0, 1000, 200, 0.001),
                (0.3, 1000, 200, 0.001),
                (0.1, 1000, 200, 0.001),
                (0.1, 0, 0, 0.001),
                (1.0, 1000, 200, 0.004),
                (0.03, 1000, 200, 0.001),
            ] {
                let said = dictate(samples, gain, idle_ms, pre_word_ms, room, 5000);
                if trace {
                    eprintln!(
                        "{name} peak {peak:.3} gain {gain} idle {idle_ms} pre {pre_word_ms}: heard={} run {}ms quiet {}ms stopped {}ms {}",
                        said.speech_seen, said.voice_run_ms, said.quiet_signal_ms, said.stopped_after_ms, said.trace
                    );
                }
                failures.push(format!(
                    "{name} x{gain} idle {idle_ms} pre {pre_word_ms}: heard {} run {}ms quiet {}ms stopped {}ms",
                    said.speech_seen, said.voice_run_ms, said.quiet_signal_ms, said.stopped_after_ms
                ));
            }
        }
        eprintln!("{} words in {:?}", words.len(), start.elapsed());
        // A word at a normal or moderately quiet level is heard.
        for line in &failures {
            let heard = line.contains("heard true");
            let very_quiet = line.contains("x0.03");
            assert!(heard || very_quiet, "{line}");
        }
        eprintln!("{}", failures.join("\n"));
    }

    #[test]
    fn noise_is_silence_and_a_quiet_voice_holds_the_timer() {
        use super::{classify_tick, next_silent_since, LevelTick, SpeechMeter};
        use std::time::{Duration, Instant};
        assert_eq!(classify_tick(0.004, false, false), LevelTick::Noise);
        assert_eq!(classify_tick(0.001, false, false), LevelTick::Silent);
        assert_eq!(classify_tick(0.004, true, false), LevelTick::Speech);
        assert_eq!(classify_tick(0.05, true, true), LevelTick::Muted);

        let start = Instant::now();
        let later = start + Duration::from_millis(300);
        assert_eq!(
            next_silent_since(None, LevelTick::Silent, false, start),
            Some(start)
        );
        // A steady room runs the timer like true silence does (#741): a room
        // above the silence floor used to never auto-stop.
        assert_eq!(
            next_silent_since(None, LevelTick::Noise, false, later),
            Some(later)
        );
        assert_eq!(
            next_silent_since(Some(start), LevelTick::Noise, false, later),
            Some(start)
        );
        // A quiet voice standing above the floor holds the timer.
        assert_eq!(
            next_silent_since(Some(start), LevelTick::Noise, true, later),
            None
        );
        assert_eq!(next_silent_since(None, LevelTick::Noise, true, later), None);
        // Speech and a pause restart it.
        assert_eq!(
            next_silent_since(Some(start), LevelTick::Speech, false, later),
            None
        );
        assert_eq!(
            next_silent_since(Some(start), LevelTick::Muted, false, later),
            None
        );

        // The meter's own run: 200 ms of a quiet voice over the floor is a
        // voice (#742), a pause ends it, and a steady room never stands out.
        let mut quiet = SpeechMeter::default();
        for _ in 0..30 {
            quiet.observe(0.001, false);
        }
        assert!(!quiet.quiet_voice_active());
        for _ in 0..6 {
            quiet.observe(0.004, false);
        }
        assert!(!quiet.quiet_voice_active(), "198 ms is still short");
        quiet.observe(0.004, false);
        assert!(quiet.quiet_voice_active(), "231 ms of a quiet voice");
        quiet.observe(0.001, false);
        assert!(!quiet.quiet_voice_active(), "the voice ended");
        let mut room = SpeechMeter::default();
        for _ in 0..60 {
            room.observe(0.004, false);
        }
        assert!(!room.quiet_voice_active(), "a steady room is not a voice");
        assert!(!room.has_signal(), "a steady room carries no word");
    }

    #[test]
    fn a_short_very_quiet_word_carries_signal_even_without_speech_ticks() {
        // #742: a 3%-level word peaks around 0.007-0.012 rms; even if it
        // never satisfies the speech rules, the recording holds real signal
        // above digital silence and must be transcribed, not discarded.
        use super::SpeechMeter;
        let mut word = SpeechMeter::default();
        for _ in 0..30 {
            word.observe(0.001, false);
        }
        for _ in 0..6 {
            word.observe(0.008, false);
        }
        assert!(!word.speech_seen(), "a short quiet word may miss the rules");
        assert!(
            word.has_signal(),
            "but its level stands above digital silence"
        );
        let mut tone = SpeechMeter::default();
        for _ in 0..60 {
            tone.observe(0.006, false);
        }
        assert!(!tone.speech_seen());
        assert!(!tone.has_signal(), "plain room tone stays discarded");
    }

    #[test]
    fn capture_config_clamps_auto_stop() {
        let cfg = CaptureConfig {
            auto_stop_silence_ms: u32::MAX,
            ..Default::default()
        };
        assert_eq!(
            validate_capture_config(cfg).unwrap().auto_stop_silence_ms,
            30_000
        );
    }

    #[test]
    fn capture_config_rejects_non_finite_values() {
        let mut cfg = CaptureConfig::default();
        cfg.input_gain = f32::NAN;
        assert!(validate_capture_config(cfg.clone()).is_err());
        cfg.input_gain = 1.0;
        cfg.vad_margin_db = f32::INFINITY;
        assert!(validate_capture_config(cfg).is_err());
    }

    #[test]
    fn capture_config_clamps_hostile_ranges() {
        let cfg = CaptureConfig {
            tail_ms: u32::MAX,
            lazy_close_secs: u64::MAX,
            input_gain: 100.0,
            vad_margin_db: 0.0,
            ..Default::default()
        };
        let out = validate_capture_config(cfg).unwrap();
        assert_eq!(out.tail_ms, 2_000);
        assert_eq!(out.lazy_close_secs, 3_600);
        assert_eq!(out.input_gain, 8.0);
        assert_eq!(out.vad_margin_db, 1.0);
    }

    #[test]
    fn candidates_put_primary_then_priority_then_default() {
        let got = mic_candidates(Some("USB Mic"), &names(&["Headset", "USB Mic", "  "]));
        assert_eq!(
            got,
            vec![
                Some("USB Mic".to_string()),
                Some("Headset".to_string()),
                None
            ]
        );
    }

    #[test]
    fn candidates_use_priority_before_default_without_primary() {
        let got = mic_candidates(None, &names(&["Desk", "Desk", "Headset"]));
        assert_eq!(
            got,
            vec![Some("Desk".to_string()), Some("Headset".to_string()), None]
        );
    }

    #[test]
    fn candidates_always_end_with_system_default() {
        assert_eq!(mic_candidates(None, &[]), vec![None]);
        assert_eq!(mic_candidates(Some("  "), &[]), vec![None]);
    }

    #[test]
    fn default_candidate_is_not_skipped_without_a_skip_name() {
        assert!(!super::skipped_for_recovery(&None, None, true));
        assert!(!super::skipped_for_recovery(
            &Some("USB".into()),
            None,
            true
        ));
        assert!(super::skipped_for_recovery(
            &Some("USB".into()),
            Some("USB"),
            true
        ));
        assert!(!super::skipped_for_recovery(
            &Some("USB".into()),
            Some("USB"),
            false
        ));
    }

    #[test]
    fn explicit_microphone_is_strict_and_ignores_fallback_list() {
        let (got, strict) = capture_candidates(Some("USB Mic"), &names(&["Headset", "Desk"]));
        assert_eq!(got, vec![Some("USB Mic".to_string())]);
        assert!(strict);
        assert!(strict_capture_candidates(&got));
    }

    #[test]
    fn default_microphone_keeps_priority_and_default_fallback() {
        let (got, strict) = capture_candidates(Some("   "), &names(&["Desk", "Desk", "Headset"]));
        assert!(!strict);
        assert!(!strict_capture_candidates(&got));
        assert_eq!(
            got,
            vec![Some("Desk".to_string()), Some("Headset".to_string()), None]
        );
    }

    #[test]
    fn finish_capture_keeps_settings_io_outside_the_audio_lock() {
        // Source-level invariant (audit 0.1.112, L15): between the lock taken
        // for the finalization and its release there is no settings access.
        let src = include_str!("audio_manager.rs");
        let start = src
            .find("fn finish_capture(")
            .expect("finish_capture exists");
        let body = &src[start..];
        let lock_at = body
            .find("let mut inner = manager.inner.lock()")
            .expect("finalization lock");
        let drop_at = body[lock_at..].find("drop(inner);").expect("lock release") + lock_at;
        let under_lock = &body[lock_at..drop_at];
        assert!(
            !under_lock.contains("settings::"),
            "settings I/O must stay outside the audio lock"
        );
        assert!(
            body[drop_at..].contains("maybe_tune_input_gain(app, peak)"),
            "the gain tuning still runs, after the lock is released"
        );
    }
}
