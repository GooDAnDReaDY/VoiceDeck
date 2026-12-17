//! Built-in cleanup model runtime (v17) integration.
//!
//! The model is loaded lazily from the private cleanup runtime component and
//! fails open to the legacy rule-based cleanup when unavailable so dictation
//! never blocks on a missing/broken model.

use cleanup_core::onnx::CleanupRuntime;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

static RUNTIME: OnceLock<Mutex<Option<CleanupRuntime>>> = OnceLock::new();

/// Directory containing `cleanup_int8.onnx` and `tokenizer.json` (and
/// optionally the ONNX Runtime dynamic library).
pub(crate) fn model_dir() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("VOICEDECK_CLEANUP_MODEL_DIR") {
        let path = PathBuf::from(path);
        if !path.as_os_str().is_empty() {
            return Some(path);
        }
    }
    crate::paths::runtime_dir().map(|dir| dir.join("cleanup").join("ru-v17"))
}

fn load(dir: &Path) -> Result<CleanupRuntime, String> {
    CleanupRuntime::load(
        &dir.join("cleanup_int8.onnx"),
        &dir.join("tokenizer.json"),
        None,
        2,
    )
}

/// Clean text with the built-in model. Returns `None` when the model is not
/// installed or inference fails; callers then keep the rule-based fallback.
pub(crate) fn cleanup_text(text: &str) -> Option<String> {
    if text.trim().is_empty() {
        return None;
    }
    let dir = model_dir()?;
    let cell = RUNTIME.get_or_init(|| Mutex::new(None));
    let mut guard = cell.lock().ok()?;
    if guard.is_none() {
        match load(&dir) {
            Ok(runtime) => *guard = Some(runtime),
            Err(error) => {
                log::warn!("cleanup model not loaded from {}: {error}", dir.display());
                return None;
            }
        }
    }
    let runtime = guard.as_mut()?;
    match runtime.cleanup(text) {
        Ok(cleaned) => Some(cleaned),
        Err(error) => {
            log::warn!("cleanup model inference failed: {error}");
            None
        }
    }
}
