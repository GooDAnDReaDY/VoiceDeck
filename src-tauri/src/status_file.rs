//! Machine-readable recording state for status bars (Waybar, Polybar).
//!
//! The file is written atomically on every transition. `auto` resolves to
//! `$XDG_RUNTIME_DIR/voicedeck/status.json` on Linux and is disabled on other
//! platforms; `disabled` turns it off and any other value is a custom path.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::json;
use tauri::Manager;

#[derive(Deserialize)]
struct StatusProbe {
    #[serde(default)]
    app: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    updated_at: Option<u64>,
    #[serde(default)]
    pid: Option<u32>,
}

fn same_path(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

fn canonical_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(target_os = "linux")]
fn absolute_dir(value: std::ffi::OsString) -> Option<PathBuf> {
    let path = PathBuf::from(value);
    path.is_absolute().then_some(path)
}

#[cfg(target_os = "linux")]
fn auto_path() -> Option<PathBuf> {
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").and_then(absolute_dir) {
        return Some(runtime.join("voicedeck").join("status.json"));
    }
    if let Some(cache) = std::env::var_os("XDG_CACHE_HOME").and_then(absolute_dir) {
        return Some(cache.join("voicedeck").join("status.json"));
    }
    std::env::var_os("HOME")
        .and_then(absolute_dir)
        .map(|home| home.join(".cache").join("voicedeck").join("status.json"))
}

fn configured_path(value: Option<&str>) -> Option<PathBuf> {
    let value = value.map(str::trim).unwrap_or("auto");
    if value.is_empty() || value.eq_ignore_ascii_case("auto") {
        #[cfg(target_os = "linux")]
        return auto_path();
        #[cfg(not(target_os = "linux"))]
        return None;
    }
    if value.eq_ignore_ascii_case("disabled") || value.eq_ignore_ascii_case("off") {
        return None;
    }
    let path = PathBuf::from(value);
    if path.is_absolute() {
        Some(path)
    } else {
        crate::paths::voicedeck_dir().map(|dir| dir.join(path))
    }
}

fn protected_roots(app: &tauri::AppHandle) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(dir) = crate::paths::app_data_dir() {
        roots.push(canonical_path(&dir));
    }
    if let Some(dir) = crate::paths::voicedeck_dir() {
        roots.push(canonical_path(&dir));
    }
    if let Some(path) = crate::settings::path(app) {
        roots.push(canonical_path(&path));
    }
    roots
}

fn resolved_target(path: &Path) -> PathBuf {
    if let Ok(target) = std::fs::canonicalize(path) {
        return target;
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    canonical_path(parent).join(path.file_name().unwrap_or_default())
}

/// Reject directories, symlinks, VoiceDeck data files, and existing files that
/// are not a VoiceDeck status document. This runs both when saving the setting
/// and immediately before every write.
fn validate_target(path: &Path, protected: &[PathBuf]) -> Result<(), String> {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err("status file path must not be a symlink".into());
        }
        if meta.is_dir() {
            return Err("status file path is a directory".into());
        }
    }
    let target = resolved_target(path);
    if protected.iter().any(|root| target.starts_with(root)) {
        return Err("status file must stay outside VoiceDeck data directories".into());
    }
    match std::fs::metadata(path) {
        Ok(meta) => {
            if meta.len() > 64 * 1024 {
                return Err("status file is too large to be a VoiceDeck status file".into());
            }
            let text = std::fs::read_to_string(path)
                .map_err(|e| format!("read existing status file: {e}"))?;
            let probe: StatusProbe = serde_json::from_str(&text)
                .map_err(|_| "refusing to overwrite a non-VoiceDeck file".to_string())?;
            let ours = probe.app.as_deref() == Some("voicedeck")
                || (probe.state.is_some() && probe.updated_at.is_some() && probe.pid.is_some());
            if !ours {
                return Err("refusing to overwrite a non-VoiceDeck file".into());
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("inspect status file: {e}")),
    }
    Ok(())
}

fn write_payload(path: &Path, state: &str) -> Result<(), String> {
    let (text, tooltip) = match state {
        "recording" => ("REC", "VoiceDeck: recording"),
        _ => ("", "VoiceDeck: idle"),
    };
    let payload = json!({
        "app": "voicedeck",
        "state": state,
        "text": text,
        "class": state,
        "tooltip": tooltip,
        "pid": std::process::id(),
        "updated_at": crate::audio_manager::now_ms(),
    });
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create status dir: {e}"))?;
    }
    let body = format!("{payload}\n");
    crate::atomic_file::write_atomic(path, body.as_bytes())
        .map_err(|e| format!("write status file: {e}"))
}

