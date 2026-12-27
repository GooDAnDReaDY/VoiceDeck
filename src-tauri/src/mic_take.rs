//! Microphone-only takes for the word wizard (#393).
//!
//! The dictation path cannot record a take: `capture_start` runs the whole
//! pipeline (preflight, ASR, cleanup, paste). The meeting recorder already
//! opens a microphone stream without any of that, so a take reuses its
//! capture thread and WAV writer: start the stream, collect into a pipeline,
//! stop, write one 16 kHz mono PCM file.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Manager};
use vd_core::audio::AudioPipeline;

use crate::meeting::{spawn_mic_capture, MonoWavWriter};

/// Sample rate the pipeline resamples to; also the WAV rate.
const TAKE_RATE: u32 = 16_000;
/// Hard cap on a take: the wizard asks for one word or one short phrase.
pub const MAX_TAKE_SECONDS: f32 = 8.0;
/// Shorter than this is a mis-press, not a take.
pub const MIN_TAKE_SECONDS: f32 = 0.3;

/// Set while a take holds the microphone, so dictation refuses to start a
/// second stream on the same device.
static TAKE_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Is a wizard take recording right now?
pub fn is_active() -> bool {
    TAKE_ACTIVE.load(Ordering::Relaxed)
}

/// Error of a take shorter than `MIN_TAKE_SECONDS`. `finish` has no app
/// handle to localize with, so the command that owns the UI words it.
pub const TAKE_TOO_SHORT: &str = "__take_too_short__";

/// A running microphone take. `finish` writes the WAV, `cancel` deletes it;
/// dropping without either still stops the stream and frees the flag.
pub struct MicTake {
    path: PathBuf,
    pipeline: Arc<Mutex<AudioPipeline>>,
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
    capture_error: Arc<Mutex<Option<String>>>,
}

fn take_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("app data dir: {e}"))?
        .join("wizard-takes");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let _ = crate::paths::ensure_private_dir(&dir);
    Ok(dir)
}

/// Remove takes left by a crash or a closed wizard window.
pub fn cleanup_stale_takes(app: &AppHandle) {
    let Ok(dir) = take_dir(app) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry
            .file_type()
            .map(|kind| kind.is_file())
            .unwrap_or(false)
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Open the microphone and start writing a take to a temp file.
pub fn start(app: &AppHandle) -> Result<MicTake, String> {
    // Dictation and a meeting both own the microphone while they run. The
    // session-start guard closes the window where both sides see "free" and
    // then open two streams; the flag below covers the take itself.
    let Some(_start_guard) = crate::audio_manager::try_begin_session_start() else {
        return Err(crate::overlay::localized_message(
            app,
            "Другая запись уже запускается — попробуйте через мгновение",
            "Another recording is starting; try again in a moment",
        ));
    };
    if crate::audio_manager::capture_active() {
        return Err(crate::overlay::localized_message(
            app,
            "Завершите текущую диктовку перед записью слова",
            "Stop the current dictation before recording a word",
        ));
    }
    if crate::meeting::is_active(app) {
        return Err(crate::overlay::localized_message(
            app,
            "Идёт запись встречи — остановите её перед мастером слов",
            "A meeting is recording; stop it before the word wizard",
        ));
    }
    if TAKE_ACTIVE.swap(true, Ordering::SeqCst) {
        return Err(crate::overlay::localized_message(
            app,
            "Слово уже записывается",
            "A word take is already being recorded",
        ));
    }
    let dir = match take_dir(app) {
        Ok(dir) => dir,
        Err(error) => {
            TAKE_ACTIVE.store(false, Ordering::SeqCst);
            return Err(error);
        }
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let path = dir.join(format!("take-{stamp}.wav"));
    // Claim the path now so a failure cannot leave the wizard with a stale one.
    if let Err(error) = std::fs::File::create(&path) {
        TAKE_ACTIVE.store(false, Ordering::SeqCst);
        return Err(format!("create {}: {error}", path.display()));
    }

    let settings = crate::settings::load(app);
    let config = vd_core::audio::CaptureConfig {
        input_gain: settings.input_gain.unwrap_or(1.0),
        ..Default::default()
    };
    let pipeline = Arc::new(Mutex::new(AudioPipeline::new(&config, TAKE_RATE, 1)));
    if let Ok(mut pipeline) = pipeline.lock() {
        pipeline.set_recording(true);
    }
    let stop = Arc::new(AtomicBool::new(false));
    let first_ms = Arc::new(AtomicU64::new(0));
    let capture_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let join = match spawn_mic_capture(
        settings.mic_device.clone(),
        Arc::clone(&pipeline),
        Arc::clone(&stop),
        first_ms,
        Arc::clone(&capture_error),
    ) {
        Ok(join) => join,
        Err(error) => {
            let _ = std::fs::remove_file(&path);
            TAKE_ACTIVE.store(false, Ordering::SeqCst);
            return Err(error);
        }
    };
    Ok(MicTake {
        path,
        pipeline,
        stop,
        join: Some(join),
        capture_error,
    })
}

impl MicTake {
    /// Stop the stream, write everything captured to the WAV and return its
    /// path. A take that is too short is deleted and reported as an error.
    pub fn finish(mut self) -> Result<PathBuf, String> {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        if let Some(error) = self.capture_error.lock().ok().and_then(|slot| slot.clone()) {
            let _ = std::fs::remove_file(&self.path);
            return Err(error);
        }
        let captured = self
            .pipeline
            .lock()
            .map(|mut pipeline| pipeline.take_store().drain())
            .unwrap_or_default();
        let max_samples = (TAKE_RATE as f32 * MAX_TAKE_SECONDS) as usize;
        let take = &captured[..captured.len().min(max_samples)];
        let min_samples = (TAKE_RATE as f32 * MIN_TAKE_SECONDS) as usize;
        if take.len() < min_samples {
            let _ = std::fs::remove_file(&self.path);
            return Err(TAKE_TOO_SHORT.into());
        }
        let mut wav = MonoWavWriter::new(&self.path)?;
        wav.write_samples(take)?;
        wav.finish()?;
        log::info!(
            "wizard take: {:?} ({:.2} s)",
            self.path.file_name(),
            take.len() as f32 / TAKE_RATE as f32
        );
        Ok(self.path.clone())
    }

    /// Abandon the take: delete the file. Dropping the value stops the
    /// stream.
    pub fn cancel(self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Drop for MicTake {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        TAKE_ACTIVE.store(false, Ordering::SeqCst);
    }
}
