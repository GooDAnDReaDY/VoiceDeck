//! Launcher bridge: a small status file that external launchers can read
//! without IPC. The app refreshes it every couple of seconds; stale files
//! mean the app is not running (#87).

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::Manager;

pub fn status_path() -> Option<PathBuf> {
    crate::paths::app_data_dir().map(|p| p.join("status.json"))
}

pub fn spawn_heartbeat(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        let mut last_error: Option<String> = None;
        loop {
            if let Err(e) = write_status(&app) {
                if last_error.as_deref() != Some(e.as_str()) {
                    log::warn!("status: {e}");
                    last_error = Some(e);
                }
            } else {
                last_error = None;
            }
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
    });
}

fn write_status(app: &tauri::AppHandle) -> Result<(), String> {
    let Some(path) = status_path() else {
        return Err("app data directory is not available".into());
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("create dir: {e}"))?;
    }
    let recording = app
        .state::<crate::hotkey_manager::HotkeyManager>()
        .inner
        .lock()
        .map(|g| g.recording)
        .unwrap_or(false);
    let settings = crate::settings::load(app);
    let model = settings.active_model.clone().unwrap_or_default();
    let model_name = std::path::Path::new(&model)
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default();
    let updated_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let body = serde_json::json!({
        "running": true,
        "recording": recording,
        "model": model,
        "model_name": model_name,
        "language": settings.dictation_language.unwrap_or_else(|| "auto".into()),
        "language_policy": settings.language_detection_policy.unwrap_or_else(|| "when_needed".into()),
        "version": env!("CARGO_PKG_VERSION"),
        "updated_at": updated_at,
    });
    let raw = serde_json::to_vec_pretty(&body).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, raw).map_err(|e| format!("write temp: {e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("rename: {e}"))?;
    Ok(())
}
