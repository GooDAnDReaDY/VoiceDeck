//! Live bilingual captions (#391): offline real-time subtitles for system
//! audio or the microphone with local translation in a never-focusable
//! overlay window.
//!
//! Capture uses the existing audio pipeline in quiet mode (no dictation
//! island/status side effects). VAD pauses cut stable phrases, a bounded
//! queue drops stale drafts when translation falls behind, and every segment
//! is recognized and translated locally — no network fallback.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition};

const SAMPLE_RATE: usize = 16_000;
const MAX_SEGMENT_SAMPLES: usize = SAMPLE_RATE * 4;
const SILENCE_SAMPLES: usize = SAMPLE_RATE * 35 / 100;
const QUEUE_CAP: usize = 4;
const MAX_SESSION_SAMPLES: usize = SAMPLE_RATE * 600;

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct LiveCaptionsPrefs {
    pub source: String,
    pub from: String,
    pub to: String,
    pub show_original: bool,
    pub font_size: u32,
    pub opacity: u32,
    pub save_history: bool,
}

impl Default for LiveCaptionsPrefs {
    fn default() -> Self {
        Self {
            source: "mic".into(),
            from: "auto".into(),
            to: "ru".into(),
            show_original: true,
            font_size: 20,
            opacity: 80,
            save_history: false,
        }
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct LiveCaptionsState {
    pub active: bool,
    /// "listening" | "caption" | "error" | "stopped"
    pub status: String,
    pub source: String,
    pub translation: String,
    pub dropped: u64,
    pub message: Option<String>,
    /// Source actually used by the running capture ("mic"/"system"), or None
    /// when no session is capturing (#522).
    pub active_source: Option<String>,
    pub prefs: LiveCaptionsPrefs,
}

struct Session {
    stop: Arc<AtomicBool>,
    join: JoinHandle<()>,
}

#[derive(Default)]
pub struct LiveCaptionsManager {
    session: Mutex<Option<Session>>,
    last: Mutex<Option<LiveCaptionsState>>,
    /// Audio source of the active session; kept separate from settings so the
    /// UI can never claim a source that is not actually being captured (#522).
    active_source: Mutex<Option<String>>,
    /// Serializes generation checks with state emission so a late worker can
    /// never publish an active caption after the terminal stop event (#515).
    events: Mutex<()>,
    generation: AtomicU64,
}

fn emit_session_state(
    app: &AppHandle,
    id: u64,
    active: bool,
    status: &str,
    source: &str,
    translation: &str,
    dropped: u64,
    message: Option<&str>,
) -> bool {
    let mgr = app.state::<LiveCaptionsManager>();
    let _events = mgr.events.lock().unwrap_or_else(|e| e.into_inner());
    if mgr.generation.load(Ordering::SeqCst) != id {
        return false;
    }
    emit_state(app, active, status, source, translation, dropped, message);
    true
}

/// Validate a BCP-47-like language code or "auto" used by live captions.
pub(crate) fn normalize_language_code(raw: &str) -> Option<String> {
    let code = raw.trim().to_ascii_lowercase();
    if code == "auto" {
        return Some(code);
    }
    if code.is_empty() || code.len() > 16 {
        return None;
    }
    let mut parts = code.split('-');
    let base = parts.next()?;
    if !(2..=3).contains(&base.len()) || !base.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    for part in parts {
        if part.is_empty() || part.len() > 8 || !part.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
    }
    Some(code)
}

pub(crate) fn prefs_from_settings(settings: &crate::settings::Settings) -> LiveCaptionsPrefs {
    // Default to the microphone: users who say "live captions don't work"
    // after speaking are otherwise listening to an empty system-audio loop.
    let source = match settings.live_captions_source.as_deref() {
        Some("system") => "system",
        _ => "mic",
    };
    let from = settings
        .live_captions_from
        .as_deref()
        .and_then(normalize_language_code)
        .unwrap_or_else(|| "auto".into());
    let to = settings
        .live_captions_to
        .as_deref()
        .and_then(normalize_language_code)
        .filter(|code| code != "auto")
        .unwrap_or_else(|| "ru".into());
    LiveCaptionsPrefs {
        source: source.into(),
        from,
        to,
        show_original: settings.live_captions_show_original.unwrap_or(true),
        font_size: settings.live_captions_font_size.unwrap_or(20).clamp(12, 48),
        opacity: settings.live_captions_opacity.unwrap_or(80).clamp(20, 100),
        save_history: settings.live_captions_save_history.unwrap_or(false),
    }
}

pub fn is_active(app: &AppHandle) -> bool {
    app.try_state::<LiveCaptionsManager>()
        .and_then(|mgr| {
            mgr.session
                .lock()
                .ok()
                .map(|guard| guard.as_ref().is_some_and(|s| !s.join.is_finished()))
        })
        .unwrap_or(false)
}

fn emit_state(
    app: &AppHandle,
    active: bool,
    status: &str,
    source: &str,
    translation: &str,
    dropped: u64,
    message: Option<&str>,
) {
    let prefs = prefs_from_settings(&crate::settings::load(app));
    let active_source = if active {
        app.try_state::<LiveCaptionsManager>()
            .and_then(|mgr| mgr.active_source.lock().ok().and_then(|slot| slot.clone()))
    } else {
        None
    };
    let state = LiveCaptionsState {
        active,
        status: status.to_string(),
        source: source.to_string(),
        translation: translation.to_string(),
        dropped,
        message: message.map(str::to_string),
        active_source,
        prefs,
    };
    if let Ok(mut last) = app.state::<LiveCaptionsManager>().last.lock() {
        *last = Some(state.clone());
    }
    let _ = app.emit("live-captions", &state);
    log::info!(
        "live captions: status={status} source_chars={} translation_chars={} dropped={dropped}",
        state.source.chars().count(),
        state.translation.chars().count()
    );
}

/// Name of the monitor the live overlay was last placed on (#729). The
/// overlay is not draggable, so this is where the app put it; after a monitor
/// reconnect or a scale change the window can be moved by the OS and the
/// next resize or show brings it back to the same monitor instead of jumping.
static LIVE_MONITOR: Mutex<Option<String>> = Mutex::new(None);

/// Geometry of one monitor for the pure placement choice.
#[derive(Clone, Debug)]
struct MonitorBox {
    name: Option<String>,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl MonitorBox {
    fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }
}

/// Pick the monitor for the live overlay: the remembered one while it is
/// still connected, then the monitor holding the window centre, then the
/// cursor monitor, then the primary one, then the first available (#729).
fn pick_live_monitor(
    monitors: &[MonitorBox],
    saved: Option<&str>,
    window_center: Option<(f64, f64)>,
    cursor: Option<(f64, f64)>,
    primary_name: Option<&str>,
) -> Option<usize> {
    if monitors.is_empty() {
        return None;
    }
    if let Some(saved) = saved {
        if let Some(index) = monitors
            .iter()
            .position(|m| m.name.as_deref() == Some(saved))
        {
            return Some(index);
        }
    }
    if let Some((x, y)) = window_center {
        if let Some(index) = monitors.iter().position(|m| m.contains(x, y)) {
            return Some(index);
        }
    }
    if let Some((x, y)) = cursor {
        if let Some(index) = monitors.iter().position(|m| m.contains(x, y)) {
            return Some(index);
        }
    }
    if let Some(primary_name) = primary_name {
        if let Some(index) = monitors
            .iter()
            .position(|m| m.name.as_deref() == Some(primary_name))
        {
            return Some(index);
        }
    }
    Some(0)
}

fn position_live_window(
    app: &AppHandle,
    win: &tauri::WebviewWindow,
    prefer_window_monitor: bool,
) -> Result<(), String> {
    let cursor = app.cursor_position().ok();
    let monitors = app
        .available_monitors()
        .map_err(|e| format!("monitors: {e}"))?;
    let window_center = if prefer_window_monitor {
        win.outer_position().ok().and_then(|pos| {
            let size = win.outer_size().ok()?;
            Some((
                pos.x as f64 + size.width as f64 / 2.0,
                pos.y as f64 + size.height as f64 / 2.0,
            ))
        })
    } else {
        None
    };
    let primary = app.primary_monitor().ok().flatten();
    let boxes: Vec<MonitorBox> = monitors
        .iter()
        .map(|m| {
            let p = m.position();
            let s = m.size();
            MonitorBox {
                name: m.name().cloned(),
                x: p.x as f64,
                y: p.y as f64,
                width: s.width as f64,
                height: s.height as f64,
            }
        })
        .collect();
    let saved = LIVE_MONITOR.lock().ok().and_then(|slot| slot.clone());
    let primary_name = primary.as_ref().and_then(|m| m.name().cloned());
    let index = pick_live_monitor(
        &boxes,
        saved.as_deref(),
        window_center,
        cursor.map(|c| (c.x, c.y)),
        primary_name.as_deref(),
    )
    .ok_or("no monitor")?;
    let monitor = &monitors[index];
    if let Some(name) = &boxes[index].name {
        if let Ok(mut slot) = LIVE_MONITOR.lock() {
            *slot = Some(name.clone());
        }
    }
    let mpos = monitor.position();
    let msize = monitor.size();
    let win_size = win.outer_size().map_err(|e| format!("win size: {e}"))?;
    let x = mpos.x as f64 + (msize.width as f64 - win_size.width as f64) / 2.0;
    let y = mpos.y as f64 + msize.height as f64 - win_size.height as f64 - 72.0;
    let x = x.max(mpos.x as f64 + 16.0);
    let y = y.max(mpos.y as f64 + 16.0);
    win.set_position(PhysicalPosition::new(x as i32, y as i32))
        .map_err(|e| format!("set position: {e}"))?;
    Ok(())
}

/// Resize the live overlay from the webview and keep it anchored above the
/// bottom edge of the same monitor (#516).
#[tauri::command]
pub fn live_captions_set_height(
    app: tauri::AppHandle,
    window: tauri::Window,
    height: u32,
) -> Result<(), String> {
    if window.label() != "live" {
        return Err("live_captions_set_height is only available to the live window".into());
    }
    let win = app
        .get_webview_window("live")
        .ok_or("live captions window is unavailable")?;
    let height = height.clamp(110, 520) as f64;
    win.set_size(tauri::LogicalSize::new(860.0, height))
        .map_err(|e| format!("resize live captions: {e}"))?;
    position_live_window(&app, &win, true)?;
    Ok(())
}

fn show_live_window(app: &AppHandle) -> Result<(), String> {
    let win = app
        .get_webview_window("live")
        .ok_or("live captions window is unavailable")?;
    // Never steal focus from the call/video/app being captioned.
    let _ = win.set_focusable(false);
    let _ = win.set_ignore_cursor_events(true);
    position_live_window(app, &win, false)?;
    win.show().map_err(|e| format!("show live captions: {e}"))?;
    Ok(())
}

fn hide_live_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("live") {
        let _ = win.hide();
    }
}

#[tauri::command]
pub fn get_live_captions_state(app: tauri::AppHandle) -> LiveCaptionsState {
    let active = is_active(&app);
    let prefs = prefs_from_settings(&crate::settings::load(&app));
    let last = app
        .state::<LiveCaptionsManager>()
        .last
        .lock()
        .ok()
        .and_then(|guard| guard.clone());
    let running_source = app.try_state::<LiveCaptionsManager>().and_then(|mgr| {
        if active {
            mgr.active_source.lock().ok().and_then(|slot| slot.clone())
        } else {
            None
        }
    });
    match last {
        Some(mut state) => {
            state.active = active;
            state.prefs = prefs;
            state.active_source = running_source;
            if !active && state.status != "error" {
                state.status = "stopped".into();
            }
            state
        }
        None => LiveCaptionsState {
            active,
            status: if active { "listening" } else { "stopped" }.into(),
            source: String::new(),
            translation: String::new(),
            dropped: 0,
            message: None,
            active_source: running_source,
            prefs,
        },
    }
}

#[tauri::command]
pub fn get_live_captions_prefs(app: tauri::AppHandle) -> LiveCaptionsPrefs {
    prefs_from_settings(&crate::settings::load(&app))
}

fn refresh_state_prefs(app: &AppHandle, prefs: LiveCaptionsPrefs) {
    let mgr = app.state::<LiveCaptionsManager>();
    // #515: serialize the prefs snapshot/emit with session terminal events.
    // Without the events guard a settings save could clone listening(true)
    // before Stop emits stopped(false) and then publish that stale active
    // snapshot after the session already ended.
    let _events = mgr.events.lock().unwrap_or_else(|e| e.into_inner());
    let updated = mgr.last.lock().ok().and_then(|mut last| {
        let state = last.as_mut()?;
        state.prefs = prefs;
        Some(state.clone())
    });
    if let Some(state) = updated {
        let _ = app.emit("live-captions", &state);
    }
}

fn source_change_blocked(current_source: &str, running: Option<&str>, next_source: &str) -> bool {
    next_source != current_source && running.is_some_and(|running| running != next_source)
}

#[tauri::command(rename_all = "snake_case")]
#[allow(clippy::too_many_arguments)]
pub fn set_live_captions_prefs(
    app: tauri::AppHandle,
    source: Option<String>,
    from: Option<String>,
    to: Option<String>,
    show_original: Option<bool>,
    font_size: Option<u32>,
    opacity: Option<u32>,
    save_history: Option<bool>,
) -> Result<LiveCaptionsPrefs, String> {
    let source = match source {
        Some(value) if matches!(value.as_str(), "system" | "mic") => Some(value),
        Some(_) => return Err("invalid live captions source".into()),
        None => None,
    };
    let from = match from {
        Some(value) => {
            Some(normalize_language_code(&value).ok_or("invalid live captions source language")?)
        }
        None => None,
    };
    let to = match to {
        Some(value) => {
            let code =
                normalize_language_code(&value).ok_or("invalid live captions target language")?;
            if code == "auto" {
                return Err("invalid live captions target language".into());
            }
            Some(code)
        }
        None => None,
    };
    if let Some(next_source) = source.as_deref() {
        // #522: changing the source while a session is capturing would only
        // relabel settings while the old device keeps recording. Only treat
        // it as a change when it differs from the stored setting: clients
        // send the full prefs snapshot when toggling unrelated options, and a
        // source changed during startup must not reject save_history later.
        let current_source = prefs_from_settings(&crate::settings::load(&app)).source;
        let running = app
            .state::<LiveCaptionsManager>()
            .active_source
            .lock()
            .ok()
            .and_then(|slot| slot.clone());
        if source_change_blocked(&current_source, running.as_deref(), next_source) {
            return Err(
                "live captions are running on another source; stop them before changing the audio source"
                    .into(),
            );
        }
    }
    crate::settings::update(&app, |s| {
        if let Some(value) = source {
            s.live_captions_source = Some(value);
        }
        if let Some(value) = from {
            s.live_captions_from = Some(value);
        }
        if let Some(value) = to {
            s.live_captions_to = Some(value);
        }
        if let Some(value) = show_original {
            s.live_captions_show_original = Some(value);
        }
        if let Some(value) = font_size {
            s.live_captions_font_size = Some(value.clamp(12, 48));
        }
        if let Some(value) = opacity {
            s.live_captions_opacity = Some(value.clamp(20, 100));
        }
        if let Some(value) = save_history {
            s.live_captions_save_history = Some(value);
        }
    })?;
    let prefs = prefs_from_settings(&crate::settings::load(&app));
    let _ = app.emit("settings-changed", ());
    refresh_state_prefs(&app, prefs.clone());
    Ok(prefs)
}

pub fn start(app: &AppHandle) -> Result<(), String> {
    let Some(_start_guard) = crate::audio_manager::try_begin_session_start() else {
        return Err("another capture start is in progress".into());
    };
    let mgr = app.state::<LiveCaptionsManager>();
    let mut guard = mgr
        .session
        .lock()
        .map_err(|_| "live captions state poisoned")?;
    if let Some(old) = guard.as_ref() {
        if !old.join.is_finished() {
            return Err("live captions already active".into());
        }
    }
    if let Some(old) = guard.take() {
        let _ = old.join.join();
    }
    if crate::audio_manager::capture_active() {
        return Err("audio capture is active".into());
    }
    if crate::meeting::is_active(app) {
        return Err("meeting recording is active".into());
    }
    if crate::mic_take::is_active() {
        return Err("a word wizard take is recording".into());
    }
    crate::mode_setup::prepare(app, "live_captions")?;
    let settings = crate::settings::load(app);
    let model_path = settings
        .active_model
        .clone()
        .filter(|path| Path::new(path).is_file())
        .ok_or("no active speech model")?;
    let prefs = prefs_from_settings(&settings);

    let mut cfg = vd_core::audio::CaptureConfig::default();
    cfg.source = if prefs.source == "mic" {
        vd_core::audio::Source::Mic
    } else {
        vd_core::audio::Source::System
    };
    cfg.device = settings.mic_device.clone();
    cfg.channel = match settings.channel.as_deref() {
        Some("Left") => vd_core::audio::ChannelSelection::Left,
        Some("Right") => vd_core::audio::ChannelSelection::Right,
        Some("Mix") => vd_core::audio::ChannelSelection::Mix,
        Some(other) => vd_core::audio::ChannelSelection::Index(other.parse().unwrap_or(0)),
        None => vd_core::audio::ChannelSelection::Mix,
    };
    cfg.always_on = false;
    cfg.lazy_close_secs = 0;
    cfg.tail_ms = 200;
    cfg.input_gain = settings.input_gain.unwrap_or(1.0);
    cfg.vad_margin_db = match settings.vad_sensitivity.as_deref() {
        Some("low") => 12.0,
        Some("high") => 5.0,
        _ => 8.0,
    };
    cfg.auto_stop_silence_ms = 0;
    cfg.pre_roll_ms = 0;

    let am = app.state::<crate::audio_manager::AudioManager>();
    let started_source = if prefs.source == "mic" {
        "mic"
    } else {
        "system"
    };
    crate::audio_manager::start_capture_quiet(app, &am, cfg, true)?;
    if let Err(error) = show_live_window(app) {
        let _ = crate::audio_manager::stop_capture_quiet(app, &am);
        return Err(error);
    }
    if let Ok(mut slot) = mgr.active_source.lock() {
        *slot = Some(started_source.to_string());
    }
    let id = mgr.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = Arc::clone(&stop);
    let app_thread = app.clone();
    // #515: publish `listening` before the worker thread exists. A worker
    // that fails immediately (device denied, model load) then always reports
    // its terminal error after this state, never before it; and while the
    // session lock is held no concurrent Stop can publish `stopped` first.
    {
        let _events = mgr.events.lock().unwrap_or_else(|e| e.into_inner());
        if mgr.generation.load(Ordering::SeqCst) == id {
            emit_state(app, true, "listening", "", "", 0, None);
        }
    }
    let join = std::thread::spawn(move || {
        run_session(app_thread, stop_thread, started_source, model_path, id);
    });
    *guard = Some(Session { stop, join });
    drop(guard);
    log::info!("live captions: session started (source={started_source})");
    Ok(())
}

pub fn stop(app: &AppHandle) -> Result<(), String> {
    let mgr = app.state::<LiveCaptionsManager>();
    let mut guard = mgr
        .session
        .lock()
        .map_err(|_| "live captions state poisoned")?;
    let Some(session) = guard.as_ref() else {
        hide_live_window(app);
        return Ok(());
    };
    // #515: graceful stop. Do not bump the generation before the final drain:
    // the worker of this session must still process the tail audio and emit
    // exactly one terminal state. Only a timeout falls back to cancellation.
    session.stop.store(true, Ordering::Relaxed);
    let deadline = Instant::now() + Duration::from_secs(12);
    while !session.join.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    if session.join.is_finished() {
        if let Some(session) = guard.take() {
            let _ = session.join.join();
        }
    } else {
        let _events = mgr.events.lock().unwrap_or_else(|e| e.into_inner());
        if session.join.is_finished() {
            drop(_events);
            if let Some(session) = guard.take() {
                let _ = session.join.join();
            }
        } else {
            log::warn!("live captions: graceful stop timed out; cancelling session thread");
            mgr.generation.fetch_add(1, Ordering::SeqCst);
            if let Ok(mut slot) = mgr.active_source.lock() {
                *slot = None;
            }
            let _ = guard.take();
            hide_live_window(app);
            emit_state(app, false, "stopped", "", "", 0, None);
        }
    }
    drop(guard);
    Ok(())
}

pub fn toggle(app: &AppHandle) -> Result<(), String> {
    if is_active(app) {
        stop(app)
    } else {
        start(app)
    }
}

pub fn shutdown(app: &AppHandle) {
    let _ = stop(app);
    hide_live_window(app);
}

#[tauri::command]
pub async fn live_captions_start(app: tauri::AppHandle) -> Result<(), String> {
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || start(&app2))
        .await
        .map_err(|e| format!("join: {e}"))?
}

