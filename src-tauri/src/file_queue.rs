//! File-transcription queue (#345): one local worker executes files in order,
//! reports progress between chunks and lets the UI cancel a job without
//! touching the live dictation path. The queue is process-wide because the
//! ASR worker is process-wide too.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

/// A running file job is cancellable until it enters the atomic commit phase.
pub(crate) const GATE_RUNNING: u8 = 0;
pub(crate) const GATE_CANCELLING: u8 = 1;
pub(crate) const GATE_COMMITTING: u8 = 2;

use serde::{Deserialize, Serialize};
use tauri::Emitter;

/// Large enough for a batch of 50+ lectures (#483) while still bounding the
/// in-memory queue listing.
const MAX_JOBS: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileJob {
    pub id: u64,
    pub original_filename: String,
    /// queued | running | done | failed | cancelled
    pub status: String,
    /// 0..100; 99 until the worker commits the history entry.
    pub progress: u8,
    pub duration_ms: u64,
    pub error: Option<String>,
    /// Stable input/decode error code such as `no_audio_stream` (#485).
    #[serde(default)]
    pub error_code: Option<String>,
    pub history_id: Option<String>,
    /// Sidecar transcript next to the source (#399), when written.
    pub txt_path: Option<String>,
    pub created_at: String,
    pub cancel_requested: bool,
}

struct Entry {
    job: FileJob,
    path: PathBuf,
    cancel: Arc<AtomicBool>,
    gate: Arc<AtomicU8>,
}

static QUEUE: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
static WAKE: Condvar = Condvar::new();
static WORKER: AtomicBool = AtomicBool::new(false);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn lock_queue() -> MutexGuard<'static, Vec<Entry>> {
    QUEUE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn terminal(status: &str) -> bool {
    matches!(status, "done" | "failed" | "cancelled")
}

/// Deterministic status machine used by the worker and cancellation.
pub(crate) fn transition(current: &str, action: &str) -> Option<&'static str> {
    match (current, action) {
        ("queued", "start") => Some("running"),
        ("queued", "cancel") => Some("cancelled"),
        ("running", "done") => Some("done"),
        ("running", "fail") => Some("failed"),
        ("running", "cancel") => Some("cancelled"),
        _ => None,
    }
}

/// Percentage shown while the worker is still running; 100 is reserved for a
/// committed result.
pub(crate) fn progress_pct(processed_ms: u64, total_ms: u64) -> u8 {
    if total_ms == 0 {
        return 0;
    }
    (processed_ms.saturating_mul(100) / total_ms).min(99) as u8
}

fn prune(queue: &mut Vec<Entry>) {
    while queue.len() > MAX_JOBS {
        let Some(position) = queue.iter().position(|entry| terminal(&entry.job.status)) else {
            break;
        };
        queue.remove(position);
    }
}

fn emit_job(app: &tauri::AppHandle, job: &FileJob) {
    let _ = app.emit("file-job-updated", job.clone());
}

fn publish(app: &tauri::AppHandle, id: u64) {
    let job = lock_queue()
        .iter()
        .find(|entry| entry.job.id == id)
        .map(|entry| entry.job.clone());
    if let Some(job) = job {
        emit_job(app, &job);
    }
}

fn set_progress(id: u64, pct: u8) -> bool {
    let mut queue = lock_queue();
    let Some(entry) = queue.iter_mut().find(|entry| entry.job.id == id) else {
        return false;
    };
    if entry.job.status == "running" && pct > entry.job.progress {
        entry.job.progress = pct;
        true
    } else {
        false
    }
}

fn ensure_worker(app: &tauri::AppHandle) -> bool {
    if WORKER.swap(true, Ordering::SeqCst) {
        return true;
    }
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("vd-file-queue".into())
        .spawn(move || worker_loop(app));
    match spawned {
        Ok(_) => true,
        Err(error) => {
            WORKER.store(false, Ordering::SeqCst);
            log::error!("file queue: could not start worker: {error}");
            false
        }
    }
}

