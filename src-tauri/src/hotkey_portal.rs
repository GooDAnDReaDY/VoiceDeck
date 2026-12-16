//! Wayland global shortcuts through `org.freedesktop.portal.GlobalShortcuts`.
//!
//! Wayland compositors do not expose a global key grab API to normal clients,
//! so shortcuts are requested through the desktop portal. The portal shows a
//! system dialog where the user confirms or changes the assigned keys. When
//! the portal is missing or the user cancels, the CLI/compositor fallback
//! (`voicedeck --toggle`, `--record-start/stop`) keeps working.

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;

use tauri::AppHandle;
use zbus::export::futures_core::Stream as _;
use zbus::{
    Connection, MatchRule, MessageStream, ObjectPath, OwnedObjectPath, OwnedVariant, Proxy, Variant,
};

use crate::hotkey_manager::HotkeyConfig;

static BOUND: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(0);
static PORTAL_VERSION: AtomicU32 = AtomicU32::new(0);
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);

const ACTIONS: &[(&str, &str)] = &[
    ("transcribe", "Dictate"),
    ("cancel", "Cancel recording"),
    ("postprocess", "Dictate with AI post-processing"),
    ("translate", "Dictate and translate"),
    ("command", "Command mode"),
    ("search", "Search dictations"),
    ("pause", "Pause or resume recording"),
    ("paste_last", "Paste the latest dictation"),
];

pub(crate) fn bound() -> bool {
    BOUND.load(Ordering::SeqCst)
}

pub(crate) fn last_error() -> Option<String> {
    LAST_ERROR.lock().ok().and_then(|e| e.clone())
}

fn set_error(error: Option<String>) {
    if let Ok(mut slot) = LAST_ERROR.lock() {
        *slot = error;
    }
}

/// Ask the portal to bind the configured shortcuts. Every call supersedes the
/// previous portal session: old signal listeners stay connected but ignore
/// events once the generation changes.
pub(crate) fn bind(app: &AppHandle, _cfg: &HotkeyConfig) {
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    BOUND.store(false, Ordering::SeqCst);
    set_error(None);
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("wayland-hotkeys".into())
        .spawn(move || {
            let outcome = zbus::block_on(bind_and_listen(&app, generation));
            if generation != GENERATION.load(Ordering::SeqCst) {
                return;
            }
            BOUND.store(false, Ordering::SeqCst);
            let message = match outcome {
                Ok(()) => "Wayland portal shortcut session closed".to_string(),
                Err(error) => error,
            };
            set_error(Some(message.clone()));
            log::warn!("wayland portal: {message}");
            crate::hotkey_manager::record_portal_registration(&app, &Err(message));
        });
    if let Err(error) = spawned {
        set_error(Some(format!("spawn wayland portal thread: {error}")));
    }
}

async fn next_message(stream: &mut MessageStream) -> Option<zbus::Message> {
    std::future::poll_fn(|cx| Pin::new(&mut *stream).poll_next(cx))
        .await
        .and_then(Result::ok)
}

async fn wait_response(
    responses: &mut MessageStream,
    request: &OwnedObjectPath,
) -> Result<HashMap<String, OwnedVariant>, String> {
    let want = request.to_string();
    loop {
        let Some(message) = next_message(responses).await else {
            return Err("the desktop portal closed before answering".into());
        };
        let path = message.header().path().map(|path| path.to_string());
        if path.as_deref() != Some(want.as_str()) {
            continue;
        }
        let (code, results): (u32, HashMap<String, OwnedVariant>) = message
            .body()
            .deserialize()
            .map_err(|e| format!("portal response is invalid: {e}"))?;
        return match code {
            0 => Ok(results),
            1 => Err("shortcut binding was cancelled in the system dialog".into()),
            2 => Err("the desktop portal rejected the shortcut request".into()),
            other => Err(format!("the desktop portal returned response code {other}")),
        };
    }
}

