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

use tauri::{AppHandle, Manager};
use zbus::export::futures_core::Stream as _;
use zbus::{
    Connection, MatchRule, MessageStream, ObjectPath, OwnedObjectPath, OwnedVariant, Proxy, Variant,
};

use crate::hotkey_manager::HotkeyConfig;

static BOUND: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(0);
static PORTAL_VERSION: AtomicU32 = AtomicU32::new(0);
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);
/// Session handle of the live portal session. A rebind replaces the session;
/// the previous one is closed instead of being left open (#686).
static SESSION: Mutex<Option<String>> = Mutex::new(None);

/// Ask the portal to close the session a previous bind created: an abandoned
/// session keeps its shortcuts registered and leaks a portal object (#686).
async fn close_previous_session(conn: &Connection) {
    let previous = SESSION.lock().ok().and_then(|mut slot| slot.take());
    let Some(path) = previous else {
        return;
    };
    let closed = conn
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            path.as_str(),
            Some("org.freedesktop.portal.Session"),
            "Close",
            &(),
        )
        .await;
    match closed {
        Ok(_) => log::info!("wayland portal: previous session {path} closed"),
        Err(e) => log::debug!("wayland portal: closing previous session {path} failed: {e}"),
    }
}

fn remember_session(path: &str) {
    if let Ok(mut slot) = SESSION.lock() {
        *slot = Some(path.to_string());
    }
}

const ACTIONS: &[(&str, &str)] = &[
    ("transcribe", "Dictate"),
    ("cancel", "Cancel recording"),
    ("postprocess", "Dictate with AI post-processing"),
    ("translate", "Dictate and translate"),
    ("command", "Command mode"),
    ("search", "Search dictations"),
    ("pause", "Pause or resume recording"),
    ("paste_last", "Paste the latest dictation"),
    ("translate_selection", "Translate the selected text"),
    ("live_captions", "Toggle live bilingual captions"),
];

fn configured_shortcut<'a>(cfg: &'a HotkeyConfig, action: &str) -> &'a str {
    match action {
        "transcribe" => &cfg.transcribe,
        "cancel" => &cfg.cancel,
        "postprocess" => &cfg.postprocess,
        "translate" => &cfg.translate,
        "command" => &cfg.command,
        "search" => &cfg.search,
        "pause" => &cfg.pause,
        "paste_last" => &cfg.paste_last,
        "translate_selection" => &cfg.translate_selection,
        "live_captions" => &cfg.live_captions,
        _ => "",
    }
}