/// Validate a value before it is persisted in settings.
pub fn validate(app: &tauri::AppHandle, value: &str) -> Result<(), String> {
    let Some(path) = configured_path(Some(value)) else {
        return Ok(());
    };
    validate_target(&path, &protected_roots(app))
}

/// Write the current state; a disabled/unresolvable path is a no-op.
pub fn write(app: &tauri::AppHandle, state: &str) {
    let Some(path) = configured_path(crate::settings::load(app).status_file.as_deref()) else {
        return;
    };
    if let Err(e) = validate_target(&path, &protected_roots(app)) {
        log::error!("status file {} refused: {e}", path.display());
        return;
    }
    if let Err(e) = write_payload(&path, state) {
        log::debug!("status file {}: {e}", path.display());
    }
}

/// Move an old status file to the terminal state after the setting changes.
/// Files that fail validation (VoiceDeck data, foreign files, symlinks) are
/// left untouched.
pub fn retire(app: &tauri::AppHandle, previous: &str) {
    let Some(old) = configured_path(Some(previous)) else {
        return;
    };
    if let Some(current) = configured_path(crate::settings::load(app).status_file.as_deref()) {
        if same_path(&old, &current) {
            return;
        }
    }
    if !old.exists() {
        return;
    }
    if validate_target(&old, &protected_roots(app)).is_ok() {
        if let Err(e) = write_payload(&old, "idle") {
            log::debug!("retire status file {}: {e}", old.display());
        }
    }
}

/// Re-resolve the path after a settings change and write the live state.
pub fn refresh(app: &tauri::AppHandle) {
    let recording = app
        .try_state::<crate::audio_manager::AudioManager>()
        .and_then(|manager| manager.inner.lock().ok().map(|inner| inner.recording))
        .unwrap_or(false);
    write(app, if recording { "recording" } else { "idle" });
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("vd-status-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn disabled_and_custom_paths_are_resolved() {
        assert!(configured_path(Some("disabled")).is_none());
        assert!(configured_path(Some("off")).is_none());
        assert_eq!(
            configured_path(Some("/tmp/voice.json")),
            Some(PathBuf::from("/tmp/voice.json"))
        );
    }

    #[test]
    fn a_relative_status_path_resolves_under_the_voice_deck_data_dir() {
        // #721: the path is relative to the app's data directory, never to
        // the working directory the app was started from.
        let dir = crate::paths::voicedeck_dir().expect("data directory");
        assert_eq!(
            configured_path(Some("waybar/voicedeck.json")),
            Some(dir.join("waybar").join("voicedeck.json"))
        );
    }

    #[test]
    fn refuses_foreign_and_voice_deck_data_files() {
        let root = temp_root("validate");
        let protected = root.join("data");
        std::fs::create_dir_all(&protected).unwrap();
        let settings = protected.join("settings.json");
        std::fs::write(&settings, r#"{"active_model":null}"#).unwrap();
        assert!(validate_target(&settings, &[canonical_path(&protected)]).is_err());

        let foreign = root.join("foreign.json");
        std::fs::write(&foreign, r#"{"hello":"world"}"#).unwrap();
        assert!(validate_target(&foreign, &[]).is_err());

        let ours = root.join("status.json");
        write_payload(&ours, "idle").unwrap();
        validate_target(&ours, &[canonical_path(&protected)]).unwrap();
        assert!(std::fs::read_to_string(&ours)
            .unwrap()
            .contains("\"app\":\"voicedeck\""));

        let legacy = root.join("legacy.json");
        std::fs::write(
            &legacy,
            r#"{"state":"idle","pid":1,"updated_at":1,"text":""}"#,
        )
        .unwrap();
        validate_target(&legacy, &[]).unwrap();

        let dir = root.join("dir");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(validate_target(&dir, &[]).is_err());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn retire_keeps_one_file_per_path() {
        let root = temp_root("retire");
        let old = root.join("old.json");
        write_payload(&old, "recording").unwrap();
        // Different paths are not equal; the helper itself only validates
        // and writes, so simulate the settings comparison here.
        assert!(!same_path(&old, &root.join("new.json")));
        write_payload(&old, "idle").unwrap();
        let text = std::fs::read_to_string(&old).unwrap();
        assert!(text.contains("\"state\":\"idle\""));
        let _ = std::fs::remove_dir_all(&root);
    }
}