#[tauri::command]
pub async fn live_captions_stop(app: tauri::AppHandle) -> Result<(), String> {
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || stop(&app2))
        .await
        .map_err(|e| format!("join: {e}"))?
}

struct SegmentQueue {
    inner: Mutex<QueueInner>,
    ready: Condvar,
}

struct QueueInner {
    items: VecDeque<Vec<f32>>,
    closed: bool,
}

impl SegmentQueue {
    fn new() -> Self {
        Self {
            inner: Mutex::new(QueueInner {
                items: VecDeque::new(),
                closed: false,
            }),
            ready: Condvar::new(),
        }
    }

    /// Queue a phrase; when the bounded backlog is full the oldest draft is
    /// dropped so captions stay near real time (#391).
    fn push(&self, samples: Vec<f32>) -> bool {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut dropped = false;
        while guard.items.len() >= QUEUE_CAP {
            guard.items.pop_front();
            dropped = true;
        }
        guard.items.push_back(samples);
        self.ready.notify_one();
        dropped
    }

    fn pop(&self) -> Option<Vec<f32>> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(samples) = guard.items.pop_front() {
                return Some(samples);
            }
            if guard.closed {
                return None;
            }
            guard = self.ready.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn close(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.closed = true;
        self.ready.notify_all();
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .items
            .len()
    }
}