fn worker_loop(app: tauri::AppHandle) {
    loop {
        let (id, path, filename, cancel, gate) = {
            let mut queue = lock_queue();
            loop {
                if let Some(entry) = queue.iter_mut().find(|entry| entry.job.status == "queued") {
                    if let Some(next) = transition(&entry.job.status, "start") {
                        entry.job.status = next.to_string();
                    }
                    entry.job.progress = 0;
                    break (
                        entry.job.id,
                        entry.path.clone(),
                        entry.job.original_filename.clone(),
                        entry.cancel.clone(),
                        entry.gate.clone(),
                    );
                }
                queue = WAKE
                    .wait(queue)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        };
        publish(&app, id);

        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::file_transcribe::transcribe_job(
                &app,
                &path,
                &filename,
                &cancel,
                &gate,
                &mut |processed_ms, total_ms| {
                    let pct = progress_pct(processed_ms, total_ms);
                    if set_progress(id, pct) {
                        publish(&app, id);
                    }
                },
            )
        }));

        let cancelled = cancel.load(Ordering::Relaxed);
        let (action, error, error_code, history_id, duration_ms, txt_path) = match outcome {
            Ok(Ok(outcome)) => (
                if outcome.cancelled { "cancel" } else { "done" },
                None,
                None,
                outcome.history.map(|entry| entry.id),
                outcome.duration_ms,
                outcome.txt_path,
            ),
            Ok(Err(error)) => {
                let code = error.code_str().map(str::to_string);
                if let Some(code) = code.as_deref() {
                    if let Err(record_error) =
                        crate::history::record_file_failed(&app, &filename, code)
                    {
                        log::warn!("file queue: failed history entry not stored: {record_error}");
                    }
                }
                ("fail", Some(error.to_string()), code, None, 0, None)
            }
            Err(_) => (
                "fail",
                Some("file transcription panicked".to_string()),
                None,
                None,
                0,
                None,
            ),
        };

        let updated = {
            let mut queue = lock_queue();
            queue
                .iter_mut()
                .find(|entry| entry.job.id == id)
                .map(|entry| {
                    if let Some(next) = transition(&entry.job.status, action) {
                        entry.job.status = next.to_string();
                    }
                    if action == "done" {
                        entry.job.progress = 100;
                    }
                    entry.job.error = error.clone();
                    entry.job.error_code = error_code.clone();
                    entry.job.history_id = history_id;
                    entry.job.duration_ms = duration_ms;
                    entry.job.txt_path = txt_path.clone();
                    if action == "done" {
                        entry.job.cancel_requested = false;
                    } else {
                        entry.job.cancel_requested = cancelled;
                    }
                    entry.job.clone()
                })
        };
        if let Some(job) = updated {
            if action == "fail" {
                let code = job.error_code.as_deref();
                let message = code
                    .map(|code| file_error_notice(&app, code))
                    .unwrap_or_else(|| {
                        job.error
                            .clone()
                            .unwrap_or_else(|| "File transcription failed".to_string())
                    });
                crate::notices::publish(
                    &app,
                    "file.failed",
                    "error",
                    &message,
                    serde_json::json!({
                        "id": job.id,
                        "file": job.original_filename,
                        "error_code": code,
                    }),
                    15_000,
                );
            }
            emit_job(&app, &job);
            let _ = app.emit("history-updated", ());
        }
    }
}

/// Localized notice text for the stable file error codes (#485).
fn file_error_notice(app: &tauri::AppHandle, code: &str) -> String {
    match code {
        "no_audio_stream" => crate::overlay::localized_message(
            app,
            "В файле нет звуковой дорожки",
            "The file has no audio stream",
        ),
        "decode_failed" => crate::overlay::localized_message(
            app,
            "Не удалось декодировать аудиофайл",
            "The audio file could not be decoded",
        ),
        "empty_audio" => crate::overlay::localized_message(
            app,
            "Аудиофайл пуст, слишком короткий или без речи",
            "The audio file is empty, too short or has no speech",
        ),
        "unsupported_container" => crate::overlay::localized_message(
            app,
            "Формат контейнера не поддерживается",
            "The audio container is not supported",
        ),
        _ => crate::overlay::localized_message(
            app,
            "Не удалось расшифровать файл",
            "File transcription failed",
        ),
    }
}

/// Validate and append a file. The worker is started lazily; validation keeps
/// unsupported or oversized paths out of the queue entirely.
pub fn enqueue(app: &tauri::AppHandle, path: PathBuf) -> Result<FileJob, String> {
    crate::mode_setup::prepare(app, "file_transcription")?;
    if !crate::settings::load(app)
        .file_transcription_enabled
        .unwrap_or(true)
    {
        return Err("file transcription is disabled in Labs".into());
    }
    crate::file_transcribe::validate_audio_path(&path)?;
    let original_filename = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string());
    let job = FileJob {
        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        original_filename,
        status: "queued".into(),
        progress: 0,
        duration_ms: 0,
        error: None,
        error_code: None,
        history_id: None,
        txt_path: None,
        created_at: crate::history::now_rfc3339(),
        cancel_requested: false,
    };
    {
        let mut queue = lock_queue();
        let active = queue
            .iter()
            .filter(|entry| !terminal(&entry.job.status))
            .count();
        if active >= MAX_JOBS {
            return Err("file queue is full".into());
        }
        queue.push(Entry {
            job: job.clone(),
            path: path.clone(),
            cancel: Arc::new(AtomicBool::new(false)),
            gate: Arc::new(AtomicU8::new(GATE_RUNNING)),
        });
        prune(&mut queue);
    }
    emit_job(app, &job);
    if !ensure_worker(app) {
        let failed = {
            let mut queue = lock_queue();
            queue
                .iter_mut()
                .find(|entry| entry.job.id == job.id)
                .map(|entry| {
                    entry.job.status = "failed".into();
                    entry.job.error = Some("could not start file queue worker".into());
                    entry.job.clone()
                })
        };
        if let Some(failed) = failed {
            emit_job(app, &failed);
        }
        return Err("could not start file queue worker".into());
    }
    WAKE.notify_one();
    Ok(job)
}

