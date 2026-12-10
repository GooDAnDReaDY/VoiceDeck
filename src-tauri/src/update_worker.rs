//! Background update checks and staged installs.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::UpdaterExt;

const CHECK_INTERVAL: Duration = Duration::from_secs(3 * 60 * 60);
const STARTUP_DELAY: Duration = Duration::from_secs(10);
/// Opening the UI or the tray may ask for a check; keep it to one request a
/// minute so panel switches cannot hammer the update channel.
const UI_CHECK_THROTTLE_MS: u64 = 60_000;

static CHECKING: AtomicBool = AtomicBool::new(false);
static AVAILABLE: Mutex<Option<String>> = Mutex::new(None);
static LAST_CHECK_MS: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Serialize, Deserialize)]
struct PendingUpdate {
    version: String,
    raw_json: serde_json::Value,
    downloaded_at: u64,
}

struct CheckGuard;

impl CheckGuard {
    fn acquire() -> Option<Self> {
        CHECKING
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| Self)
    }
}

impl Drop for CheckGuard {
    fn drop(&mut self) {
        CHECKING.store(false, Ordering::SeqCst);
    }
}

fn pending_paths(app: &AppHandle) -> Option<(PathBuf, PathBuf)> {
    let dir = app.path().app_data_dir().ok()?.join("updates");
    Some((dir.join("pending.json"), dir.join("pending.pkg")))
}

fn read_meta(app: &AppHandle) -> Option<PendingUpdate> {
    let (meta_path, _) = pending_paths(app)?;
    let raw = std::fs::read_to_string(meta_path).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn pending_version(app: &AppHandle) -> Option<String> {
    read_meta(app).map(|meta| meta.version)
}

fn is_staged(app: &AppHandle, version: &str) -> bool {
    pending_version(app).as_deref() == Some(version)
        && pending_paths(app)
            .map(|(_, pkg_path)| pkg_path.is_file())
            .unwrap_or(false)
}

pub fn available_version(app: &AppHandle) -> Option<String> {
    if let Ok(guard) = AVAILABLE.lock() {
        if let Some(version) = guard.as_ref() {
            return Some(version.clone());
        }
    }
    pending_version(app)
}

fn set_available(app: &AppHandle, version: &str) {
    let changed = AVAILABLE
        .lock()
        .map(|mut guard| {
            if guard.as_deref() == Some(version) {
                false
            } else {
                *guard = Some(version.to_string());
                true
            }
        })
        .unwrap_or(false);
    if changed {
        crate::tray::refresh_menu(app);
        let _ = app.emit("update-available", version);
    }
}

fn clear_available(app: &AppHandle) {
    let had = AVAILABLE
        .lock()
        .map(|mut guard| guard.take().is_some())
        .unwrap_or(false);
    if had {
        crate::tray::refresh_menu(app);
        let _ = app.emit("update-available-cleared", ());
    }
}

pub fn clear_pending(app: &AppHandle) {
    let Some((meta_path, pkg_path)) = pending_paths(app) else {
        return;
    };
    let _ = std::fs::remove_file(meta_path.with_extension("json.tmp"));
    let _ = std::fs::remove_file(pkg_path.with_extension("pkg.tmp"));
    let _ = std::fs::remove_file(meta_path);
    let _ = std::fs::remove_file(pkg_path);
    let _ = app.emit("update-staged-cleared", ());
    clear_available(app);
}

fn write_pending(
    app: &AppHandle,
    update: &tauri_plugin_updater::Update,
    bytes: &[u8],
) -> Result<(), String> {
    let (meta_path, pkg_path) = pending_paths(app).ok_or("app data dir unavailable")?;
    let dir = meta_path.parent().ok_or("updates dir unavailable")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("create updates dir: {e}"))?;

    let pkg_tmp = pkg_path.with_extension("pkg.tmp");
    std::fs::write(&pkg_tmp, bytes).map_err(|e| format!("write pending package: {e}"))?;
    // std::fs::rename does not replace an existing file on Windows.
    let _ = std::fs::remove_file(&pkg_path);
    std::fs::rename(&pkg_tmp, &pkg_path).map_err(|e| format!("replace pending package: {e}"))?;

    let meta = PendingUpdate {
        version: update.version.clone(),
        raw_json: update.raw_json.clone(),
        downloaded_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    };
    let meta_tmp = meta_path.with_extension("json.tmp");
    std::fs::write(
        &meta_tmp,
        serde_json::to_vec(&meta).map_err(|e| format!("serialize pending update: {e}"))?,
    )
    .map_err(|e| format!("write pending metadata: {e}"))?;
    let _ = std::fs::remove_file(&meta_path);
    std::fs::rename(&meta_tmp, &meta_path).map_err(|e| format!("replace pending metadata: {e}"))?;
    Ok(())
}

