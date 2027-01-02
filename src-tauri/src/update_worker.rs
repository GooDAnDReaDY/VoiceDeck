//! Background update checks and staged installs.
//!
//! Update safety (#575):
//! - Manifests and packages are verified by `tauri-plugin-updater` with the
//!   pinned minisign Ed25519 public key (`requireSignedVersion: true`), and
//!   VoiceDeck verifies downloaded bytes again before handing them to an
//!   installer. Empty or invalid packages are rejected before any shutdown or
//!   install work.
//! - VoiceDeck does not extract update archives itself: Windows uses the
//!   quiet NSIS installer (which waits for the running app to exit before
//!   replacing files), Linux uses the Tauri updater package and macOS verifies
//!   the DMG SHA-256 from the release `SHA256SUMS` before opening it. Archive
//!   path traversal/size checks, file replacement and rollback on installer
//!   failure are therefore delegated to the platform plugin/installer, not to
//!   a custom ZIP/replace helper; VoiceDeck only rejects empty packages and
//!   re-checks the Ed25519 signature.
//! - Installs/restarts are postponed while dictation, recognition, streaming
//!   or the live editor is active; an install error returns to the caller and
//!   leaves the current version running.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
#[cfg(target_os = "macos")]
use std::io::Read;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::{Action, ActionPerformed, ActionType, NotificationExt};
use tauri_plugin_updater::UpdaterExt;
#[cfg(target_os = "macos")]
use ureq::ResponseExt;

const CHECK_INTERVAL: Duration = Duration::from_secs(3 * 60 * 60);
const STARTUP_DELAY: Duration = Duration::from_secs(10);
/// Opening the UI or the tray may ask for a check; keep it to one request a
/// minute so panel switches cannot hammer the update channel.
const UI_CHECK_THROTTLE_MS: u64 = 60_000;

static CHECKING: AtomicBool = AtomicBool::new(false);
static AVAILABLE: Mutex<Option<String>> = Mutex::new(None);
static LAST_CHECK_MS: AtomicU64 = AtomicU64::new(0);
/// Serializes staging a downloaded package and publishing check results with
/// an update-channel switch (#493): the final channel check, write/emit and
/// channel cleanup happen under this lock.
static STAGING_LOCK: Mutex<()> = Mutex::new(());
/// Bumped on every channel change/cleanup. A check result captured under an
/// older generation must not publish availability or a staged package.
static CHANNEL_GENERATION: AtomicU64 = AtomicU64::new(0);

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
    /// Update channel of the check that downloaded this package (#493).
    /// Missing in metadata from older builds and treated as a mismatch.
    #[serde(default)]
    channel: Option<String>,
}

fn channel_from_value(raw: Option<&str>) -> &'static str {
    match raw {
        Some("beta") => "beta",
        _ => "stable",
    }
}

fn channel_matches(meta: &PendingUpdate, current: &str) -> bool {
    meta.channel.as_deref() == Some(current)
}

fn channel_generation() -> u64 {
    CHANNEL_GENERATION.load(Ordering::SeqCst)
}

/// A check result is publishable only when both the configured channel and
/// the channel generation are unchanged since the check started.
fn check_result_current_with(
    current: &crate::settings::Settings,
    checked_channel: &str,
    generation: u64,
) -> bool {
    channel_generation() == generation
        && channel_from_value(current.update_channel.as_deref()) == checked_channel
}

fn check_result_current(app: &AppHandle, checked_channel: &str, generation: u64) -> bool {
    crate::settings::with_current(app, |current| {
        check_result_current_with(current, checked_channel, generation)
    })
    .unwrap_or(false)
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

/// GitHub Releases is the source of truth and is tried first: the updater
/// plugin stops at the first valid manifest, so a stale mirror must never
/// suppress a newer GitHub release. The project domain remains a mirror and
/// fallback for GitHub outages.
const STABLE_SITE: &str = "https://voicedeck.dev/updates/latest.json";
const BETA_SITE: &str = "https://voicedeck.dev/updates/beta.json";
const STABLE_GITHUB: &str =
    "https://github.com/GooDAnDReaDY/VoiceDeck/releases/latest/download/latest.json";
const BETA_GITHUB: &str =
    "https://github.com/GooDAnDReaDY/VoiceDeck/releases/download/beta/beta.json";
const RELEASES_API: &str =
    "https://api.github.com/repos/GooDAnDReaDY/VoiceDeck/releases?per_page=30";

fn channel(app: &AppHandle) -> String {
    channel_from_value(crate::settings::load(app).update_channel.as_deref()).to_string()
}

/// Manifest endpoints in the order they are tried: GitHub Releases first,
/// the project domain as the fallback. The updater plugin walks the list.
fn endpoints_for(channel: &str) -> Vec<&'static str> {
    if channel == "beta" {
        vec![BETA_GITHUB, BETA_SITE]
    } else {
        vec![STABLE_GITHUB, STABLE_SITE]
    }
}

/// Decide whether the updater client may fetch the first URL or follow a
/// redirect hop (#694). The plugin has its own HTTP client, so the egress
/// policy is enforced on every request it starts.
fn update_redirect_allowed(previous: &[String], next: &str) -> Result<(), String> {
    if previous.len() >= 5 {
        return Err("too many redirects".into());
    }
    match previous.last() {
        Some(from) => crate::egress::check_redirect(from, next, crate::egress::Mode::Update),
        None => crate::egress::check_endpoint(next, crate::egress::Mode::Update),
    }
}

fn update_redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        let previous: Vec<String> = attempt
            .previous()
            .iter()
            .map(|url| url.as_str().to_string())
            .collect();
        match update_redirect_allowed(&previous, attempt.url().as_str()) {
            Ok(()) => attempt.follow(),
            Err(reason) => {
                log::warn!(
                    "update: blocked request to {} ({reason})",
                    attempt.url().as_str()
                );
                attempt.error("update request rejected by the egress policy")
            }
        }
    })
}

/// The manifest names the package URL; it must pass the update policy before
/// the plugin downloads anything from it (#694).
fn check_update_download_url(url: &tauri::Url) -> Result<(), String> {
    crate::egress::check_endpoint(url.as_str(), crate::egress::Mode::Update)
}