pub fn list() -> Vec<FileJob> {
    let mut jobs: Vec<FileJob> = lock_queue().iter().map(|entry| entry.job.clone()).collect();
    jobs.sort_by_key(|job| job.id);
    jobs
}

pub fn get(id: u64) -> Option<FileJob> {
    lock_queue()
        .iter()
        .find(|entry| entry.job.id == id)
        .map(|entry| entry.job.clone())
}

pub fn cancel(app: &tauri::AppHandle, id: u64) -> Result<FileJob, String> {
    let job = {
        let mut queue = lock_queue();
        let entry = queue
            .iter_mut()
            .find(|entry| entry.job.id == id)
            .ok_or("file job not found")?;
        if entry.job.status == "queued" {
            if let Some(next) = transition(&entry.job.status, "cancel") {
                entry.job.status = next.to_string();
            }
            entry.gate.store(GATE_CANCELLING, Ordering::Release);
            entry.cancel.store(true, Ordering::Relaxed);
        } else if entry.job.status == "running" {
            // Accepted only while the worker is still in a cancellable phase.
            // Once it acquired the commit gate, return the running state
            // instead of claiming a cancellation that can no longer happen.
            match entry.gate.compare_exchange(
                GATE_RUNNING,
                GATE_CANCELLING,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) | Err(GATE_CANCELLING) => entry.cancel.store(true, Ordering::Relaxed),
                Err(_) => {}
            }
        }
        entry.job.cancel_requested = entry.gate.load(Ordering::Acquire) != GATE_COMMITTING
            && entry.cancel.load(Ordering::Relaxed);
        entry.job.clone()
    };
    emit_job(app, &job);
    Ok(job)
}

#[tauri::command]
pub async fn enqueue_file_transcription(
    app: tauri::AppHandle,
    window: tauri::Window,
    path: String,
) -> Result<FileJob, String> {
    crate::require_desktop(&window)?;
    enqueue(&app, PathBuf::from(path))
}

#[tauri::command]
pub fn get_file_jobs(window: tauri::Window) -> Result<Vec<FileJob>, String> {
    crate::require_desktop(&window)?;
    Ok(list())
}

#[tauri::command]
pub async fn cancel_file_job(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: u64,
) -> Result<FileJob, String> {
    crate::require_desktop(&window)?;
    cancel(&app, id)
}

#[cfg(test)]
mod tests {
    use super::{progress_pct, terminal, transition, FileJob};

    #[test]
    fn progress_is_bounded_and_reserves_full_for_commit() {
        assert_eq!(progress_pct(0, 0), 0);
        assert_eq!(progress_pct(0, 10_000), 0);
        assert_eq!(progress_pct(5_000, 10_000), 50);
        assert_eq!(progress_pct(9_999, 10_000), 99);
        assert_eq!(progress_pct(10_000, 10_000), 99);
        assert_eq!(progress_pct(15_000, 10_000), 99);
    }

    #[test]
    fn statuses_follow_one_explicit_graph() {
        assert_eq!(transition("queued", "start"), Some("running"));
        assert_eq!(transition("queued", "cancel"), Some("cancelled"));
        assert_eq!(transition("running", "done"), Some("done"));
        assert_eq!(transition("running", "fail"), Some("failed"));
        assert_eq!(transition("running", "cancel"), Some("cancelled"));
        assert_eq!(transition("done", "start"), None);
        assert_eq!(transition("cancelled", "done"), None);
        assert!(terminal("done"));
        assert!(terminal("failed"));
        assert!(terminal("cancelled"));
        assert!(!terminal("running"));
    }

    #[test]
    fn job_json_exposes_the_queue_contract() {
        let job = FileJob {
            id: 7,
            original_filename: "meeting.m4a".into(),
            status: "queued".into(),
            progress: 0,
            duration_ms: 0,
            error: None,
            error_code: None,
            history_id: None,
            txt_path: None,
            created_at: "2026-12-14T12:00:00Z".into(),
            cancel_requested: false,
        };
        let value = serde_json::to_value(&job).expect("json");
        assert_eq!(value["id"], 7);
        assert_eq!(value["original_filename"], "meeting.m4a");
        assert_eq!(value["status"], "queued");
        assert_eq!(value["progress"], 0);
        assert!(value.get("error_code").is_some());
        assert!(value.get("history_id").is_some());
        assert!(value.get("path").is_none());
        let mut failed = job.clone();
        failed.status = "failed".into();
        failed.error_code = Some("no_audio_stream".into());
        let failed_json = serde_json::to_value(&failed).expect("json");
        assert_eq!(failed_json["error_code"], "no_audio_stream");
        let encoded = serde_json::to_string(&job).expect("encode");
        let decoded: FileJob = serde_json::from_str(&encoded).expect("decode");
        assert_eq!(decoded, job);
    }
}