#[derive(Default, Clone)]
struct CaptionText {
    source: String,
    translation: String,
}

fn append_samples(all: &mut Vec<f32>, samples: &[f32], total: &mut u64, truncated: &mut bool) {
    *total += samples.len() as u64;
    if all.len() >= MAX_SESSION_SAMPLES {
        if !*truncated {
            *truncated = true;
            log::warn!("live captions: session audio capped at 10 minutes");
        }
        return;
    }
    let take = (MAX_SESSION_SAMPLES - all.len()).min(samples.len());
    all.extend_from_slice(&samples[..take]);
    if take < samples.len() && !*truncated {
        *truncated = true;
        log::warn!("live captions: session audio capped at 10 minutes");
    }
}

fn flush_segment(
    queue: &SegmentQueue,
    dropped: &AtomicU64,
    pending: &mut Vec<f32>,
    speech_seen: &mut bool,
    silence: &mut usize,
) {
    let mut segment = std::mem::take(pending);
    let was_speech = *speech_seen;
    *speech_seen = false;
    *silence = 0;
    if !was_speech || segment.is_empty() {
        return;
    }
    crate::streaming::normalize_segment(&mut segment);
    if queue.push(segment) {
        let count = dropped.fetch_add(1, Ordering::Relaxed) + 1;
        log::warn!("live captions: backlog full; dropped the oldest draft (total {count})");
    }
}

