//! GPU backend quarantine (#405): a worker crash on vulkan/cuda during
//! inference downgrades the engine to CPU until the app is updated or the
//! user resets the quarantine explicitly. The state lives next to the
//! config so it survives restarts; a newer app version clears it
//! automatically so an update gets a second chance.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Quarantine {
    pub backend: String,
    pub reason: String,
    pub since: String,
    pub app_version: String,
    /// "auto" after a worker crash, "manual" is reserved for user resets.
    pub source: String,
}

pub fn state_path() -> Option<PathBuf> {
    #[cfg(any(test, debug_assertions))]
    if let Some(path) = std::env::var_os("VOICEDECK_QUARANTINE_FILE") {
        let path = PathBuf::from(path);
        if !path.as_os_str().is_empty() {
            return Some(path);
        }
    }
    crate::paths::voicedeck_dir().map(|dir| dir.join("asr_backend.json"))
}

fn write_state(state: Option<&Quarantine>) {
    let Some(path) = state_path() else {
        return;
    };
    match state {
        Some(state) => {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let body = serde_json::to_string_pretty(state).unwrap_or_default();
            if let Err(error) = std::fs::write(&path, body) {
                log::warn!("quarantine state write failed: {error}");
            }
        }
        None => {
            if let Err(error) = std::fs::remove_file(&path) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    log::warn!("quarantine state remove failed: {error}");
                }
            }
        }
    }
}

/// The persisted quarantine, if any. A state written by a different app
/// version is cleared on sight: an update is the natural second chance for a
/// GPU backend that crashed before it.
pub fn load() -> Option<Quarantine> {
    let path = state_path()?;
    let text = std::fs::read_to_string(&path).ok()?;
    let state: Quarantine = serde_json::from_str(&text).ok()?;
    if state.app_version != env!("CARGO_PKG_VERSION") {
        log::info!(
            "quarantine from app {} cleared by update to {}",
            state.app_version,
            env!("CARGO_PKG_VERSION")
        );
        write_state(None);
        return None;
    }
    Some(state)
}

/// True when this exact backend is quarantined.
pub fn is_quarantined(backend: &str) -> bool {
    load().is_some_and(|state| state.backend == backend)
}

/// Quarantine a backend after an inference crash. One notice per session is
/// published through [`publish_notice`].
pub fn mark(backend: &str, reason: &str) {
    let state = Quarantine {
        backend: backend.to_string(),
        reason: reason.to_string(),
        since: crate::history::now_rfc3339(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        source: "auto".to_string(),
    };
    write_state(Some(&state));
    NOTICE_SENT.store(false, Ordering::SeqCst);
    log::warn!("backend {backend} quarantined until reset: {reason}");
}

/// Explicit user reset (CLI flag or a future Studio action).
pub fn clear() {
    write_state(None);
    log::info!("backend quarantine cleared");
}

static NOTICE_SENT: AtomicBool = AtomicBool::new(false);

/// Publish the quarantine notice once per session, if a quarantine is active.
pub fn publish_notice(app: &tauri::AppHandle) {
    if NOTICE_SENT.swap(true, Ordering::SeqCst) {
        return;
    }
    let Some(state) = load() else {
        return;
    };
    crate::notices::publish(
        app,
        "asr.gpu_quarantined",
        "warn",
        &format!(
            "GPU disabled until reset: {}. Dictation continues on CPU.",
            state.reason
        ),
        serde_json::json!({ "backend": state.backend, "reason": state.reason }),
        0,
    );
}

static JUST_MARKED: AtomicBool = AtomicBool::new(false);

/// True exactly once after [`mark`]; the live dictation path uses it to retry
/// the interrupted session on CPU within the same call.
pub fn take_just_marked() -> bool {
    JUST_MARKED.swap(false, Ordering::SeqCst)
}

pub(crate) fn set_just_marked() {
    JUST_MARKED.store(true, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_write_load_clear_round_trip() {
        let path = std::env::temp_dir().join(format!("vd-quarantine-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        std::env::set_var("VOICEDECK_QUARANTINE_FILE", &path);
        mark("cuda", "inference worker exited");
        let state = load().expect("state");
        assert_eq!(state.backend, "cuda");
        assert_eq!(state.app_version, env!("CARGO_PKG_VERSION"));
        assert!(is_quarantined("cuda"));
        assert!(!is_quarantined("vulkan"));
        // A state from another app version is dropped on sight, so an update
        // gives the backend a second chance without a manual reset.
        let mut stale = state.clone();
        stale.app_version = "0.0.1-test".into();
        std::fs::write(&path, serde_json::to_string(&stale).unwrap()).expect("write");
        assert!(load().is_none());
        assert!(!path.exists(), "stale state is removed on sight");
        clear();
        assert!(load().is_none());
        std::env::remove_var("VOICEDECK_QUARANTINE_FILE");
        let _ = std::fs::remove_file(&path);
    }
}