fn build_updater(
    app: &AppHandle,
    endpoints: &[&str],
) -> Result<tauri_plugin_updater::Updater, String> {
    let urls = endpoints
        .iter()
        .map(|endpoint| {
            crate::egress::check_endpoint(endpoint, crate::egress::Mode::Update)?;
            tauri::Url::parse(endpoint).map_err(|e| format!("update endpoint {endpoint}: {e}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    app.updater_builder()
        .endpoints(urls)
        .map_err(|e| e.to_string())?
        .configure_client(|client| client.redirect(update_redirect_policy()))
        .build()
        .map_err(|e| e.to_string())
}

fn check_on(
    app: &AppHandle,
    endpoints: &[&str],
) -> Result<Option<tauri_plugin_updater::Update>, String> {
    let updater = build_updater(app, endpoints)?;
    tauri::async_runtime::block_on(updater.check()).map_err(|e| e.to_string())
}

/// Stable follows full releases; beta tries the rolling beta manifest first
/// and falls back to stable when the beta build is not newer.
fn check_any_for(
    app: &AppHandle,
    selected_channel: &str,
) -> Result<Option<tauri_plugin_updater::Update>, String> {
    if selected_channel == "beta" {
        match check_on(app, &endpoints_for("beta")) {
            Ok(Some(update)) => return Ok(Some(update)),
            Ok(None) => {}
            // A missing or unreachable beta manifest must not leave beta
            // users without update checks at all.
            Err(e) => log::warn!("beta update check failed ({e}); falling back to stable"),
        }
    }
    check_on(app, &endpoints_for("stable"))
}

/// Staged rollout: the manifest may carry `"rollout": N` (0..=100). Each
/// install gets a stable bucket, so a partial rollout reaches a consistent
/// share of users instead of the first N downloaders.
fn rollout_allows(rollout: Option<u64>, seed: &str) -> bool {
    match rollout {
        None => true,
        Some(percent) if percent >= 100 => true,
        Some(0) => false,
        Some(percent) => bucket(seed) < percent,
    }
}

fn bucket(seed: &str) -> u64 {
    // FNV-1a: stable across platforms and releases.
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in seed.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash % 100
}

fn rollout_of(update: &tauri_plugin_updater::Update) -> Option<u64> {
    update.raw_json.get("rollout").and_then(|v| v.as_u64())
}

/// The rollout bucket seed is a random per-install id, stored locally and
/// never synced or exported.
fn install_seed(app: &AppHandle) -> String {
    if let Some(id) = crate::settings::load(app).install_id {
        if !id.is_empty() {
            return id;
        }
    }
    let bytes: [u8; 16] = rand::random();
    let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    if let Err(e) = crate::settings::update(app, |s| s.install_id = Some(id.clone())) {
        log::warn!("update: install id was not saved: {e}");
    }
    id
}

#[derive(Serialize, Clone)]
pub struct UpdateRelease {
    pub tag: String,
    pub name: String,
    pub published_at: String,
    pub prerelease: bool,
}

/// Release tags reach a URL path, so only strict vX.Y.Z[-pre] tags pass.
fn valid_release_tag(tag: &str) -> bool {
    let Some(rest) = tag.strip_prefix('v') else {
        return false;
    };
    let (core, pre) = match rest.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (rest, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() != 3
        || !parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    {
        return false;
    }
    match pre {
        None => true,
        Some(pre) => {
            !pre.is_empty()
                && pre
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        }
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
    let current = channel(app);
    read_meta(app)
        .filter(|meta| channel_matches(meta, &current))
        .map(|meta| meta.version)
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

/// Whether the desktop toast is needed to announce a staged update: when the
/// Studio window is visible and focused the in-app notice is already on
/// screen; while VoiceDeck lives in the tray only the OS toast pops up.
fn desktop_toast_needed(studio_visible: bool, studio_focused: bool) -> bool {
    !(studio_visible && studio_focused)
}

/// Action ids and action types of the update toasts. A notification shows
/// every button of the action type it names, so the "available" and "ready"
/// toasts carry separate types with one button each.
const ACTION_INSTALL: &str = "update.install";
const ACTION_RESTART: &str = "update.restart";
const ACTION_TYPE_AVAILABLE: &str = "update.available";
const ACTION_TYPE_READY: &str = "update.ready";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UpdateIntent {
    /// Download and install now (available) or restart into the staged
    /// package (ready).
    Install,
    /// Click on the toast body: show Studio on the About tab.
    OpenStudio,
}

fn update_intent(action_id: &str) -> Option<UpdateIntent> {
    match action_id {
        ACTION_INSTALL | ACTION_RESTART => Some(UpdateIntent::Install),
        "tap" => Some(UpdateIntent::OpenStudio),
        _ => None,
    }
}

/// Registers the update toast buttons and the handler for clicks on them.
/// Called once from setup: the plugin only shows actions when a handler is
/// listening for them.
pub fn register_notifications(app: &AppHandle) {
    let notification = app.notification();
    let install = Action::builder(
        ACTION_INSTALL,
        crate::overlay::localized_message(app, "Скачать и установить", "Download and install"),
    )
    .build();
    let restart = Action::builder(
        ACTION_RESTART,
        crate::overlay::localized_message(app, "Обновить сейчас", "Update now"),
    )
    .build();
    let types = vec![
        ActionType::builder(ACTION_TYPE_AVAILABLE)
            .actions(vec![install])
            .build(),
        ActionType::builder(ACTION_TYPE_READY)
            .actions(vec![restart])
            .build(),
    ];
    if let Err(e) = notification.register_action_types(types) {
        log::warn!("update notifications: cannot register actions: {e}");
    }
    let handle = app.clone();
    if let Err(e) = notification.on_action(move |performed: &ActionPerformed| {
        handle_update_action(&handle, performed.action_id());
    }) {
        log::warn!("update notifications: cannot listen for actions: {e}");
    }
}

fn handle_update_action(app: &AppHandle, action_id: &str) {
    match update_intent(action_id) {
        Some(UpdateIntent::Install) => {
            log::info!("update notification: action {action_id}: downloading/installing");
            let handle = app.clone();
            std::thread::spawn(move || {
                if let Err(e) = install_now(&handle) {
                    log::warn!("update notification: install failed: {e}");
                    let message = crate::overlay::localized_message(
                        &handle,
                        &format!("Не удалось обновить: {e}"),
                        &format!("Update failed: {e}"),
                    );
                    show_update_toast(&handle, &message, None);
                }
            });
        }
        Some(UpdateIntent::OpenStudio) => {
            crate::tray::show_studio(app, Some("system".into()));
        }
        None => {}
    }
}

/// Shows an update toast. `action_type` is `None` for a plain toast without
/// buttons (the error report).
fn show_update_toast(app: &AppHandle, body: &str, action_type: Option<&str>) {
    let mut builder = app.notification().builder().title("VoiceDeck").body(body);
    if let Some(action_type) = action_type {
        builder = builder.action_type_id(action_type);
    }
    if let Err(e) = builder.show() {
        log::warn!("update notification: toast failed: {e}");
    }
}

/// Announces a downloaded update that will be installed at the next launch:
/// an in-app notice (bottom-right stack, stays until dismissed or the staged
/// package is cleared) and, when Studio is not in front, a desktop toast so
/// the popup is seen while VoiceDeck sits in the tray.
fn notify_update_ready(app: &AppHandle, version: &str) {
    let message = crate::overlay::localized_message(
        app,
        &format!("VoiceDeck {version} скачана — установится при следующем запуске"),
        &format!("VoiceDeck {version} was downloaded — it will be installed at the next launch"),
    );
    // One staged-update notice at a time: a newer staged version replaces
    // the previous one instead of stacking.
    crate::notices::dismiss_code(app, "update.ready");
    crate::notices::publish(
        app,
        "update.ready",
        "info",
        &message,
        serde_json::json!({ "version": version, "action": "restart_update" }),
        0,
    );
    let studio = app.get_webview_window("studio");
    let visible = studio
        .as_ref()
        .is_some_and(|window| window.is_visible().unwrap_or(false));
    let focused = studio
        .as_ref()
        .is_some_and(|window| window.is_focused().unwrap_or(false));
    if desktop_toast_needed(visible, focused) {
        let toast = crate::overlay::localized_message(
            app,
            &format!("Обновление {version} скачано — обновитесь"),
            &format!("Update {version} was downloaded — update now"),
        );
        show_update_toast(app, &toast, Some(ACTION_TYPE_READY));
    }
}

fn clear_available(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    if let Ok(mut slot) = MACOS_DMG.lock() {
        *slot = None;
    }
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
    // The staged-update notice describes a package that no longer exists.
    crate::notices::dismiss_code(app, "update.ready");
    clear_available(app);
}

fn write_pending(
    app: &AppHandle,
    update: &tauri_plugin_updater::Update,
    bytes: &[u8],
    checked_channel: &str,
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
        channel: Some(checked_channel.to_string()),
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

/// Reject an empty package or a package whose Ed25519 signature did not
/// verify before the app shuts down or hands bytes to the installer (#575).
fn validate_update_package(bytes: &[u8], signature_ok: bool) -> Result<(), String> {
    if bytes.is_empty() {
        return Err("update package is empty".into());
    }
    if !signature_ok {
        return Err("update signature verification failed".into());
    }
    Ok(())
}

/// Installs verified package bytes only while the selected channel and its
/// generation still match the check that produced them. Holding the settings
/// lock across the install call linearizes the final check with channel
/// writes, so a switch either lands before the check (and aborts) or waits
/// until the installer has started (#493).
fn install_verified_bytes(
    app: &AppHandle,
    update: &tauri_plugin_updater::Update,
    bytes: &[u8],
    checked_channel: &str,
    checked_generation: u64,
) -> Result<(), String> {
    let signature_ok = update.verify(bytes).is_ok();
    validate_update_package(bytes, signature_ok)?;
    let Ok(_guard) = STAGING_LOCK.lock() else {
        return Err("updater state is locked; try again".into());
    };
    crate::settings::with_current(app, |current| {
        if !check_result_current_with(current, checked_channel, checked_generation) {
            log::info!(
                "update install: channel changed while preparing {}; discarding",
                update.version
            );
            return Err("update channel changed; try again".into());
        }
        log::info!("update install: installing {}", update.version);
        update.install(bytes).map_err(|e| format!("install: {e}"))
    })?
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
    let checked_channel = channel(app);
    let checked_generation = channel_generation();
    if !channel_matches(&meta, &checked_channel) {
        log::info!(
            "auto update: discarding staged {} from channel {:?} (current {checked_channel})",
            meta.version,
            meta.channel
        );
        let _ = std::fs::remove_file(&meta_path);
        let _ = std::fs::remove_file(&pkg_path);
        let _ = app.emit("update-staged-cleared", ());
        return Ok(false);
    }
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
    if update.version != meta.version
        || validate_update_package(&bytes, update.verify(&bytes).is_ok()).is_err()
    {
        let _ = std::fs::remove_file(&meta_path);
        let _ = std::fs::remove_file(&pkg_path);
        return Ok(false);
    }
    // Dictation or the update channel may have changed while the staged
    // package was being read or while a manual download was running; keep the
    // cached package and ask the user to retry instead of stopping workers.
    ensure_not_dictating(crate::hotkey_manager::dictation_busy(app))?;
    if !check_result_current(app, &checked_channel, checked_generation) {
        return Err("update channel changed; try again".into());
    }

    // Windows exits inside install(); remove the cache first so a relaunch
    // cannot install the same package again.
    let _ = std::fs::remove_file(&meta_path);
    let _ = std::fs::remove_file(&pkg_path);
    log::info!("auto update: preparing staged {}", update.version);
    // Windows exits the process inside install(); stop llama-server/MT
    // workers and restore audio state first so nothing is orphaned.
    crate::shutdown_cleanup(app);
    install_verified_bytes(app, &update, &bytes, &checked_channel, checked_generation)?;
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
    if crate::hotkey_manager::dictation_busy(app) {
        log::info!("auto update: dictation is active; postponing staged install");
        return;
    }
    if let Err(e) = install_staged(app) {
        log::error!("auto update: staged install failed: {e}");
    }
}

/// Installing/restarting while a dictation is recording or recognizing would
/// cut off the user's audio, cleanup or transcript. The UI can retry once the
/// session is finished (#575).
fn ensure_not_dictating(capture_active: bool) -> Result<(), String> {
    if capture_active {
        Err("dictation is in progress; finish it before installing the update".into())
    } else {
        Ok(())
    }
}

/// Parse the pinned updater minisign public key out of tauri.conf.json
/// (#692). The config stores it base64-encoded; the decoded text is the two
/// line minisign public key file (comment + key).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn updater_minisign_pubkey_text(config_json: &str) -> Result<String, String> {
    let config: serde_json::Value =
        serde_json::from_str(config_json).map_err(|e| format!("tauri.conf.json: {e}"))?;
    let encoded = config
        .pointer("/plugins/updater/pubkey")
        .and_then(|value| value.as_str())
        .ok_or_else(|| "tauri.conf.json has no updater pubkey".to_string())?;
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .map_err(|e| format!("updater pubkey: {e}"))?;
    String::from_utf8(decoded).map_err(|e| format!("updater pubkey: {e}"))
}

/// Decode a Tauri `.sig` asset (base64 of the four minisign lines) and the
/// pinned key into a verifier pair (#692).
fn decode_update_signature(
    signature_base64: &str,
    pubkey_text: &str,
) -> Result<(minisign_verify::PublicKey, minisign_verify::Signature), String> {
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(signature_base64.trim().as_bytes())
        .map_err(|e| format!("update signature: {e}"))?;
    let text = String::from_utf8(decoded).map_err(|e| format!("update signature: {e}"))?;
    let signature = minisign_verify::Signature::decode(&text)
        .map_err(|e| format!("update signature: {e:?}"))?;
    let key = minisign_verify::PublicKey::decode(pubkey_text)
        .map_err(|e| format!("update public key: {e:?}"))?;
    Ok((key, signature))
}

/// Verify a downloaded package in memory against the updater minisign key
/// (#692). The file-streaming variant below avoids holding a large DMG.
#[cfg_attr(not(test), allow(dead_code))]
fn verify_update_signature_bytes(
    bytes: &[u8],
    signature_base64: &str,
    pubkey_text: &str,
) -> Result<(), String> {
    let (key, signature) = decode_update_signature(signature_base64, pubkey_text)?;
    key.verify(bytes, &signature, true)
        .map_err(|e| format!("update signature: {e:?}"))
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn verify_update_signature_file(
    path: &std::path::Path,
    signature_base64: &str,
    pubkey_text: &str,
) -> Result<(), String> {
    let (key, signature) = decode_update_signature(signature_base64, pubkey_text)?;
    let mut verifier = key
        .verify_stream(&signature)
        .map_err(|e| format!("update signature: {e:?}"))?;
    let mut file =
        std::fs::File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = std::io::Read::read(&mut file, &mut buffer)
            .map_err(|e| format!("read {}: {e}", path.display()))?;
        if read == 0 {
            break;
        }
        verifier.update(&buffer[..read]);
    }
    verifier
        .finalize()
        .map_err(|e| format!("update signature: {e:?}"))
}

fn install_remote_now(app: &AppHandle) -> Result<(), String> {
    let checked_channel = channel(app);
    let checked_generation = channel_generation();
    let checked = check_any_for(app, &checked_channel);
    let update = {
        let Ok(_guard) = STAGING_LOCK.lock() else {
            return Err("updater state is locked; try again".into());
        };
        if !check_result_current(app, &checked_channel, checked_generation) {
            return Err("update channel changed; try again".into());
        }
        match checked {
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
        }
    };
    check_update_download_url(&update.download_url)?;
    log::info!("update install: downloading {}", update.version);
    let bytes = tauri::async_runtime::block_on(
        update.download(|_chunk: usize, _total: Option<u64>| {}, || {}),
    )
    .map_err(|e| format!("download: {e}"))?;
    // Validate before stopping workers: a corrupt or unsigned download must
    // leave the running app fully usable (#575).
    validate_update_package(&bytes, update.verify(&bytes).is_ok())?;
    // The download can take minutes; re-check dictation and the channel
    // immediately before the destructive shutdown so a session started or a
    // channel switch meanwhile does not lose work.
    ensure_not_dictating(crate::hotkey_manager::dictation_busy(app))?;
    if !check_result_current(app, &checked_channel, checked_generation) {
        return Err("update channel changed; try again".into());
    }
    // Windows exits inside the install step; clean up children and audio state
    // before that can terminate the process.
    crate::shutdown_cleanup(app);
    // A manual install without a staged package must re-check the channel
    // after the download, before handing bytes to the installer (#493).
    install_verified_bytes(app, &update, &bytes, &checked_channel, checked_generation)?;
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
    ensure_not_dictating(crate::hotkey_manager::dictation_busy(app))?;
    #[cfg(target_os = "macos")]
    {
        install_macos_dmg(app)
    }
    #[cfg(not(target_os = "macos"))]
    {
        if install_staged(app)? {
            return Ok(());
        }
        install_remote_now(app)
    }
}

#[cfg(target_os = "macos")]
#[derive(Clone)]
struct MacUpdate {
    version: String,
    tag: String,
    url: String,
    filename: String,
    /// URL of the `<dmg>.sig` minisign signature asset (#692).
    sig_url: Option<String>,
}

/// Find the download URL of the `<name>.sig` sibling asset in a release's
/// asset array (#692).
#[cfg(target_os = "macos")]
fn macos_sig_asset_url(assets: &[serde_json::Value], filename: &str) -> Option<String> {
    let sig_name = format!("{filename}.sig");
    assets.iter().find_map(|asset| {
        if asset["name"].as_str() != Some(sig_name.as_str()) {
            return None;
        }
        asset["browser_download_url"].as_str().map(str::to_string)
    })
}

/// Download a small text asset (the `.sig` file) from an HTTPS URL (#692).
#[cfg(target_os = "macos")]
fn macos_download_small_text(url: &str, what: &str) -> Result<String, String> {
    if !url.starts_with("https://") {
        return Err(format!("{what}: URL is not HTTPS"));
    }
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .https_only(true)
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_per_read(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            .build(),
    );
    let response = agent
        .get(url)
        .header("User-Agent", "VoiceDeck")
        .call()
        .map_err(|e| format!("{what}: {e}"))?;
    if response.status().as_u16() != 200 {
        return Err(format!("{what}: HTTP {}", response.status().as_u16()));
    }
    if !response.get_uri().to_string().starts_with("https://") {
        return Err(format!("{what}: non-HTTPS redirect"));
    }
    let mut body = String::new();
    response
        .into_body()
        .into_reader()
        .take(16 * 1024 + 1)
        .read_to_string(&mut body)
        .map_err(|e| format!("{what}: {e}"))?;
    if body.len() > 16 * 1024 {
        return Err(format!("{what} is too large"));
    }
    Ok(body)
}

/// Latest macOS update found in GitHub Releases.
#[cfg(target_os = "macos")]
static MACOS_DMG: Mutex<Option<MacUpdate>> = Mutex::new(None);

#[cfg(target_os = "macos")]
static MACOS_INSTALL_LOCK: Mutex<()> = Mutex::new(());

#[cfg(target_os = "macos")]
const MACOS_DMG_MAX_BYTES: u64 = 300 * 1024 * 1024;

#[cfg(target_os = "macos")]
fn parse_version(value: &str) -> (u64, u64, u64) {
    let mut parts = value.trim().trim_start_matches('v').split('.');
    let mut next = || {
        parts
            .next()
            .and_then(|part| part.split('-').next())
            .and_then(|part| part.parse::<u64>().ok())
            .unwrap_or(0)
    };
    (next(), next(), next())
}

#[cfg(target_os = "macos")]
fn tag_is_prerelease(tag: &str) -> bool {
    tag.trim_start_matches('v').contains('-')
}

/// The macOS build ships ad-hoc signed and without updater artifacts, so the
/// Tauri updater cannot install it. Check GitHub Releases for a newer DMG and
/// let the user download and open the installer.
#[cfg(target_os = "macos")]
fn macos_release_check(allow_prerelease: bool) -> Result<Option<MacUpdate>, String> {
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .https_only(true)
            .timeout_per_call(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .build(),
    );
    let mut response = agent
        .get(RELEASES_API)
        .header("User-Agent", "VoiceDeck")
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("releases: {e}"))?;
    let status = response.status().as_u16();
    let raw = response
        .body_mut()
        .with_config()
        .limit(512 * 1024)
        .read_to_string()
        .map_err(|e| format!("releases: {e}"))?;
    if status != 200 {
        return Err(format!("releases: HTTP {status}"));
    }
    let items: Vec<serde_json::Value> =
        serde_json::from_str(&raw).map_err(|e| format!("releases: {e}"))?;
    let current = parse_version(env!("CARGO_PKG_VERSION"));
    for release in items {
        if release["draft"].as_bool() == Some(true) {
            continue;
        }
        if release["prerelease"].as_bool() == Some(true) && !allow_prerelease {
            continue;
        }
        let Some(tag) = release["tag_name"].as_str() else {
            continue;
        };
        if !valid_release_tag(tag) {
            continue;
        }
        let version = tag.trim_start_matches('v').to_string();
        // A prerelease-suffixed tag must never be offered on the stable
        // channel even if GitHub's prerelease flag was forgotten.
        if tag_is_prerelease(tag) && !allow_prerelease {
            continue;
        }
        if parse_version(&version) <= current {
            continue;
        }
        let Some(assets) = release["assets"].as_array() else {
            continue;
        };
        for asset in assets {
            let Some(name) = asset["name"].as_str() else {
                continue;
            };
            if !name.ends_with("_aarch64.dmg") {
                continue;
            }
            if let Some(url) = asset["browser_download_url"].as_str() {
                return Ok(Some(MacUpdate {
                    version,
                    tag: tag.to_string(),
                    url: url.to_string(),
                    filename: name.to_string(),
                    sig_url: macos_sig_asset_url(assets, name),
                }));
            }
        }
    }
    Ok(None)
}

/// SHA-256 of a named file from the release's SHA256SUMS asset.
#[cfg(target_os = "macos")]
fn macos_expected_sha256(tag: &str, filename: &str) -> Result<String, String> {
    let url =
        format!("https://github.com/GooDAnDReaDY/VoiceDeck/releases/download/{tag}/SHA256SUMS");
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .https_only(true)
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_per_read(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            .build(),
    );
    let response = agent
        .get(&url)
        .header("User-Agent", "VoiceDeck")
        .call()
        .map_err(|e| format!("SHA256SUMS: {e}"))?;
    if response.status().as_u16() != 200 {
        return Err(format!("SHA256SUMS: HTTP {}", response.status().as_u16()));
    }
    if !response.get_uri().to_string().starts_with("https://") {
        return Err("SHA256SUMS: non-HTTPS redirect".into());
    }
    let mut body = String::new();
    response
        .into_body()
        .into_reader()
        .take(64 * 1024 + 1)
        .read_to_string(&mut body)
        .map_err(|e| format!("SHA256SUMS: {e}"))?;
    if body.len() > 64 * 1024 {
        return Err("SHA256SUMS is too large".into());
    }
    for line in body.lines() {
        let mut parts = line.split_whitespace();
        let (Some(sha), Some(name)) = (parts.next(), parts.next()) else {
            continue;
        };
        if name.trim_start_matches('*') == filename && sha.len() == 64 {
            return Ok(sha.to_string());
        }
    }
    Err(format!("SHA256SUMS has no entry for {filename}"))
}

#[cfg(target_os = "macos")]
fn download_and_open_dmg(
    app: &AppHandle,
    filename: &str,
    tag: &str,
    url: &str,
    sig_url: Option<&str>,
) -> Result<(), String> {
    let _install_guard = MACOS_INSTALL_LOCK
        .try_lock()
        .map_err(|_| "an update download is already running".to_string())?;
    // Never start an update while the user is dictating (#692, #693).
    ensure_not_dictating(crate::hotkey_manager::dictation_busy(app))?;
    if !url.starts_with("https://") {
        return Err("update URL is not HTTPS".into());
    }
    let expected_sha = macos_expected_sha256(tag, filename)?;
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("app data dir: {e}"))?
        .join("updates");
    std::fs::create_dir_all(&dir).map_err(|e| format!("create updates dir: {e}"))?;
    let path = dir.join(&filename);
    let temp = dir.join(format!(".{filename}.part"));
    let _ = std::fs::remove_file(&temp);
    log::info!("macOS update: downloading {url}");
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .https_only(true)
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_per_read(Some(Duration::from_secs(120)))
            .build(),
    );
    let response = agent
        .get(url)
        .call()
        .map_err(|e| format!("download: {e}"))?;
    if response.status().as_u16() != 200 {
        return Err(format!("download: HTTP {}", response.status().as_u16()));
    }
    if !response.get_uri().to_string().starts_with("https://") {
        return Err("download: non-HTTPS redirect".into());
    }
    let mut reader = response
        .into_body()
        .into_reader()
        .take(MACOS_DMG_MAX_BYTES + 1);
    let mut file =
        std::fs::File::create(&temp).map_err(|e| format!("create {}: {e}", temp.display()))?;
    let copied = std::io::copy(&mut reader, &mut file).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        format!("download: {e}")
    })?;
    if copied > MACOS_DMG_MAX_BYTES {
        drop(file);
        let _ = std::fs::remove_file(&temp);
        return Err("download: DMG exceeds the size limit".into());
    }
    if copied < 1024 * 1024 {
        drop(file);
        let _ = std::fs::remove_file(&temp);
        return Err(format!("download: DMG too small ({copied} bytes)"));
    }
    file.sync_all()
        .map_err(|e| format!("flush {}: {e}", temp.display()))?;
    drop(file);
    let actual_sha =
        crate::hash::sha256_file(&temp).map_err(|e| format!("hash {}: {e}", temp.display()))?;
    if !actual_sha.eq_ignore_ascii_case(&expected_sha) {
        let _ = std::fs::remove_file(&temp);
        return Err("download: DMG failed SHA-256 verification".into());
    }
    // SHA-256 from the release's own checksum asset trusts whoever controls
    // the release page; the pinned minisign signature ties the DMG to the
    // updater key (#692). A missing or invalid signature rejects the update.
    let sig_url = sig_url.ok_or("download: release has no DMG signature (.sig)")?;
    let signature = macos_download_small_text(sig_url, "DMG signature")?;
    let pubkey_text = updater_minisign_pubkey_text(include_str!("../tauri.conf.json"))?;
    if let Err(e) = verify_update_signature_file(&temp, &signature, &pubkey_text) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("download: {e}"));
    }
    if path.exists() {
        std::fs::remove_file(&path).map_err(|e| format!("replace {}: {e}", path.display()))?;
    }
    std::fs::rename(&temp, &path).map_err(|e| format!("activate {}: {e}", path.display()))?;
    log::info!(
        "macOS update: verified {copied} bytes ({actual_sha}) at {}",
        path.display()
    );
    std::process::Command::new(crate::paths::open_handler())
        .arg(&path)
        .spawn()
        .map_err(|e| format!("open DMG: {e}"))?;
    // The installer is mounted; hide the "update available" prompt until the
    // next check after the user installs the new app.
    clear_available(app);
    Ok(())
}