fn ensure_live_model(
    app: &AppHandle,
    em: &crate::engine_manager::EngineManager,
    path: &str,
) -> Result<(), String> {
    if !Path::new(path).is_file() {
        return Err("active model file missing".into());
    }
    // A different model is a switch: it waits for a live session instead of
    // being loaded into a worker mid-dictation (#669).
    crate::engine_manager::ensure_model_exclusive(app, em, path.to_string())
}

fn resolve_source_language(
    app: &AppHandle,
    em: &crate::engine_manager::EngineManager,
    samples: &[f32],
    settings: &crate::settings::Settings,
    prefs: &LiveCaptionsPrefs,
) -> Option<String> {
    if !prefs.from.eq_ignore_ascii_case("auto") {
        return normalize_language_code(&prefs.from).filter(|code| code != "auto");
    }
    if let Some(detected) = crate::engine_manager::detect_language_best_effort(app, em, samples) {
        if let Some(code) = normalize_language_code(&detected) {
            if code != "auto" {
                return Some(code);
            }
        }
    }
    for candidate in [
        &settings.translate_from,
        &settings.dictation_language,
        &settings.model_language,
    ] {
        if let Some(raw) = candidate.as_deref() {
            if let Some(code) = normalize_language_code(raw) {
                if code != "auto" {
                    return Some(code);
                }
            }
        }
    }
    None
}