/// Installs a staged package. `Ok(false)` means there is nothing valid to
/// install (caller may download); `Err` carries a terminal install failure.
/// On Windows the updater exits the process and the installer relaunches
/// VoiceDeck; other platforms restart after the package is applied.
fn install_staged(app: &AppHandle) -> Result<bool, String> {
    let Some((meta_path, pkg_path)) = pending_paths(app) else {
        return Ok(false);
    };
    let Some(meta) = read_meta(app) else {
        return Ok(false);
    };
    let Ok(bytes) = std::fs::read(&pkg_path) else {
        let _ = std::fs::remove_file(&meta_path);
        return Ok(false);
    };
    let updater = app.updater().map_err(|e| e.to_string())?;
    let Ok(Some(update)) = updater.restore_update(meta.raw_json) else {
        // The pending release is no longer newer than this build.
        let _ = std::fs::remove_file(&meta_path);
        let _ = std::fs::remove_file(&pkg_path);
        return Ok(false);
    };
    if update.version != meta.version || update.verify(&bytes).is_err() {
        let _ = std::fs::remove_file(&meta_path);
        let _ = std::fs::remove_file(&pkg_path);
        return Ok(false);
    }

    // Windows exits inside install(); remove the cache first so a relaunch
    // cannot install the same package again.
    let _ = std::fs::remove_file(&meta_path);
    let _ = std::fs::remove_file(&pkg_path);
    log::info!("auto update: installing staged {}", update.version);
    // Windows exits the process inside install(); stop llama-server/MT
    // workers and restore audio state first so nothing is orphaned.
    crate::shutdown_cleanup(app);
    update
        .install(&bytes)
        .map_err(|e| format!("install: {e}"))?;
    #[cfg(not(windows))]
    {
        app.restart();
    }
    #[cfg(windows)]
    {
        Ok(true)
    }
}

/// Startup install: automatic updates must be enabled.
pub fn install_pending(app: &AppHandle) {
    let settings = crate::settings::load(app);
    if !settings.update_silent.unwrap_or(false) || !settings.update_checks_enabled.unwrap_or(true) {
        return;
    }
    if let Err(e) = install_staged(app) {
        log::error!("auto update: staged install failed: {e}");
    }
}

fn install_remote_now(app: &AppHandle) -> Result<(), String> {
    let updater = app.updater().map_err(|e| e.to_string())?;
    let update = match tauri::async_runtime::block_on(updater.check()) {
        Ok(Some(update)) => update,
        Ok(None) => {
            clear_available(app);
            log::info!("update install: already up to date");
            return Err("update is no longer available".into());
        }
        Err(e) => {
            log::warn!("update install: check failed: {e}");
            return Err(format!("check: {e}"));
        }
    };
    log::info!("update install: installing {}", update.version);
    // Windows exits inside the install step of download_and_install(); clean
    // up children and audio state before that can terminate the process.
    crate::shutdown_cleanup(app);
    tauri::async_runtime::block_on(
        update.download_and_install(|_chunk: usize, _total: Option<u64>| {}, || {}),
    )
    .map_err(|e| format!("download/install: {e}"))?;
    #[cfg(not(windows))]
    {
        app.restart();
    }
    #[cfg(windows)]
    {
        Ok(())
    }
}

/// User-initiated install from the tray or Overview. Uses the staged package
/// when present, otherwise downloads and installs immediately. Returns the
/// terminal error so the caller can re-enable the action and show it.
pub fn install_now(app: &AppHandle) -> Result<(), String> {
    if install_staged(app)? {
        return Ok(());
    }
    install_remote_now(app)
}

