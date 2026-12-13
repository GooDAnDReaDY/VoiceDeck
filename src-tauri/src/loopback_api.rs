//! Loopback API (#298): a localhost-only HTTP surface protected by a bearer
//! token. Agents and scripts can start/stop dictation, read the status and
//! fetch the last transcript without touching the UI.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use tauri::Manager;

pub const DEFAULT_PORT: u16 = 47893;
const MAX_HEAD: usize = 8 * 1024;

struct LoopbackHandle {
    stop: Arc<AtomicBool>,
}

static SERVER: Mutex<Option<LoopbackHandle>> = Mutex::new(None);

#[derive(Serialize, Clone)]
pub struct LoopbackState {
    pub enabled: bool,
    pub port: u16,
    pub running: bool,
    pub token: String,
}

fn setting_enabled(app: &tauri::AppHandle) -> bool {
    crate::settings::load(app)
        .loopback_api_enabled
        .unwrap_or(false)
}

fn setting_port(app: &tauri::AppHandle) -> u16 {
    crate::settings::load(app)
        .loopback_api_port
        .unwrap_or(DEFAULT_PORT)
}

fn running() -> bool {
    SERVER.lock().map(|g| g.is_some()).unwrap_or(false)
}

pub fn state(app: &tauri::AppHandle) -> LoopbackState {
    LoopbackState {
        enabled: setting_enabled(app),
        port: setting_port(app),
        running: running(),
        token: crate::secrets::loopback_token().unwrap_or_default(),
    }
}

pub fn stop() {
    if let Some(handle) = SERVER.lock().ok().and_then(|mut guard| guard.take()) {
        handle.stop.store(true, Ordering::Relaxed);
    }
}

pub fn start(app: &tauri::AppHandle, port: u16) -> Result<(), String> {
    stop();
    if port < 1024 {
        return Err("loopback API port must be 1024..=65535".into());
    }
    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| format!("bind 127.0.0.1:{port}: {e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("nonblocking listener: {e}"))?;
    crate::secrets::ensure_loopback_token()?;
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    let app = app.clone();
    std::thread::spawn(move || {
        log::info!("loopback api: listening on 127.0.0.1:{port}");
        while !stop_thread.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => serve(&app, stream),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(e) => {
                    log::warn!("loopback api: accept: {e}");
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
        }
        log::info!("loopback api: stopped");
    });
    if let Ok(mut guard) = SERVER.lock() {
        *guard = Some(LoopbackHandle { stop });
    }
    Ok(())
}

/// Start the API at launch when the user enabled it.
pub fn autostart(app: &tauri::AppHandle) {
    if !setting_enabled(app) {
        return;
    }
    let port = setting_port(app);
    if let Err(e) = start(app, port) {
        log::warn!("loopback api: autostart failed: {e}");
    }
}

/// Parse the request line and the Authorization header (names are
/// case-insensitive). Returns None for malformed requests.
fn parse_head(head: &str) -> Option<(String, String, Option<String>)> {
    let mut lines = head.split("\r\n");
    let mut parts = lines.next()?.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let mut auth = None;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("authorization") {
                auth = Some(value.trim().to_string());
            }
        }
    }
    Some((method, path, auth))
}

fn token_matches(presented: &str, expected: &str) -> bool {
    let a = presented.as_bytes();
    let b = expected.as_bytes();
    if a.len() != b.len() || b.is_empty() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

fn closed(status: u16, reason: &str) -> String {
    format!("HTTP/1.1 {status} {reason}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n")
}

fn json_response(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    )
}