fn worker_loop(
    app: AppHandle,
    queue: Arc<SegmentQueue>,
    dropped: Arc<AtomicU64>,
    texts: Arc<Mutex<CaptionText>>,
    model_path: String,
    id: u64,
) {
    let em = app.state::<crate::engine_manager::EngineManager>();
    while let Some(samples) = queue.pop() {
        if samples.is_empty() {
            continue;
        }
        // #515: even after a stop timeout invalidated this session's events,
        // drain the queued tail into the accumulator/history; only the UI
        // emits below are gated by the session generation check.
        let settings = crate::settings::load(&app);
        let prefs = prefs_from_settings(&settings);
        if let Err(error) = ensure_live_model(&app, &em, &model_path) {
            if error == crate::engine_manager::WORKER_BUSY {
                // A dictation owns the worker and the caption model differs
                // from the loaded one: the segment is skipped, not failed
                // (#669).
                log::info!("live captions: a dictation is using the worker; segment skipped");
                continue;
            }
            log::warn!("live captions: model load failed: {error}");
            let msg = crate::overlay::localized_message(
                &app,
                "Не удалось загрузить модель распознавания",
                "The speech model could not be loaded",
            );
            let _ = emit_session_state(
                &app,
                id,
                true,
                "listening",
                "",
                "",
                dropped.load(Ordering::Relaxed),
                Some(&msg),
            );
            continue;
        }
        let text = match crate::engine_manager::transcribe_clip_only(&em, &samples) {
            Ok(text) if !text.trim().is_empty() => text.trim().to_string(),
            Ok(_) => continue,
            Err(error) => {
                log::warn!("live captions: segment transcription failed: {error}");
                let msg = crate::overlay::localized_message(
                    &app,
                    "Ошибка распознавания",
                    "Recognition failed",
                );
                // #515: publish through the ordered session emitter so a
                // concurrent Stop cannot be followed by this stale snapshot.
                let _ = emit_session_state(
                    &app,
                    id,
                    true,
                    "listening",
                    "",
                    "",
                    dropped.load(Ordering::Relaxed),
                    Some(&msg),
                );
                continue;
            }
        };
        let cleaned = crate::streaming::caption_cleanup(&app, &settings, &text)
            .trim()
            .to_string();
        if cleaned.is_empty() || crate::streaming::is_short_hallucination(&cleaned, samples.len()) {
            continue;
        }
        let mut translation = String::new();
        let target = prefs.to.trim();
        if !target.is_empty() && !target.eq_ignore_ascii_case("off") {
            if let Some(source_lang) =
                resolve_source_language(&app, &em, &samples, &settings, &prefs)
            {
                if !source_lang.eq_ignore_ascii_case(target) {
                    if let Some(translated) =
                        crate::translation_mt::translate(&cleaned, &source_lang, target)
                    {
                        translation = translated.trim().to_string();
                    }
                }
            }
        }
        if let Ok(mut accumulator) = texts.lock() {
            if !accumulator.source.is_empty() {
                accumulator.source.push(' ');
            }
            accumulator.source.push_str(&cleaned);
            if !translation.is_empty() {
                if !accumulator.translation.is_empty() {
                    accumulator.translation.push(' ');
                }
                accumulator.translation.push_str(&translation);
            }
        }
        let _ = emit_session_state(
            &app,
            id,
            true,
            "caption",
            &cleaned,
            &translation,
            dropped.load(Ordering::Relaxed),
            None,
        );
    }
}