fn run_check(app: &AppHandle, last_notified: &mut Option<String>) {
    let Some(_guard) = CheckGuard::acquire() else {
        return;
    };
    LAST_CHECK_MS.store(now_ms(), Ordering::Relaxed);
    let settings = crate::settings::load(app);
    if !settings.update_checks_enabled.unwrap_or(true) {
        return;
    }
    let auto = settings.update_silent.unwrap_or(false);
    let Ok(updater) = app.updater() else {
        log::warn!("auto update: updater unavailable");
        return;
    };
    let update = match tauri::async_runtime::block_on(updater.check()) {
        Ok(Some(update)) => update,
        Ok(None) => {
            clear_available(app);
            log::debug!("auto update: up to date");
            return;
        }
        Err(e) => {
            log::warn!("auto update: check failed: {e}");
            return;
        }
    };
    set_available(app, &update.version);

    if auto {
        if is_staged(app, &update.version) {
            log::debug!("auto update: {} already staged", update.version);
            return;
        }
        log::info!("auto update: downloading {}", update.version);
        let bytes = match tauri::async_runtime::block_on(
            update.download(|_chunk: usize, _total: Option<u64>| {}, || {}),
        ) {
            Ok(bytes) => bytes,
            Err(e) => {
                log::warn!("auto update: download {} failed: {e}", update.version);
                return;
            }
        };
        // The user may have disabled automatic updates during the download.
        let latest = crate::settings::load(app);
        if !latest.update_silent.unwrap_or(false) || !latest.update_checks_enabled.unwrap_or(true) {
            return;
        }
        match write_pending(app, &update, &bytes) {
            Ok(()) => {
                log::info!("auto update: staged {}", update.version);
                let _ = app.emit("update-staged", update.version);
            }
            Err(e) => log::error!("auto update: cannot stage {}: {e}", update.version),
        }
    } else {
        if last_notified.as_deref() == Some(update.version.as_str()) {
            return;
        }
        *last_notified = Some(update.version.clone());
        log::info!("auto update: found {}", update.version);
        crate::tray::show_studio(app, Some("system".into()));
        let _ = app.emit("check-updates", ());
    }
}

pub fn spawn(app: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(STARTUP_DELAY);
        let mut last_notified = None;
        loop {
            run_check(&app, &mut last_notified);
            std::thread::sleep(CHECK_INTERVAL);
        }
    });
}

pub fn check_now(app: AppHandle) {
    let now = now_ms();
    let last = LAST_CHECK_MS.load(Ordering::Relaxed);
    if now.saturating_sub(last) < UI_CHECK_THROTTLE_MS {
        return;
    }
    if LAST_CHECK_MS
        .compare_exchange(last, now, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    std::thread::spawn(move || {
        let mut last_notified = None;
        run_check(&app, &mut last_notified);
    });
}

#[tauri::command]
pub fn get_pending_update(app: AppHandle) -> Option<String> {
    if !crate::settings::load(&app).update_silent.unwrap_or(false) {
        return None;
    }
    pending_version(&app)
}

#[tauri::command]
pub fn get_available_update(app: AppHandle) -> Option<String> {
    available_version(&app)
}

#[tauri::command]
pub async fn install_available_update(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || install_now(&app))
        .await
        .map_err(|e| e.to_string())?
}

/// Refresh availability when the user opens the Overview or the tray. The
/// three-hour loop stays responsible for unattended background checks; this
/// makes a new release visible as soon as the user looks at the app.
#[tauri::command]
pub fn check_updates_now(app: AppHandle) {
    check_now(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_metadata_roundtrips() {
        let meta = PendingUpdate {
            version: "1.2.3".into(),
            raw_json: serde_json::json!({ "version": "1.2.3" }),
            downloaded_at: 42,
        };
        let raw = serde_json::to_string(&meta).expect("serialize");
        let restored: PendingUpdate = serde_json::from_str(&raw).expect("deserialize");
        assert_eq!(restored.version, "1.2.3");
        assert_eq!(restored.raw_json["version"], "1.2.3");
        assert_eq!(restored.downloaded_at, 42);
    }
}