/// Convert the app's shortcut strings (`ctrl+space`, `ctrl+alt+t`, `escape`)
/// to the XDG `preferred_trigger` format (`CTRL+space`, `CTRL+ALT+t`,
/// `Escape`). Unknown keys return `None`: the portal then asks the user to
/// choose a key in the system dialog instead of rejecting the whole request.
fn xdg_trigger(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let parts: Vec<&str> = raw.split('+').map(str::trim).collect();
    let (key, modifiers) = parts.split_last()?;
    if key.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(parts.len());
    for modifier in modifiers {
        let modifier = match modifier.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => "CTRL",
            "alt" | "option" => "ALT",
            "shift" => "SHIFT",
            "super" | "meta" | "win" | "cmd" | "logo" => "LOGO",
            _ => return None,
        };
        out.push(modifier.to_string());
    }
    let lower = key.to_ascii_lowercase();
    let key = match lower.as_str() {
        "space" => "space".to_string(),
        "escape" | "esc" => "Escape".to_string(),
        "enter" | "return" => "Return".to_string(),
        "tab" => "Tab".to_string(),
        "backspace" => "BackSpace".to_string(),
        "delete" => "Delete".to_string(),
        "up" => "Up".to_string(),
        "down" => "Down".to_string(),
        "left" => "Left".to_string(),
        "right" => "Right".to_string(),
        _ if lower.len() == 1 && lower.chars().all(|c| c.is_ascii_alphanumeric()) => lower,
        _ if lower.starts_with('f') && lower[1..].parse::<u8>().is_ok() => key.to_ascii_uppercase(),
        _ => return None,
    };
    out.push(key);
    Some(out.join("+"))
}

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
pub(crate) fn bind(app: &AppHandle, cfg: &HotkeyConfig) {
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    BOUND.store(false, Ordering::SeqCst);
    set_error(None);
    let app = app.clone();
    let cfg = cfg.clone();
    let spawned = std::thread::Builder::new()
        .name("wayland-hotkeys".into())
        .spawn(move || {
            let outcome = zbus::block_on(bind_and_listen(&app, &cfg, generation));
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

fn is_portal_sender(sender: Option<&str>, owner: &str) -> bool {
    sender.is_some_and(|sender| sender == owner)
}

async fn wait_response(
    responses: &mut MessageStream,
    request: &OwnedObjectPath,
    portal_owner: &str,
) -> Result<HashMap<String, OwnedVariant>, String> {
    let want = request.to_string();
    loop {
        let Some(message) = next_message(responses).await else {
            return Err("the desktop portal closed before answering".into());
        };
        let sender = message.header().sender().map(|sender| sender.to_string());
        if !is_portal_sender(sender.as_deref(), portal_owner) {
            log::debug!("wayland portal: ignoring response from a foreign sender");
            continue;
        }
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

async fn bind_and_listen(
    app: &AppHandle,
    cfg: &HotkeyConfig,
    generation: u64,
) -> Result<(), String> {
    let conn = Connection::session()
        .await
        .map_err(|e| format!("D-Bus session bus is unavailable: {e}"))?;
    // Signals on the session bus carry the sender's unique name. Resolve the
    // portal's current owner once and accept portal responses and shortcut
    // signals only from that name: any other local process could otherwise
    // forge Activated/Deactivated for our session path.
    let portal_owner: String = conn
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetNameOwner",
            &("org.freedesktop.portal.Desktop",),
        )
        .await
        .map_err(|e| format!("desktop portal is not on the session bus: {e}"))?
        .body()
        .deserialize::<String>()
        .map_err(|e| format!("desktop portal owner reply is invalid: {e}"))?;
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
    let mut results = wait_response(&mut responses, &request, &portal_owner).await?;
    let session_value = results
        .remove("session_handle")
        .ok_or_else(|| "portal did not return a session handle".to_string())?;
    let session = String::try_from(session_value)
        .map_err(|e| format!("portal session handle is invalid: {e}"))?;
    let session_path = ObjectPath::try_from(session.as_str())
        .map_err(|e| format!("portal session path is invalid: {e}"))?;
    // The new session supersedes the previous one: close it first, so its
    // shortcuts stop firing and no portal object is leaked (#686).
    close_previous_session(&conn).await;
    remember_session(&session);

    let mut shortcuts: Vec<(String, HashMap<String, Variant<'static>>)> = Vec::new();
    let mut active_actions = 0usize;
    for (id, description) in ACTIONS {
        if *id == "cancel" && !crate::hotkey_manager::cancel_shortcut_enabled(cfg) {
            continue;
        }
        active_actions += 1;
        let mut props: HashMap<String, Variant<'static>> = HashMap::new();
        props.insert("description".into(), Variant::from(*description));
        if let Some(trigger) = xdg_trigger(configured_shortcut(cfg, id)) {
            props.insert("preferred_trigger".into(), Variant::from(trigger));
        }
        shortcuts.push(((*id).to_string(), props));
    }
    let mut bind_options: HashMap<String, Variant<'static>> = HashMap::new();
    bind_options.insert(
        "handle_token".into(),
        Variant::from(format!("{token}_bind")),
    );
    // The system portal dialog asks the user to confirm the shortcuts (#730):
    // say so in a notice and bring Studio forward when it is behind other
    // windows, otherwise the dialog appears with no explanation.
    let message = crate::overlay::localized_message(
        app,
        "Подтвердите сочетания клавиш в системном окне",
        "Confirm the shortcut keys in the system dialog",
    );
    crate::notices::publish(
        app,
        "hotkey.portal_confirm",
        "info",
        &message,
        serde_json::json!({}),
        30_000,
    );
    let raise = app
        .get_webview_window("studio")
        .map(|window| !window.is_focused().unwrap_or(false))
        .unwrap_or(false);
    if raise {
        crate::tray::show_studio(app, Some("io".to_string()));
    }
    let bind_request: OwnedObjectPath = portal
        .call(
            "BindShortcuts",
            &(session_path, shortcuts, "", bind_options),
        )
        .await
        .map_err(|e| format!("portal BindShortcuts failed: {e}"))?;
    let bind_results = wait_response(&mut responses, &bind_request, &portal_owner).await?;
    // A successful response alone is not enough: KDE Plasma 5.27's portal
    // returns success (and opens System Settings) without registering any of
    // the requested actions. Check that the response actually lists shortcuts.
    let bound_count = bind_results
        .get("shortcuts")
        .and_then(|value| value.try_clone().ok())
        .and_then(|value| zbus::Array::try_from(value).ok())
        .map(|shortcuts| shortcuts.len())
        .unwrap_or(0);
    if bound_count == 0 {
        return Err(
            "the desktop portal did not bind any shortcuts (KDE Plasma 5.27 portal is incomplete; bind `voicedeck --toggle` in your compositor instead)"
                .into(),
        );
    }

    if generation != GENERATION.load(Ordering::SeqCst) {
        return Ok(());
    }
    BOUND.store(true, Ordering::SeqCst);
    set_error(None);
    if bound_count < active_actions {
        log::warn!("wayland portal: only {bound_count} of {active_actions} shortcuts were bound");
    }
    log::info!("wayland portal: {bound_count} shortcuts bound (portal version {version})");
    crate::hotkey_manager::record_portal_registration(app, &Ok(()));

    while let Some(message) = next_message(&mut signals).await {
        if generation != GENERATION.load(Ordering::SeqCst) {
            return Ok(());
        }
        let sender = message.header().sender().map(|sender| sender.to_string());
        if !is_portal_sender(sender.as_deref(), &portal_owner) {
            log::debug!("wayland portal: ignoring shortcut signal from a foreign sender");
            continue;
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

#[cfg(test)]
mod tests {
    use super::{is_portal_sender, xdg_trigger};

    #[test]
    fn only_portal_owner_signals_are_accepted() {
        assert!(is_portal_sender(Some(":1.42"), ":1.42"));
        assert!(!is_portal_sender(Some(":1.99"), ":1.42"));
        assert!(!is_portal_sender(None, ":1.42"));
    }

    #[test]
    fn triggers_are_converted_to_xdg_syntax() {
        assert_eq!(xdg_trigger("ctrl+space").as_deref(), Some("CTRL+space"));
        assert_eq!(xdg_trigger("ctrl+alt+t").as_deref(), Some("CTRL+ALT+t"));
        assert_eq!(xdg_trigger("escape").as_deref(), Some("Escape"));
        assert_eq!(xdg_trigger("shift+f1").as_deref(), Some("SHIFT+F1"));
        assert_eq!(xdg_trigger("super+v").as_deref(), Some("LOGO+v"));
        assert_eq!(xdg_trigger(""), None);
        assert_eq!(xdg_trigger("ctrl+media_next"), None);
        assert_eq!(xdg_trigger("bogus+space"), None);
    }
}