async fn bind_and_listen(app: &AppHandle, generation: u64) -> Result<(), String> {
    let conn = Connection::session()
        .await
        .map_err(|e| format!("D-Bus session bus is unavailable: {e}"))?;
    let portal = Proxy::new(
        &conn,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.GlobalShortcuts",
    )
    .await
    .map_err(|e| format!("GlobalShortcuts portal is unavailable: {e}"))?;
    let version: u32 = portal.get_property("version").await.unwrap_or(1);
    PORTAL_VERSION.store(version, Ordering::SeqCst);
    let has_deactivated = version >= 2;

    let response_rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.portal.Request")
        .member("Response")
        .build()
        .map_err(|e| format!("request match rule: {e}"))?;
    let mut responses =
        MessageStream::for_match_rule(response_rule, &conn, std::num::NonZeroUsize::new(64))
            .await
            .map_err(|e| format!("portal response stream: {e}"))?;

    let signal_rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.portal.GlobalShortcuts")
        .build()
        .map_err(|e| format!("shortcut match rule: {e}"))?;
    let mut signals =
        MessageStream::for_match_rule(signal_rule, &conn, std::num::NonZeroUsize::new(64))
            .await
            .map_err(|e| format!("portal signal stream: {e}"))?;

    let token = format!("voicedeck_{}_{generation}", std::process::id());
    let mut options: HashMap<String, Variant<'static>> = HashMap::new();
    options.insert("handle_token".into(), Variant::from(token.clone()));
    options.insert(
        "session_handle_token".into(),
        Variant::from(format!("vd_{}_{generation}", std::process::id())),
    );
    let request: OwnedObjectPath = portal
        .call("CreateSession", &(options,))
        .await
        .map_err(|e| format!("portal CreateSession failed: {e}"))?;
    let mut results = wait_response(&mut responses, &request).await?;
    let session_value = results
        .remove("session_handle")
        .ok_or_else(|| "portal did not return a session handle".to_string())?;
    let session = String::try_from(session_value)
        .map_err(|e| format!("portal session handle is invalid: {e}"))?;
    let session_path = ObjectPath::try_from(session.as_str())
        .map_err(|e| format!("portal session path is invalid: {e}"))?;

    let mut shortcuts: Vec<(String, HashMap<String, Variant<'static>>)> = Vec::new();
    for (id, description) in ACTIONS {
        let mut props: HashMap<String, Variant<'static>> = HashMap::new();
        props.insert("description".into(), Variant::from(*description));
        shortcuts.push(((*id).to_string(), props));
    }
    let mut bind_options: HashMap<String, Variant<'static>> = HashMap::new();
    bind_options.insert(
        "handle_token".into(),
        Variant::from(format!("{token}_bind")),
    );
    let bind_request: OwnedObjectPath = portal
        .call(
            "BindShortcuts",
            &(session_path, shortcuts, "", bind_options),
        )
        .await
        .map_err(|e| format!("portal BindShortcuts failed: {e}"))?;
    let _ = wait_response(&mut responses, &bind_request).await?;

    if generation != GENERATION.load(Ordering::SeqCst) {
        return Ok(());
    }
    BOUND.store(true, Ordering::SeqCst);
    set_error(None);
    log::info!("wayland portal: shortcuts bound (portal version {version})");
    crate::hotkey_manager::record_portal_registration(app, &Ok(()));

    while let Some(message) = next_message(&mut signals).await {
        if generation != GENERATION.load(Ordering::SeqCst) {
            return Ok(());
        }
        let member = message
            .header()
            .member()
            .map(|member| member.to_string())
            .unwrap_or_default();
        if member != "Activated" && member != "Deactivated" {
            continue;
        }
        let parsed: Result<(OwnedObjectPath, String, u64, HashMap<String, OwnedVariant>), _> =
            message.body().deserialize();
        let (signal_session, shortcut_id, _timestamp, _options) = match parsed {
            Ok(value) => value,
            Err(error) => {
                log::debug!("wayland portal: invalid {member} signal: {error}");
                continue;
            }
        };
        if signal_session.to_string() != session {
            continue;
        }
        let pressed = member == "Activated";
        crate::hotkey_manager::portal_action(app, &shortcut_id, pressed, has_deactivated);
    }
    Ok(())
}