#[cfg(target_os = "macos")]
fn install_macos_dmg(app: &AppHandle) -> Result<(), String> {
    let update = MACOS_DMG
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
        .ok_or_else(|| "no macOS update available".to_string())?;
    download_and_open_dmg(
        app,
        &update.filename,
        &update.tag,
        &update.url,
        update.sig_url.as_deref(),
    )
}

#[cfg(not(target_os = "macos"))]
fn run_check(app: &AppHandle, last_notified: &mut Option<String>) {
    let Some(_guard) = CheckGuard::acquire() else {
        return;
    };
    LAST_CHECK_MS.store(now_ms(), Ordering::Relaxed);
    let settings = crate::settings::load(app);
    if !settings.update_checks_enabled.unwrap_or(true) {
        return;
    }
    let checked_channel = channel(app);
    let checked_generation = channel_generation();
    let update = match check_any_for(app, &checked_channel) {
        Ok(Some(update)) => update,
        Ok(None) => {
            let Ok(_publish_guard) = STAGING_LOCK.lock() else {
                return;
            };
            if !check_result_current(app, &checked_channel, checked_generation) {
                log::info!(
                    "auto update: discarding stale {checked_channel} up-to-date result after channel change"
                );
                return;
            }
            clear_available(app);
            log::debug!("auto update: up to date");
            return;
        }
        Err(e) => {
            if check_result_current(app, &checked_channel, checked_generation) {
                log::warn!("auto update: check failed: {e}");
            } else {
                log::info!(
                    "auto update: discarding stale {checked_channel} check error after channel change"
                );
            }
            return;
        }
    };
    // Publish availability only while holding the channel/staging lock and
    // only when the manifest belongs to the current channel generation
    // (#493 follow-up): a late beta answer must not show an update after a
    // switch to stable.
    let Ok(publish_guard) = STAGING_LOCK.lock() else {
        log::error!("auto update: staging lock poisoned; dropping check result");
        return;
    };
    if !check_result_current(app, &checked_channel, checked_generation) {
        log::info!(
            "auto update: discarding stale {checked_channel} result {} after channel change",
            update.version
        );
        return;
    }
    let current_settings = crate::settings::load(app);
    if !current_settings.update_checks_enabled.unwrap_or(true) {
        return;
    }
    let auto = current_settings.update_silent.unwrap_or(false);
    if !rollout_allows(rollout_of(&update), &install_seed(app)) {
        log::info!(
            "auto update: {} is in a staged rollout not meant for this install",
            update.version
        );
        clear_available(app);
        return;
    }
    set_available(app, &update.version);

    if auto {
        if is_staged(app, &update.version) {
            log::debug!("auto update: {} already staged", update.version);
            return;
        }
        // The package URL comes from the update source: the egress policy
        // decides whether this app may talk to it before a single byte is
        // downloaded (#694).
        if let Err(e) = check_update_download_url(&update.download_url) {
            log::warn!("auto update: {} download URL rejected: {e}", update.version);
            return;
        }
        // Release the publish lock before the long download so a channel
        // switch can still happen and cancel staging.
        drop(publish_guard);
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
        // The user may have disabled automatic updates or switched the
        // channel during the download. The lock also closes the race between
        // the final channel check and writing/announcing the staged package.
        let Ok(_staging_guard) = STAGING_LOCK.lock() else {
            log::error!(
                "auto update: staging lock poisoned; not staging {}",
                update.version
            );
            return;
        };
        let latest = crate::settings::load(app);
        if !latest.update_silent.unwrap_or(false) || !latest.update_checks_enabled.unwrap_or(true) {
            return;
        }
        if !check_result_current(app, &checked_channel, checked_generation) {
            let current_channel = channel_from_value(latest.update_channel.as_deref());
            log::info!(
                "auto update: channel changed during download ({checked_channel} -> {current_channel}); discarding {}",
                update.version
            );
            return;
        }
        match write_pending(app, &update, &bytes, &checked_channel) {
            Ok(()) => {
                // Re-check after the write: if a setting changed while bytes
                // were written, discard the package before announcing it.
                let after = crate::settings::load(app);
                if !check_result_current(app, &checked_channel, checked_generation)
                    || !after.update_silent.unwrap_or(false)
                    || !after.update_checks_enabled.unwrap_or(true)
                {
                    log::info!(
                        "auto update: channel or auto-update setting changed while staging {}; discarding",
                        update.version
                    );
                    clear_pending(app);
                    return;
                }
                log::info!("auto update: staged {}", update.version);
                let _ = app.emit("update-staged", update.version.clone());
                notify_update_ready(app, &update.version);
                let final_settings = crate::settings::load(app);
                if !check_result_current(app, &checked_channel, checked_generation)
                    || !final_settings.update_silent.unwrap_or(false)
                    || !final_settings.update_checks_enabled.unwrap_or(true)
                {
                    log::info!(
                        "auto update: setting changed while announcing {}; discarding",
                        update.version
                    );
                    clear_pending(app);
                }
            }
            Err(e) => log::error!("auto update: cannot stage {}: {e}", update.version),
        }
    } else {
        if last_notified.as_deref() == Some(update.version.as_str()) {
            return;
        }
        *last_notified = Some(update.version.clone());
        log::info!("auto update: found {}", update.version);
        let body = crate::overlay::localized_message(
            app,
            &format!(
                "Вышло обновление VoiceDeck {}. Скачайте и установите.",
                update.version
            ),
            &format!(
                "VoiceDeck {} is available. Download and install it.",
                update.version
            ),
        );
        show_update_toast(app, &body, Some(ACTION_TYPE_AVAILABLE));
        crate::tray::show_studio(app, Some("system".into()));
        let _ = app.emit("check-updates", ());
    }
}