fn serve(app: &tauri::AppHandle, mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                head.extend_from_slice(&buf[..n]);
                if head.len() > MAX_HEAD {
                    let _ =
                        stream.write_all(closed(431, "Request Header Fields Too Large").as_bytes());
                    return;
                }
                if head.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => return,
        }
    }
    let text = String::from_utf8_lossy(&head);
    let Some((method, path, auth)) = parse_head(&text) else {
        let _ = stream.write_all(closed(400, "Bad Request").as_bytes());
        return;
    };
    let expected = crate::secrets::loopback_token().unwrap_or_default();
    let presented = auth
        .as_deref()
        .and_then(|value| value.strip_prefix("Bearer "))
        .unwrap_or("");
    if !token_matches(presented, &expected) {
        let _ = stream.write_all(closed(401, "Unauthorized").as_bytes());
        return;
    }
    let response = match (method.as_str(), path.as_str()) {
        ("GET", "/status") => {
            let (recording, streaming) = app
                .state::<crate::hotkey_manager::HotkeyManager>()
                .inner
                .lock()
                .map(|inner| (inner.recording, inner.streaming))
                .unwrap_or((false, false));
            json_response(
                &serde_json::json!({
                    "version": app.package_info().version.to_string(),
                    "recording": recording,
                    "streaming": streaming,
                })
                .to_string(),
            )
        }
        ("GET", "/last-transcript") => json_response(
            &serde_json::json!({ "text": crate::history::latest_text(app) }).to_string(),
        ),
        ("POST", "/dictation/start") => {
            crate::hotkey_manager::start_from_cli(app);
            closed(202, "Accepted")
        }
        ("POST", "/dictation/stop") => {
            crate::hotkey_manager::stop_from_cli(app);
            closed(202, "Accepted")
        }
        ("POST", "/dictation/cancel") => {
            crate::hotkey_manager::cancel_from_cli(app);
            closed(202, "Accepted")
        }
        ("POST", "/dictation/toggle") => {
            crate::hotkey_manager::toggle_from_cli(app);
            closed(202, "Accepted")
        }
        _ if matches!(
            path.as_str(),
            "/status"
                | "/last-transcript"
                | "/dictation/start"
                | "/dictation/stop"
                | "/dictation/cancel"
                | "/dictation/toggle"
        ) =>
        {
            closed(405, "Method Not Allowed")
        }
        _ => closed(404, "Not Found"),
    };
    let _ = stream.write_all(response.as_bytes());
}

#[tauri::command]
pub fn get_loopback_api_state(app: tauri::AppHandle) -> LoopbackState {
    state(&app)
}

#[tauri::command]
pub fn set_loopback_api(
    app: tauri::AppHandle,
    enabled: bool,
    port: u16,
) -> Result<LoopbackState, String> {
    if !(1024..=65535).contains(&port) {
        return Err("loopback API port must be 1024..=65535".into());
    }
    crate::settings::update(&app, |s| {
        s.loopback_api_enabled = Some(enabled);
        s.loopback_api_port = Some(port);
    })?;
    if enabled {
        start(&app, port)?;
    } else {
        stop();
    }
    Ok(state(&app))
}

#[tauri::command]
pub fn rotate_loopback_token(app: tauri::AppHandle) -> Result<LoopbackState, String> {
    crate::secrets::rotate_loopback_token()?;
    Ok(state(&app))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_request_line_and_auth() {
        let head = "POST /dictation/start HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer abc123\r\n\r\n";
        let (method, path, auth) = parse_head(head).expect("parse");
        assert_eq!(method, "POST");
        assert_eq!(path, "/dictation/start");
        assert_eq!(auth.as_deref(), Some("Bearer abc123"));
    }

    #[test]
    fn auth_header_name_is_case_insensitive() {
        let head = "GET /status HTTP/1.1\r\nauthorization: Bearer x\r\n\r\n";
        let (_, path, auth) = parse_head(head).expect("parse");
        assert_eq!(path, "/status");
        assert_eq!(auth.as_deref(), Some("Bearer x"));
    }

    #[test]
    fn token_compare_is_exact() {
        assert!(token_matches("abc", "abc"));
        assert!(!token_matches("abc", "abd"));
        assert!(!token_matches("", ""));
        assert!(!token_matches("abc", ""));
    }

    #[test]
    fn malformed_request_is_rejected() {
        assert!(parse_head("").is_none());
        assert!(parse_head("GET\r\n\r\n").is_none());
    }
}
