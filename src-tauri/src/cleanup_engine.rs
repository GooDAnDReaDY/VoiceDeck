//! Built-in cleanup model runtime (v17) integration.
//!
//! The model is loaded lazily from the private cleanup runtime component and
//! fails open to the legacy rule-based cleanup when unavailable so dictation
//! never blocks on a missing/broken model.

use cleanup_core::onnx::CleanupRuntime;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

static RUNTIME: OnceLock<Mutex<Option<CleanupRuntime>>> = OnceLock::new();
static RESOURCE_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Remember Tauri's resource directory so a bundled model is found on every
/// platform regardless of the executable layout.
pub(crate) fn set_resource_dir(dir: PathBuf) {
    let _ = RESOURCE_DIR.set(dir);
}

fn has_model_files(dir: &Path) -> bool {
    dir.join("cleanup_int8.onnx").is_file() && dir.join("tokenizer.json").is_file()
}

/// Directory containing `cleanup_int8.onnx` and `tokenizer.json` (and
/// optionally the ONNX Runtime dynamic library). The model is bundled with
/// the app resources for built-in availability; the runtime component dir
/// and an explicit override are also accepted for staged updates/tests.
pub(crate) fn model_dir() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(path) = std::env::var_os("VOICEDECK_CLEANUP_MODEL_DIR") {
        let path = PathBuf::from(path);
        if !path.as_os_str().is_empty() {
            candidates.push(path);
        }
    }
    if let Some(resource_dir) = RESOURCE_DIR.get() {
        candidates.push(resource_dir.join("cleanup").join("ru-v17"));
    }
    if let Some(dir) = crate::paths::runtime_dir() {
        candidates.push(dir.join("cleanup").join("ru-v17"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(parent.join("resources").join("cleanup").join("ru-v17"));
            candidates.push(parent.join("cleanup").join("ru-v17"));
        }
    }
    candidates.into_iter().find(|dir| has_model_files(dir))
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