#[cfg(target_os = "macos")]
fn run_check(app: &AppHandle, last_notified: &mut Option<String>) {
    let Some(_guard) = CheckGuard::acquire() else {
        return;
    };
    LAST_CHECK_MS.store(now_ms(), Ordering::Relaxed);
    let settings = crate::settings::load(app);
    if !settings.update_checks_enabled.unwrap_or(true) {
        return;
    }
    let checked_channel = channel(app);
    let checked_generation = channel_generation();
    let result = macos_release_check(checked_channel == "beta");
    let Ok(_publish_guard) = STAGING_LOCK.lock() else {
        return;
    };
    if !check_result_current(app, &checked_channel, checked_generation) {
        log::info!("auto update: discarding stale macOS result after channel change");
        return;
    }
    match result {
        Ok(Some(update)) => {
            let version = update.version.clone();
            if let Ok(mut slot) = MACOS_DMG.lock() {
                *slot = Some(update);
            }
            set_available(app, &version);
            if last_notified.as_deref() != Some(version.as_str()) {
                *last_notified = Some(version.clone());
                log::info!("auto update: found {version}");
                let body = crate::overlay::localized_message(
                    app,
                    &format!("Вышло обновление VoiceDeck {version}. Скачайте и установите."),
                    &format!("VoiceDeck {version} is available. Download and install it."),
                );
                show_update_toast(app, &body, Some(ACTION_TYPE_AVAILABLE));
                crate::tray::show_studio(app, Some("system".into()));
                let _ = app.emit("check-updates", ());
            }
        }
        Ok(None) => clear_available(app),
        Err(e) => log::warn!("auto update: macOS check failed: {e}"),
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

#[cfg(not(target_os = "macos"))]
fn manual_check(app: &AppHandle) -> Result<Option<String>, String> {
    // Wait briefly if the periodic check is already running, then reuse its
    // result instead of starting a second network request.
    let mut guard = None;
    for _ in 0..20 {
        if let Some(acquired) = CheckGuard::acquire() {
            guard = Some(acquired);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let Some(_guard) = guard else {
        return Ok(available_version(app));
    };
    LAST_CHECK_MS.store(now_ms(), Ordering::Relaxed);
    let checked_channel = channel(app);
    let checked_generation = channel_generation();
    let checked = check_any_for(app, &checked_channel);
    let Ok(_publish_guard) = STAGING_LOCK.lock() else {
        return Ok(None);
    };
    if !check_result_current(app, &checked_channel, checked_generation) {
        log::info!("manual check: discarding stale {checked_channel} result after channel change");
        return Ok(None);
    }
    let Some(update) = checked? else {
        clear_available(app);
        return Ok(None);
    };
    if !rollout_allows(rollout_of(&update), &install_seed(app)) {
        clear_available(app);
        return Ok(None);
    }
    set_available(app, &update.version);
    Ok(Some(update.version))
}

#[cfg(target_os = "macos")]
fn manual_check(app: &AppHandle) -> Result<Option<String>, String> {
    let mut guard = None;
    for _ in 0..20 {
        if let Some(acquired) = CheckGuard::acquire() {
            guard = Some(acquired);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let Some(_guard) = guard else {
        return Ok(available_version(app));
    };
    LAST_CHECK_MS.store(now_ms(), Ordering::Relaxed);
    let checked_channel = channel(app);
    let checked_generation = channel_generation();
    let checked = macos_release_check(checked_channel == "beta");
    let Ok(_publish_guard) = STAGING_LOCK.lock() else {
        return Ok(None);
    };
    if !check_result_current(app, &checked_channel, checked_generation) {
        log::info!("manual check: discarding stale macOS result after channel change");
        return Ok(None);
    }
    match checked? {
        Some(update) => {
            let version = update.version.clone();
            if let Ok(mut slot) = MACOS_DMG.lock() {
                *slot = Some(update);
            }
            set_available(app, &version);
            Ok(Some(version))
        }
        None => {
            clear_available(app);
            Ok(None)
        }
    }
}

/// Resolve the DMG asset of a specific release tag for the About-window
/// version list. macOS releases have no Tauri `latest.json` updater manifest,
/// so the generic rollback path cannot be used here.
#[cfg(target_os = "macos")]
fn macos_release_by_tag(tag: &str) -> Result<Option<MacUpdate>, String> {
    let url = format!("https://api.github.com/repos/GooDAnDReaDY/VoiceDeck/releases/tags/{tag}");
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .https_only(true)
            .timeout_per_call(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .build(),
    );
    let mut response = agent
        .get(&url)
        .header("User-Agent", "VoiceDeck")
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("release {tag}: {e}"))?;
    let status = response.status().as_u16();
    let raw = response
        .body_mut()
        .with_config()
        .limit(512 * 1024)
        .read_to_string()
        .map_err(|e| format!("release {tag}: {e}"))?;
    if status == 404 {
        return Ok(None);
    }
    if status != 200 {
        return Err(format!("release {tag}: HTTP {status}"));
    }
    let release: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("release {tag}: {e}"))?;
    let Some(assets) = release["assets"].as_array() else {
        return Ok(None);
    };
    for asset in assets {
        let Some(name) = asset["name"].as_str() else {
            continue;
        };
        if !name.ends_with("_aarch64.dmg") {
            continue;
        }
        if let Some(dmg_url) = asset["browser_download_url"].as_str() {
            return Ok(Some(MacUpdate {
                version: tag.trim_start_matches('v').to_string(),
                tag: tag.to_string(),
                url: dmg_url.to_string(),
                filename: name.to_string(),
                sig_url: macos_sig_asset_url(assets, name),
            }));
        }
    }
    Ok(None)
}

/// Refresh availability when the user opens the Overview or the tray. The
/// three-hour loop stays responsible for unattended background checks; this
/// makes a new release visible as soon as the user looks at the app.
#[tauri::command]
pub async fn check_updates_now(app: AppHandle, force: bool) -> Result<Option<String>, String> {
    if force {
        tauri::async_runtime::spawn_blocking(move || manual_check(&app))
            .await
            .map_err(|e| e.to_string())?
    } else {
        let current = available_version(&app);
        check_now(app);
        Ok(current)
    }
}

#[tauri::command]
pub fn get_update_channel(app: AppHandle) -> String {
    channel(&app)
}

/// Clear staged/available updates after a stored channel change (#493).
/// Called by `settings::update` after the settings lock is released.
pub(crate) fn on_channel_changed(app: &AppHandle) {
    // Invalidate every check result captured before this switch even while
    // the lock below is still waiting to run the cleanup.
    CHANNEL_GENERATION.fetch_add(1, Ordering::SeqCst);
    let Ok(_guard) = STAGING_LOCK.lock() else {
        log::error!("auto update: staging lock poisoned; channel cleanup skipped");
        return;
    };
    clear_pending(app);
    clear_available(app);
}

#[tauri::command]
pub fn set_update_channel(
    app: AppHandle,
    window: tauri::Window,
    channel: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let channel = match channel.as_str() {
        "stable" | "beta" => channel,
        _ => return Err("unknown update channel".into()),
    };
    let previous = channel_from_value(crate::settings::load(&app).update_channel.as_deref());
    crate::settings::update(&app, |s| s.update_channel = Some(channel.clone()))?;
    // settings::update already clears pending when the stored value changed;
    // selecting the same channel still drops a stale staged package.
    if previous == channel {
        on_channel_changed(&app);
    }
    // Channel switches must check immediately, even inside the UI throttle.
    LAST_CHECK_MS.store(0, Ordering::Relaxed);
    check_now(app);
    Ok(())
}

#[tauri::command]
pub async fn list_update_releases() -> Result<Vec<UpdateRelease>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let agent = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .https_only(true)
                .timeout_per_call(Some(Duration::from_secs(20)))
                .http_status_as_error(false)
                .build(),
        );
        let mut resp = agent
            .get(RELEASES_API)
            .header("User-Agent", "VoiceDeck")
            .header("Accept", "application/vnd.github+json")
            .call()
            .map_err(|e| format!("releases: {e}"))?;
        let status = resp.status().as_u16();
        let raw = resp
            .body_mut()
            .with_config()
            .limit(512 * 1024)
            .read_to_string()
            .map_err(|e| format!("releases: {e}"))?;
        if status != 200 {
            return Err(format!("releases: HTTP {status}"));
        }
        let items: Vec<serde_json::Value> =
            serde_json::from_str(&raw).map_err(|e| format!("releases: {e}"))?;
        Ok(items
            .into_iter()
            .filter(|r| r["draft"].as_bool() != Some(true))
            .filter_map(|r| {
                let tag = r["tag_name"].as_str()?.to_string();
                if !valid_release_tag(&tag) {
                    return None;
                }
                Some(UpdateRelease {
                    name: r["name"].as_str().unwrap_or(&tag).to_string(),
                    published_at: r["published_at"].as_str().unwrap_or("").to_string(),
                    prerelease: r["prerelease"].as_bool().unwrap_or(false),
                    tag,
                })
            })
            .collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn install_release_version(
    app: AppHandle,
    window: tauri::Window,
    tag: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    if !valid_release_tag(&tag) {
        return Err("invalid release tag".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(target_os = "macos")]
        {
            let update = macos_release_by_tag(&tag)?
                .ok_or_else(|| format!("release {tag} has no macOS DMG"))?;
            log::info!("update rollback: downloading macOS DMG {}", update.version);
            return download_and_open_dmg(
                &app,
                &update.filename,
                &update.tag,
                &update.url,
                update.sig_url.as_deref(),
            );
        }
        #[cfg(not(target_os = "macos"))]
        {
            let endpoint = format!(
                "https://github.com/GooDAnDReaDY/VoiceDeck/releases/download/{tag}/latest.json"
            );
            crate::egress::check_endpoint(&endpoint, crate::egress::Mode::Update)?;
            let url = tauri::Url::parse(&endpoint).map_err(|e| format!("release endpoint: {e}"))?;
            let updater = app
                .updater_builder()
                .endpoints(vec![url])
                .map_err(|e| e.to_string())?
                // A rollback explicitly targets an older, signed release.
                .version_comparator(|_current, _release| true)
                .configure_client(|client| client.redirect(update_redirect_policy()))
                .build()
                .map_err(|e| e.to_string())?;
            let update = tauri::async_runtime::block_on(updater.check())
                .map_err(|e| format!("check: {e}"))?
                .ok_or_else(|| "release has no update manifest".to_string())?;
            check_update_download_url(&update.download_url)?;
            let checked_channel = channel(&app);
            let checked_generation = channel_generation();
            // Download and verify first; only a verified package may stop the
            // cleanup service and the workers (#693). A failed download leaves
            // the running app untouched.
            ensure_not_dictating(crate::hotkey_manager::dictation_busy(&app))?;
            log::info!("update rollback: downloading {}", update.version);
            let bytes = tauri::async_runtime::block_on(
                update.download(|_chunk: usize, _total: Option<u64>| {}, || {}),
            )
            .map_err(|e| format!("download: {e}"))?;
            validate_update_package(&bytes, update.verify(&bytes).is_ok())?;
            // The download can take minutes: re-check dictation and the
            // channel right before the destructive step.
            ensure_not_dictating(crate::hotkey_manager::dictation_busy(&app))?;
            crate::shutdown_cleanup(&app);
            install_verified_bytes(&app, &update, &bytes, &checked_channel, checked_generation)?;
            #[cfg(not(windows))]
            {
                app.restart();
            }
            #[cfg(windows)]
            {
                Ok(())
            }
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_silent_staging_path_vets_the_download_url_first() {
        // #694: the background (silent) download must not fetch a package
        // from a URL the egress policy rejects.
        let src = include_str!("update_worker.rs");
        let start = src.find("fn run_check(").expect("non-macos run_check");
        let body = &src[start..];
        let body = &body[..body.find("\n}\n").expect("end of run_check")];
        let check = body
            .find("check_update_download_url(&update.download_url)")
            .expect("download URL check");
        let download = body.find("update.download(").expect("download");
        assert!(
            check < download,
            "the silent download starts before the URL check"
        );
    }

    #[test]
    fn pending_metadata_roundtrips() {
        let meta = PendingUpdate {
            version: "1.2.3".into(),
            raw_json: serde_json::json!({ "version": "1.2.3" }),
            downloaded_at: 42,
            channel: Some("beta".into()),
        };
        let raw = serde_json::to_string(&meta).expect("serialize");
        let restored: PendingUpdate = serde_json::from_str(&raw).expect("deserialize");
        assert_eq!(restored.version, "1.2.3");
        assert_eq!(restored.raw_json["version"], "1.2.3");
        assert_eq!(restored.downloaded_at, 42);
        assert_eq!(restored.channel.as_deref(), Some("beta"));
    }

    #[test]
    fn update_install_is_postponed_while_dictating() {
        assert!(ensure_not_dictating(false).is_ok());
        assert!(ensure_not_dictating(true).is_err());
    }

    #[test]
    fn update_package_requires_bytes_and_a_valid_signature() {
        assert!(validate_update_package(b"package", true).is_ok());
        assert!(validate_update_package(b"", true).is_err());
        assert!(validate_update_package(b"corrupt", false).is_err());
    }

    #[test]
    fn the_macos_dmg_signature_is_verified_against_the_pinned_key() {
        // #692: a Tauri .sig asset (base64 of the minisign text) verifies the
        // package bytes against the minisign public key text; a modified file
        // is rejected. The catalog's signed bytes and key stand in for a
        // signed DMG so the positive path runs without the signing key.
        let payload: &[u8] = include_bytes!("catalog.json");
        let raw_signature = include_str!("catalog.json.sig");
        let pubkey_text = include_str!("catalog.pub");
        let signature_base64 = base64::engine::general_purpose::STANDARD.encode(raw_signature);
        verify_update_signature_bytes(payload, &signature_base64, &pubkey_text)
            .expect("valid signature must verify");
        let mut tampered = payload.to_vec();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        assert!(verify_update_signature_bytes(&tampered, &signature_base64, &pubkey_text).is_err());
        assert!(verify_update_signature_bytes(payload, "not base64!", &pubkey_text).is_err());
        let path = std::env::temp_dir().join(format!("vd-dmg-sig-{}", std::process::id()));
        std::fs::write(&path, payload).unwrap();
        verify_update_signature_file(&path, &signature_base64, &pubkey_text)
            .expect("streaming verifier must accept the same bytes");
        // #761: the streaming verifier is the one that checks a real DMG, so
        // its negative path is tested too — a changed byte in the first and
        // in the last 64 KiB block must both be refused.
        for index in [0usize, payload.len() - 1, 70 * 1024] {
            let mut changed = payload.to_vec();
            changed[index] ^= 1;
            std::fs::write(&path, &changed).unwrap();
            assert!(
                verify_update_signature_file(&path, &signature_base64, &pubkey_text).is_err(),
                "changed byte {index} passed the streaming verifier"
            );
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn updater_public_key_comes_from_tauri_conf() {
        let text = super::updater_minisign_pubkey_text(include_str!("../tauri.conf.json"))
            .expect("pubkey");
        assert!(text.contains("untrusted comment: minisign public key"));
        assert_eq!(text.lines().count(), 2);
        assert!(super::updater_minisign_pubkey_text("{}").is_err());
    }

    #[test]
    fn updater_requests_go_through_the_egress_policy() {
        // #694: the manifest, the package URL and every redirect hop are
        // checked before the updater client sends a request.
        assert!(super::update_redirect_allowed(
            &[],
            "https://github.com/GooDAnDReaDY/VoiceDeck/releases/latest/download/latest.json"
        )
        .is_ok());
        assert!(super::update_redirect_allowed(
            &[
                "https://github.com/GooDAnDReaDY/VoiceDeck/releases/download/v1/latest.json"
                    .to_string()
            ],
            "https://objects.githubusercontent.com/asset"
        )
        .is_ok());
        // A redirect to a local service or an unknown host is refused.
        assert!(super::update_redirect_allowed(
            &["https://github.com/x".to_string()],
            "http://127.0.0.1:8080/x"
        )
        .is_err());
        assert!(super::update_redirect_allowed(
            &["https://github.com/x".to_string()],
            "https://evil.example/x"
        )
        .is_err());
        assert!(super::update_redirect_allowed(
            &["https://github.com/x".to_string()],
            "https://[::ffff:127.0.0.1]/x"
        )
        .is_err());
        // Too many hops are refused even when every target is allowlisted.
        let many = vec!["https://github.com/x".to_string(); 5];
        assert!(super::update_redirect_allowed(&many, "https://github.com/x").is_err());
        let url: tauri::Url = "https://evil.example/pkg.exe".parse().unwrap();
        assert!(super::check_update_download_url(&url).is_err());
        let ok: tauri::Url = "https://objects.githubusercontent.com/pkg.exe"
            .parse()
            .unwrap();
        assert!(super::check_update_download_url(&ok).is_ok());
    }

    #[test]
    fn updater_config_requires_signed_versions_without_downgrades() {
        for config in [
            include_str!("../tauri.conf.json"),
            include_str!("../tauri.public.conf.json"),
        ] {
            let config: serde_json::Value = serde_json::from_str(config).expect("valid JSON");
            let updater = config.pointer("/plugins/updater").expect("updater config");
            assert_eq!(
                updater.get("requireSignedVersion"),
                Some(&serde_json::Value::Bool(true))
            );
            assert_eq!(
                updater.get("allowDowngrades"),
                Some(&serde_json::Value::Bool(false))
            );
        }
        let base: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).expect("valid JSON");
        assert!(
            base.pointer("/plugins/updater/pubkey")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|key| !key.is_empty()),
            "base updater public key must be pinned"
        );
    }

    #[test]
    fn staged_package_only_installs_for_its_own_channel() {
        let staged = |channel: Option<&str>| PendingUpdate {
            version: "1.2.3".into(),
            raw_json: serde_json::json!({ "version": "1.2.3" }),
            downloaded_at: 42,
            channel: channel.map(str::to_string),
        };
        let beta = staged(Some("beta"));
        let stable = staged(Some("stable"));
        assert!(channel_matches(&beta, "beta"));
        assert!(channel_matches(&stable, "stable"));
        // Switching during or after a download must not revive the old package.
        assert!(!channel_matches(&beta, "stable"));
        assert!(!channel_matches(&stable, "beta"));
        // Metadata from an older build has no channel and is not trusted.
        assert!(!channel_matches(&staged(None), "stable"));
        assert_eq!(channel_from_value(Some("beta")), "beta");
        assert_eq!(channel_from_value(Some("stable")), "stable");
        assert_eq!(channel_from_value(None), "stable");
    }

    #[test]
    fn rollout_gate_uses_stable_buckets() {
        assert!(rollout_allows(None, "seed"));
        assert!(rollout_allows(Some(100), "seed"));
        assert!(!rollout_allows(Some(0), "seed"));
        assert_eq!(bucket("same"), bucket("same"));
        assert!(bucket("same") < 100);
        assert!(rollout_allows(Some(bucket("same") + 1), "same"));
        assert!(!rollout_allows(Some(bucket("same")), "same"));
    }

    #[test]
    fn release_tags_are_strict() {
        assert!(valid_release_tag("v0.2.4"));
        assert!(valid_release_tag("v0.2.5-beta.1"));
        assert!(!valid_release_tag("0.2.4"));
        assert!(!valid_release_tag("v0.2"));
        assert!(!valid_release_tag("v0.2.4/../evil"));
        assert!(!valid_release_tag("v1.2.3-"));
        assert!(!valid_release_tag("v1.2.3+x"));
    }

    #[test]
    fn channels_pick_their_manifest() {
        let stable = endpoints_for("stable");
        assert_eq!(stable.first().copied(), Some(STABLE_GITHUB));
        assert_eq!(stable.last().copied(), Some(STABLE_SITE));
        let beta = endpoints_for("beta");
        assert_eq!(beta.first().copied(), Some(BETA_GITHUB));
        assert_eq!(beta.last().copied(), Some(BETA_SITE));
    }

    #[test]
    fn update_notification_actions_map_to_intents() {
        assert_eq!(update_intent(ACTION_INSTALL), Some(UpdateIntent::Install));
        assert_eq!(update_intent(ACTION_RESTART), Some(UpdateIntent::Install));
        assert_eq!(update_intent("tap"), Some(UpdateIntent::OpenStudio));
        assert_eq!(update_intent("something-else"), None);
    }

    #[test]
    fn staged_update_toast_is_shown_unless_studio_is_in_front() {
        assert!(desktop_toast_needed(false, false));
        assert!(desktop_toast_needed(true, false));
        assert!(desktop_toast_needed(false, true));
        assert!(!desktop_toast_needed(true, true));
    }

    #[test]
    fn windows_updates_run_the_installer_without_a_window() {
        for config in [
            include_str!("../tauri.conf.json"),
            include_str!("../tauri.public.conf.json"),
        ] {
            let config: serde_json::Value = serde_json::from_str(config).expect("valid JSON");
            assert_eq!(
                config.pointer("/plugins/updater/windows/installMode"),
                Some(&serde_json::Value::String("quiet".into())),
                "updater must launch the NSIS installer with /S (no installer window)"
            );
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod macos_update_tests {
    use super::{parse_version, tag_is_prerelease};

    #[test]
    fn versions_compare_numerically() {
        assert!(parse_version("0.2.14") > parse_version("0.2.13"));
        assert!(parse_version("v0.3.0") > parse_version("0.2.99"));
        assert_eq!(parse_version("0.2.13"), parse_version("v0.2.13"));
        assert_eq!(parse_version("0.2.13-beta.1"), (0, 2, 13));
        assert!(tag_is_prerelease("v0.2.14-beta.1"));
        assert!(!tag_is_prerelease("v0.2.14"));
    }
}