fn run_session(
    app: AppHandle,
    stop: Arc<AtomicBool>,
    source_label: &'static str,
    model_path: String,
    id: u64,
) {
    let queue = Arc::new(SegmentQueue::new());
    let dropped = Arc::new(AtomicU64::new(0));
    let texts = Arc::new(Mutex::new(CaptionText::default()));
    let worker = {
        let app = app.clone();
        let queue = Arc::clone(&queue);
        let dropped = Arc::clone(&dropped);
        let texts = Arc::clone(&texts);
        let model_path = model_path.clone();
        std::thread::spawn(move || worker_loop(app, queue, dropped, texts, model_path, id))
    };
    let am = app.state::<crate::audio_manager::AudioManager>();
    let mut pending: Vec<f32> = Vec::new();
    let mut speech_seen = false;
    let mut silence = 0usize;
    let mut all_samples: Vec<f32> = Vec::new();
    let mut total_samples = 0u64;
    let mut truncated = false;
    let mut capture_error: Option<String> = None;

    while !stop.load(Ordering::Relaxed) {
        match crate::audio_manager::drain_stream(&am) {
            Ok((samples, speech)) => {
                if !samples.is_empty() {
                    append_samples(
                        &mut all_samples,
                        &samples,
                        &mut total_samples,
                        &mut truncated,
                    );
                    pending.extend_from_slice(&samples);
                    if speech {
                        speech_seen = true;
                        silence = 0;
                    } else if speech_seen {
                        silence += samples.len();
                    }
                }
            }
            Err(error) => {
                capture_error = Some(error);
                break;
            }
        }
        if pending.len() >= MAX_SEGMENT_SAMPLES || (speech_seen && silence >= SILENCE_SAMPLES) {
            flush_segment(
                &queue,
                &dropped,
                &mut pending,
                &mut speech_seen,
                &mut silence,
            );
        }
        std::thread::sleep(Duration::from_millis(120));
    }

    if capture_error.is_none() {
        if let Ok((samples, speech)) = crate::audio_manager::drain_stream(&am) {
            if !samples.is_empty() {
                append_samples(
                    &mut all_samples,
                    &samples,
                    &mut total_samples,
                    &mut truncated,
                );
                pending.extend_from_slice(&samples);
                if speech {
                    speech_seen = true;
                }
            }
        }
    }
    if speech_seen && !pending.is_empty() {
        flush_segment(
            &queue,
            &dropped,
            &mut pending,
            &mut speech_seen,
            &mut silence,
        );
    }
    let _ = crate::audio_manager::stop_capture_quiet(&app, &am);
    queue.close();
    // #515: always drain the tail before recording history/terminal state.
    // stop() has its own timeout for UI cancellation; a late worker must not
    // outlive the stopped state and emit an active caption afterwards.
    while !worker.is_finished() {
        std::thread::sleep(Duration::from_millis(25));
    }
    let _ = worker.join();

    let accumulated = texts.lock().map(|text| text.clone()).unwrap_or_default();
    let settings = crate::settings::load(&app);
    if settings.live_captions_save_history.unwrap_or(false)
        && settings.save_history_enabled()
        && !accumulated.source.trim().is_empty()
        && !all_samples.is_empty()
    {
        let source_text = accumulated.source.trim().to_string();
        let translation_text = accumulated.translation.trim().to_string();
        let translation = (!translation_text.is_empty()).then_some(translation_text.as_str());
        match crate::history::record_with_duration(
            &app,
            &all_samples,
            total_samples * 1000 / SAMPLE_RATE as u64,
            &source_text,
            translation,
            source_label,
            "live-captions",
            &["live-captions".to_string()],
        ) {
            Ok(_) => {
                let _ = app.emit("history-updated", ());
            }
            Err(error) => log::warn!("live captions: history record failed: {error}"),
        }
    }
    {
        let mgr = app.state::<LiveCaptionsManager>();
        let _events = mgr.events.lock().unwrap_or_else(|e| e.into_inner());
        if mgr.generation.load(Ordering::SeqCst) != id {
            log::info!("live captions: stale session thread finished after stop");
            return;
        }
        if let Ok(mut slot) = mgr.active_source.lock() {
            // Only clear if this session still owns the active source.
            if slot.as_deref() == Some(source_label) {
                *slot = None;
            }
        }
        hide_live_window(&app);
        if let Some(error) = capture_error {
            log::warn!("live captions: capture error: {error}");
            let msg = crate::overlay::localized_error(&app, &error);
            emit_state(
                &app,
                false,
                "error",
                "",
                "",
                dropped.load(Ordering::Relaxed),
                Some(&msg),
            );
        } else {
            emit_state(
                &app,
                false,
                "stopped",
                "",
                "",
                dropped.load(Ordering::Relaxed),
                None,
            );
        }
    }
    log::info!(
        "live captions: session stopped, {} chars",
        accumulated.source.chars().count()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_codes_are_normalized_and_validated() {
        assert_eq!(normalize_language_code(" EN "), Some("en".into()));
        assert_eq!(normalize_language_code("zh-Hans"), Some("zh-hans".into()));
        assert_eq!(normalize_language_code("auto"), Some("auto".into()));
        for bad in ["", "e", "english", "en-", "-en", "en--us", "en!"] {
            assert!(normalize_language_code(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn prefs_defaults_and_clamps_follow_settings() {
        let prefs = prefs_from_settings(&crate::settings::Settings::default());
        assert_eq!(prefs, LiveCaptionsPrefs::default());
        assert_eq!(prefs.source, "mic");
        let system = prefs_from_settings(&crate::settings::Settings {
            live_captions_source: Some("system".into()),
            ..Default::default()
        });
        assert_eq!(system.source, "system");
        let settings = crate::settings::Settings {
            live_captions_source: Some("mic".into()),
            live_captions_from: Some("auto".into()),
            live_captions_to: Some("de".into()),
            live_captions_show_original: Some(false),
            live_captions_font_size: Some(99),
            live_captions_opacity: Some(5),
            live_captions_save_history: Some(true),
            ..Default::default()
        };
        let prefs = prefs_from_settings(&settings);
        assert_eq!(prefs.source, "mic");
        assert_eq!(prefs.from, "auto");
        assert_eq!(prefs.to, "de");
        assert!(!prefs.show_original);
        assert_eq!(prefs.font_size, 48);
        assert_eq!(prefs.opacity, 20);
        assert!(prefs.save_history);
    }

    #[test]
    fn the_overlay_stays_on_its_monitor_after_a_reconnect() {
        // #729: the remembered monitor wins over the cursor, and when it is
        // gone the window centre, cursor and primary monitor are tried.
        let a = super::MonitorBox {
            name: Some("A".into()),
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        };
        let b = super::MonitorBox {
            name: Some("B".into()),
            x: 1920.0,
            y: 0.0,
            width: 2560.0,
            height: 1440.0,
        };
        let monitors = vec![a, b];
        assert_eq!(
            super::pick_live_monitor(
                &monitors,
                Some("B"),
                Some((100.0, 100.0)),
                Some((100.0, 100.0)),
                Some("A")
            ),
            Some(1)
        );
        // Saved monitor disconnected: the window centre is on A.
        assert_eq!(
            super::pick_live_monitor(
                &monitors,
                Some("gone"),
                Some((100.0, 100.0)),
                Some((2000.0, 100.0)),
                Some("B")
            ),
            Some(0)
        );
        // No window centre: cursor, then primary, then first.
        assert_eq!(
            super::pick_live_monitor(&monitors, None, None, Some((2000.0, 100.0)), Some("A")),
            Some(1)
        );
        assert_eq!(
            super::pick_live_monitor(&monitors, None, None, None, Some("B")),
            Some(1)
        );
        assert_eq!(
            super::pick_live_monitor(&monitors, None, None, None, None),
            Some(0)
        );
        assert_eq!(super::pick_live_monitor(&[], None, None, None, None), None);
    }

    #[test]
    fn bounded_queue_drops_the_oldest_draft() {
        let queue = SegmentQueue::new();
        for id in 0..QUEUE_CAP {
            assert!(!queue.push(vec![id as f32]));
        }
        assert_eq!(queue.len(), QUEUE_CAP);
        assert!(queue.push(vec![99.0]));
        assert_eq!(queue.len(), QUEUE_CAP);
        queue.close();
        let first = queue.pop().expect("first queued segment");
        assert_eq!(first, vec![1.0]);
        let mut last = first;
        while let Some(item) = queue.pop() {
            last = item;
        }
        assert_eq!(last, vec![99.0]);
        assert!(queue.pop().is_none());
    }
    #[test]
    fn stale_source_snapshot_does_not_block_unrelated_prefs_saves() {
        // Source changed while capture was starting: settings say system,
        // active capture is still mic. Saving save_history sends source=system
        // and must be allowed; explicitly switching while running is blocked.
        assert!(!source_change_blocked("system", Some("mic"), "system"));
        assert!(source_change_blocked("mic", Some("mic"), "system"));
        assert!(!source_change_blocked("mic", Some("mic"), "mic"));
        assert!(!source_change_blocked("mic", None, "system"));
    }
}
