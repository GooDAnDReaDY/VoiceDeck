//! Loopback API (#298): a localhost-only HTTP surface protected by a bearer
//! token. Agents and scripts can start/stop dictation, read the status and
//! fetch the last transcript without touching the UI.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};
use tauri::Manager;

pub const DEFAULT_PORT: u16 = 47893;
const MAX_HEAD: usize = 8 * 1024;
const MAX_BODY: usize = 64 * 1024;
const MAX_CONCURRENT_CONNECTIONS: usize = 32;
/// Audio transcriptions are serialized: one upload at a time, while control
/// endpoints stay responsive on their own connection threads.
static AUDIO_SLOT: Mutex<()> = Mutex::new(());

struct LoopbackHandle {
    stop: Arc<AtomicBool>,
    join: std::thread::JoinHandle<()>,
    discovery: Option<std::path::PathBuf>,
}

/// Version of the loopback HTTP contract; included in /capabilities and the
/// owner-only local-api.json discovery file.
pub const API_VERSION: &str = "1";

static SERVER: Mutex<Option<LoopbackHandle>> = Mutex::new(None);

#[derive(Serialize, Clone)]
pub struct LoopbackState {
    pub enabled: bool,
    pub port: u16,
    pub running: bool,
    pub token: String,
    pub mcp_enabled: bool,
    pub mcp_allow_control: bool,
    pub save_history: bool,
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
        mcp_enabled: crate::settings::load(app).mcp_enabled.unwrap_or(false),
        mcp_allow_control: crate::settings::load(app)
            .mcp_allow_control
            .unwrap_or(false),
        save_history: crate::settings::load(app)
            .loopback_api_save_history
            .unwrap_or(false),
    }
}

pub fn stop() {
    if let Some(handle) = SERVER.lock().ok().and_then(|mut guard| guard.take()) {
        handle.stop.store(true, Ordering::Relaxed);
        // Joining releases the listener before a new start binds the same
        // port: an unjoined thread would keep it busy for up to one poll.
        if handle.join.join().is_err() {
            log::warn!("loopback api: server thread panicked");
        }
        if let Some(path) = handle.discovery.as_deref() {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn discovery_path(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("app data dir: {error}"))?;
    crate::paths::ensure_private_dir(&dir).map_err(|error| error.to_string())?;
    Ok(dir.join("local-api.json"))
}

fn write_discovery(
    app: &tauri::AppHandle,
    port: u16,
    token: &str,
) -> Result<std::path::PathBuf, String> {
    let path = discovery_path(app)?;
    let body = serde_json::json!({
        "apiVersion": API_VERSION,
        "appVersion": app.package_info().version.to_string(),
        "baseUrl": format!("http://127.0.0.1:{port}"),
        "port": port,
        "token": token,
        "capabilities": [
            "dictation",
            "mcp",
            "openai.transcriptions",
            "openai.models",
            "history.variants",
            "capabilities"
        ]
    });
    let mut text = body.to_string();
    text.push('\n');
    crate::atomic_file::write_atomic(&path, text.as_bytes())?;
    crate::paths::restrict_file(&path);
    Ok(path)
}

fn api_model_object(id: &str) -> Value {
    json!({
        "id": id,
        "object": "model",
        "created": 0,
        "owned_by": "voicedeck"
    })
}

fn api_models_payload(ids: &[String]) -> Value {
    json!({
        "object": "list",
        "data": ids.iter().map(|id| api_model_object(id)).collect::<Vec<_>>()
    })
}

pub fn start(app: &tauri::AppHandle, port: u16) -> Result<(), String> {
    stop();
    // The discovery file of an earlier run names a port and a token; a
    // failed start must not leave it behind, or the MCP bridge reads that
    // port and sends the token to whatever now listens there (#722). The
    // fresh file is written only after a successful bind.
    if let Ok(path) = discovery_path(app) {
        let _ = std::fs::remove_file(path);
    }
    if port < 1024 {
        return Err("loopback API port must be 1024..=65535".into());
    }
    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| format!("bind 127.0.0.1:{port}: {e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("nonblocking listener: {e}"))?;
    let token = crate::secrets::ensure_loopback_token()?;
    let discovery = Some(write_discovery(app, port, &token)?);
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    let app = app.clone();
    let active = Arc::new(AtomicUsize::new(0));
    struct ActiveGuard(Arc<AtomicUsize>);
    impl Drop for ActiveGuard {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::Relaxed);
        }
    }
    let join = std::thread::spawn(move || {
        log::info!("loopback api: listening on 127.0.0.1:{port}");
        while !stop_thread.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    if active.load(Ordering::Relaxed) >= MAX_CONCURRENT_CONNECTIONS {
                        let _ = stream.write_all(closed(503, "Service Unavailable").as_bytes());
                        continue;
                    }
                    active.fetch_add(1, Ordering::Relaxed);
                    let guard = ActiveGuard(Arc::clone(&active));
                    let app = app.clone();
                    std::thread::spawn(move || {
                        let _guard = guard;
                        serve(&app, stream);
                    });
                }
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
        *guard = Some(LoopbackHandle {
            stop,
            join,
            discovery,
        });
    }
    Ok(())
}

/// Start the API at launch when the user enabled it.
pub fn autostart(app: &tauri::AppHandle) {
    if !setting_enabled(app) {
        // Do not leave a token-bearing discovery file from a previous run.
        if let Ok(path) = discovery_path(app) {
            let _ = std::fs::remove_file(path);
        }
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

fn http_response(status: u16, reason: &str, content_type: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn json_response_status(status: u16, reason: &str, body: &str) -> String {
    http_response(status, reason, "application/json", body)
}

/// `GET /v1/history/{id}/subtitles?format=srt|vtt` (#392).
fn history_subtitles_response(app: &tauri::AppHandle, id: &str, format: &str) -> String {
    if !matches!(format, "srt" | "vtt") {
        return json_response_status(
            400,
            "Bad Request",
            &serde_json::json!({ "error": "format must be srt or vtt" }).to_string(),
        );
    }
    let Some(entry) = crate::history::get_entry(app, id) else {
        return json_response_status(
            404,
            "Not Found",
            &serde_json::json!({ "error": "history entry not found" }).to_string(),
        );
    };
    let body = crate::timestamps::subtitles_from_words(
        entry.words.as_deref().unwrap_or(&[]),
        entry.duration_ms,
        format,
    )
    .ok()
    .flatten()
    .or_else(|| {
        if entry.text.trim().is_empty() {
            return None;
        }
        let cue =
            crate::timestamps::Cue::new(0, entry.duration_ms.max(1), entry.text.clone()).ok()?;
        let cues = [cue];
        if format == "srt" {
            crate::timestamps::serialize_srt(&cues).ok()
        } else {
            crate::timestamps::serialize_vtt(&cues).ok()
        }
    });
    match body {
        Some(body) => {
            let content_type = if format == "srt" {
                "application/x-subrip; charset=utf-8"
            } else {
                "text/vtt; charset=utf-8"
            };
            http_response(200, "OK", content_type, &body)
        }
        None => json_response_status(
            404,
            "Not Found",
            &serde_json::json!({ "error": "no transcript text for subtitles" }).to_string(),
        ),
    }
}

fn openai_error_response(error: &crate::openai_api::ApiError) -> String {
    http_response(
        error.status,
        error.reason,
        "application/json",
        &error.json(),
    )
}

/// Handle OpenAI Audio API `POST /v1/audio/transcriptions` synchronously.
fn openai_busy_response() -> String {
    let body = r#"{"error":{"message":"Another transcription is already in progress; retry shortly.","type":"server_error","param":null,"code":"busy"}}"#;
    format!(
        "HTTP/1.1 503 Service Unavailable\r\nRetry-After: 1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn openai_transcription_response(
    app: &tauri::AppHandle,
    content_type: &str,
    body: Vec<u8>,
) -> String {
    let request = match crate::openai_api::parse_request(content_type, &body) {
        Ok(request) => request,
        Err(error) => return openai_error_response(&error),
    };
    // parse_request copies the uploaded file into AudioRequest; release the
    // raw HTTP body before decoding/transcribing so memory is not held 2x.
    drop(body);
    let save_history = crate::settings::load(app)
        .loopback_api_save_history
        .unwrap_or(false);
    let response_format = request.response_format.clone();
    match crate::file_transcribe::transcribe_api_request(app, request, save_history) {
        Ok(result) => {
            let (response_type, response_body) =
                crate::openai_api::format_success(&response_format, &result);
            http_response(200, "OK", response_type, &response_body)
        }
        Err(error) => {
            log::warn!(
                "loopback api: transcription failed: {} (status {}, code {})",
                error.message,
                error.status,
                error.code
            );
            openai_error_response(&error)
        }
    }
}

fn json_response(body: &str) -> String {
    json_response_status(200, "OK", body)
}

fn job_id_from_path(path: &str) -> Option<u64> {
    path.strip_prefix("/v1/transcriptions/")?.parse().ok()
}

fn serve(app: &tauri::AppHandle, mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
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
    let is_openai_audio = method == "POST" && path == "/v1/audio/transcriptions";
    let is_openai_route =
        is_openai_audio || path == "/v1/models" || path.starts_with("/v1/models/");
    let expected = crate::secrets::loopback_token().unwrap_or_default();
    let presented = auth
        .as_deref()
        .and_then(|value| value.strip_prefix("Bearer "))
        .unwrap_or("");
    if !token_matches(presented, &expected) {
        let response = if is_openai_route {
            openai_error_response(&crate::openai_api::ApiError::unauthorized())
        } else {
            closed(401, "Unauthorized")
        };
        let _ = stream.write_all(response.as_bytes());
        return;
    }
    // Reserve the single audio transcription slot before reading a large
    // body so queued uploads do not each hold 100 MiB in memory. Never block
    // the connection thread indefinitely on a busy slot.
    let _audio_slot = if is_openai_audio {
        match AUDIO_SLOT.try_lock() {
            Ok(guard) => Some(guard),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => {
                let _ = stream.write_all(openai_busy_response().as_bytes());
                return;
            }
        }
    } else {
        None
    };
    let content_length = header_value(&text, "content-length")
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let max_body = if is_openai_audio {
        crate::openai_api::MAX_AUDIO_FILE_BYTES.saturating_add(1024 * 1024)
    } else {
        MAX_BODY
    };
    if content_length > max_body {
        let response = if is_openai_audio {
            openai_error_response(&crate::openai_api::ApiError::too_large(format!(
                "audio request exceeds the {} MiB limit",
                crate::openai_api::MAX_AUDIO_FILE_BYTES / (1024 * 1024)
            )))
        } else {
            closed(413, "Payload Too Large")
        };
        let _ = stream.write_all(response.as_bytes());
        return;
    }
    if is_openai_audio {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    }
    let mut body = match head.windows(4).position(|w| w == b"\r\n\r\n") {
        Some(position) => head[position + 4..].to_vec(),
        None => Vec::new(),
    };
    while body.len() < content_length {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                body.extend_from_slice(&buf[..n]);
                if body.len() > max_body {
                    let response = if is_openai_audio {
                        openai_error_response(&crate::openai_api::ApiError::too_large(format!(
                            "audio request exceeds the {} MiB limit",
                            crate::openai_api::MAX_AUDIO_FILE_BYTES / (1024 * 1024)
                        )))
                    } else {
                        closed(413, "Payload Too Large")
                    };
                    let _ = stream.write_all(response.as_bytes());
                    return;
                }
            }
            Err(_) => return,
        }
    }
    let mut raw_body = body;
    raw_body.truncate(content_length.min(raw_body.len()));
    let body = if is_openai_audio {
        String::new()
    } else {
        String::from_utf8_lossy(&raw_body).to_string()
    };
    let response = match (method.as_str(), path.as_str()) {
        ("POST", "/v1/audio/transcriptions") => {
            let content_type = header_value(&text, "content-type").unwrap_or_default();
            openai_transcription_response(app, &content_type, raw_body)
        }
        ("GET", "/v1/models") => {
            let ids = crate::models::api_model_ids(app);
            json_response(&api_models_payload(&ids).to_string())
        }
        _ if method == "GET" && path.starts_with("/v1/models/") => {
            let requested = path.trim_start_matches("/v1/models/");
            let ids = crate::models::api_model_ids(app);
            if ids.iter().any(|id| id == requested) {
                json_response(&api_model_object(requested).to_string())
            } else {
                openai_error_response(&crate::openai_api::ApiError::model_not_found(format!(
                    "Unknown model '{requested}'."
                )))
            }
        }
        ("GET", "/capabilities") => {
            let settings = crate::settings::load(app);
            let active = settings.active_model.map(|path| {
                std::path::Path::new(&path)
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or(path)
            });
            json_response(
                &json!({
                    "api_version": API_VERSION,
                    "version": app.package_info().version.to_string(),
                    "active_model": active,
                    "models": crate::models::api_model_ids(app),
                    "openai": {
                        "transcriptions": true,
                        "models": true,
                        "prompt": "model-dependent",
                        "temperature": "model-dependent"
                    },
                    "limits": {
                        "max_audio_bytes": crate::openai_api::MAX_AUDIO_FILE_BYTES,
                        "max_concurrent_connections": MAX_CONCURRENT_CONNECTIONS
                    }
                })
                .to_string(),
            )
        }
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
                    "api_version": API_VERSION,
                    "recording": recording,
                    "streaming": streaming,
                    "meeting": crate::meeting::status_snapshot(app),
                })
                .to_string(),
            )
        }
        ("GET", "/last-transcript") => json_response(
            &serde_json::json!({ "text": crate::history::latest_text(app) }).to_string(),
        ),
        ("GET", "/asr-stats") => {
            let stats = crate::asr_stats::snapshot();
            json_response(&serde_json::json!(stats).to_string())
        }
        _ if method == "GET" && path.starts_with("/v1/history/") && path.contains("/subtitles") => {
            let rest = path.trim_start_matches("/v1/history/");
            let (id, query) = rest.split_once("/subtitles").unwrap_or((rest, ""));
            let format = query
                .trim_start_matches('?')
                .split('&')
                .find_map(|pair| pair.strip_prefix("format="))
                .unwrap_or("srt");
            history_subtitles_response(app, id, format)
        }
        ("GET", "/v1/transcriptions") => {
            json_response(&serde_json::json!({ "jobs": crate::file_queue::list() }).to_string())
        }
        ("POST", "/v1/transcriptions") => {
            if !crate::settings::load(app)
                .file_transcription_enabled
                .unwrap_or(true)
            {
                closed(404, "Not Found")
            } else {
                let path = serde_json::from_str::<Value>(&body).ok().and_then(|value| {
                    value
                        .get("path")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                });
                match path {
                    Some(path) => {
                        match crate::file_queue::enqueue(app, std::path::PathBuf::from(path)) {
                            Ok(job) => json_response_status(
                                202,
                                "Accepted",
                                &serde_json::json!({ "job": job }).to_string(),
                            ),
                            Err(error) => json_response_status(
                                400,
                                "Bad Request",
                                &serde_json::json!({ "error": error }).to_string(),
                            ),
                        }
                    }
                    None => closed(400, "Bad Request"),
                }
            }
        }
        _ if method == "GET" && path.starts_with("/history/") && path.ends_with("/variants") => {
            let id = path
                .trim_start_matches("/history/")
                .trim_end_matches("/variants");
            match crate::history::get_entry(app, id) {
                Some(entry) => {
                    json_response(&json!({"id": entry.id, "variants": entry.variants}).to_string())
                }
                None => closed(404, "Not Found"),
            }
        }
        ("POST", "/history/variant/active") => {
            let parsed: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            let id = parsed.get("id").and_then(Value::as_str).unwrap_or("");
            let variant_id = parsed
                .get("variant_id")
                .and_then(Value::as_str)
                .unwrap_or("");
            if id.is_empty() || variant_id.is_empty() {
                closed(400, "Bad Request")
            } else {
                match crate::history::activate_history_variant(app, id, variant_id) {
                    Ok(entry) => json_response(
                        &json!({
                            "id": entry.id,
                            "text": entry.text,
                            "model": entry.model,
                            "variants": entry.variants
                        })
                        .to_string(),
                    ),
                    Err(error) => {
                        json_response_status(404, "Not Found", &json!({"error": error}).to_string())
                    }
                }
            }
        }
        _ if method == "GET" && path.starts_with("/v1/transcriptions/") => {
            match job_id_from_path(&path).and_then(crate::file_queue::get) {
                Some(job) => json_response(&serde_json::json!({ "job": job }).to_string()),
                None => closed(404, "Not Found"),
            }
        }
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
        ("POST", "/meeting/auto-detect") => match crate::meeting::auto_meeting_detected(app) {
            Ok(status) => json_response(&serde_json::json!({ "meeting": status }).to_string()),
            Err(error) => json_response_status(
                409,
                "Conflict",
                &serde_json::json!({ "error": error }).to_string(),
            ),
        },
        ("POST", "/meeting/cancel") => match crate::meeting::cancel_awaiting_from_api(app) {
            Ok(cancelled) => json_response(
                &serde_json::json!({
                    "cancelled": cancelled,
                    "meeting": crate::meeting::status_snapshot(app),
                })
                .to_string(),
            ),
            Err(error) => json_response_status(
                500,
                "Internal Server Error",
                &serde_json::json!({ "error": error }).to_string(),
            ),
        },
        ("POST", "/mcp") => {
            let settings = crate::settings::load(app);
            if !settings.mcp_enabled.unwrap_or(false) {
                closed(404, "Not Found")
            } else {
                let reply = mcp_handle(app, &body, settings.mcp_allow_control.unwrap_or(false));
                if reply.is_null() {
                    closed(202, "Accepted")
                } else {
                    json_response(&reply.to_string())
                }
            }
        }
        _ if matches!(
            path.as_str(),
            "/status"
                | "/last-transcript"
                | "/dictation/start"
                | "/dictation/stop"
                | "/dictation/cancel"
                | "/dictation/toggle"
                | "/meeting/cancel"
                | "/meeting/auto-detect"
        ) =>
        {
            closed(405, "Method Not Allowed")
        }
        _ if path == "/v1/models" || path.starts_with("/v1/models/") => {
            openai_error_response(&crate::openai_api::ApiError::new(
                405,
                "Method Not Allowed",
                "invalid_request_error",
                "method_not_allowed",
                "Method not allowed for this endpoint.",
            ))
        }
        _ => closed(404, "Not Found"),
    };
    let _ = stream.write_all(response.as_bytes());
}

/// Case-insensitive header lookup in the request head.
fn header_value(head: &str, name: &str) -> Option<String> {
    for line in head.split("\r\n").skip(1) {
        if let Some((key, value)) = line.split_once(':') {
            if key.trim().eq_ignore_ascii_case(name) {
                return Some(value.trim().to_string());
            }
        }
    }
    None
}

fn mcp_error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn mcp_text(id: Value, text: &str, is_error: bool) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "content": [{"type": "text", "text": text}],
            "isError": is_error,
        }
    })
}

#[cfg_attr(not(test), allow(dead_code))]
fn mcp_file_tool_requires_control(name: &str) -> bool {
    matches!(name, "voicedeck_transcribe_file" | "voicedeck_file_job")
}

/// Domain of an MCP tool; `Ok(None)` is public metadata that needs no grant.
fn mcp_tool_domain(name: &str) -> Result<Option<&'static str>, ()> {
    match name {
        "voicedeck_status" | "voicedeck_asr_stats" => Ok(None),
        "voicedeck_last_transcript" | "voicedeck_history_search" => Ok(Some("history.read")),
        "voicedeck_dictionary" => Ok(Some("dictionary.read")),
        "voicedeck_models" => Ok(Some("models.read")),
        "voicedeck_start_dictation"
        | "voicedeck_stop_dictation"
        | "voicedeck_cancel_dictation"
        | "voicedeck_trigger" => Ok(Some("dictation.trigger")),
        "voicedeck_transcribe_file" | "voicedeck_file_job" => Ok(Some("files.trigger")),
        _ => Err(()),
    }
}

fn mcp_audit_path(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    app.path()
        .app_data_dir()
        .map(|dir| crate::mcp::audit_file(&dir))
        .map_err(|error| format!("app data dir: {error}"))
}

fn mcp_tools() -> Value {
    let tool = |name: &str, description: &str| {
        json!({
            "name": name,
            "description": description,
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false}
        })
    };
    json!([
        tool(
            "voicedeck_status",
            "Return the VoiceDeck version and recording state."
        ),
        tool(
            "voicedeck_last_transcript",
            "Return the latest transcript text."
        ),
        tool(
            "voicedeck_asr_stats",
            "Return session ASR throughput statistics (p50/p95/max RTF)."
        ),
        tool(
            "voicedeck_dictionary",
            "Return the user's custom words and snippets (dictionary.read)."
        ),
        json!({
            "name": "voicedeck_history_search",
            "description": "Search recent dictation history by text (history.read).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "Case-insensitive text filter"},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 50}
                },
                "additionalProperties": false
            }
        }),
        tool(
            "voicedeck_models",
            "Return catalog speech models and the active model (models.read)."
        ),
        tool("voicedeck_start_dictation", "Start a dictation session."),
        tool(
            "voicedeck_stop_dictation",
            "Stop the active dictation and insert the text."
        ),
        tool(
            "voicedeck_cancel_dictation",
            "Cancel the active dictation without inserting."
        ),
        json!({
            "name": "voicedeck_trigger",
            "description": "Run a dictation trigger URL such as voicedeck://trigger/dictate (dictation.trigger).",
            "inputSchema": {
                "type": "object",
                "properties": {"url": {"type": "string"}},
                "required": ["url"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "voicedeck_transcribe_file",
            "description": "Queue an audio or video file for transcription; returns the job.",
            "inputSchema": {
                "type": "object",
                "properties": {"path": {"type": "string", "description": "Absolute path on this machine"}},
                "required": ["path"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "voicedeck_file_job",
            "description": "Return one file transcription job by id.",
            "inputSchema": {
                "type": "object",
                "properties": {"id": {"type": "integer"}},
                "required": ["id"],
                "additionalProperties": false
            }
        }),
    ])
}

fn mcp_execute_tool(app: &tauri::AppHandle, name: &str, arguments: &Value) -> (bool, String) {
    match name {
        "voicedeck_status" => {
            let (recording, streaming) = app
                .state::<crate::hotkey_manager::HotkeyManager>()
                .inner
                .lock()
                .map(|inner| (inner.recording, inner.streaming))
                .unwrap_or((false, false));
            (
                false,
                json!({
                    "version": app.package_info().version.to_string(),
                    "recording": recording,
                    "streaming": streaming,
                    "meeting": crate::meeting::status_snapshot(app),
                })
                .to_string(),
            )
        }
        "voicedeck_last_transcript" => {
            (false, crate::history::latest_text(app).unwrap_or_default())
        }
        "voicedeck_asr_stats" => (
            false,
            serde_json::to_string(&crate::asr_stats::snapshot()).unwrap_or_default(),
        ),
        "voicedeck_dictionary" => {
            let settings = crate::settings::load(app);
            (
                false,
                json!({
                    "custom_words": settings.custom_words.unwrap_or_default(),
                    "snippets": settings.snippets.unwrap_or_default(),
                })
                .to_string(),
            )
        }
        "voicedeck_history_search" => {
            let query = arguments
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_lowercase();
            let limit = arguments
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(10)
                .clamp(1, 50) as usize;
            let entries = crate::history::recent_entries(app, 500)
                .into_iter()
                .filter(|entry| query.is_empty() || entry.text.to_lowercase().contains(&query))
                .take(limit)
                .map(|entry| {
                    json!({
                        "id": entry.id,
                        "created_at": entry.created_at,
                        "text": entry.text,
                        "app": entry.app,
                        "model": entry.model,
                    })
                })
                .collect::<Vec<_>>();
            (false, json!({ "entries": entries }).to_string())
        }
        "voicedeck_models" => {
            let manager = app.state::<crate::models::ModelsManager>();
            match crate::models::list_models(app.clone(), manager) {
                Ok(models) => (false, json!({ "models": models }).to_string()),
                Err(error) => (true, error),
            }
        }
        "voicedeck_trigger" => {
            let Some(url) = arguments.get("url").and_then(Value::as_str) else {
                return (true, "url is required".into());
            };
            match crate::mcp::parse_trigger_url(url) {
                Ok(crate::mcp::TriggerAction::Dictate) => {
                    crate::hotkey_manager::start_from_cli(app);
                    (false, "accepted".into())
                }
                Ok(crate::mcp::TriggerAction::Stop) => {
                    crate::hotkey_manager::stop_from_cli(app);
                    (false, "accepted".into())
                }
                Ok(crate::mcp::TriggerAction::Cancel) => {
                    crate::hotkey_manager::cancel_from_cli(app);
                    (false, "accepted".into())
                }
                Ok(crate::mcp::TriggerAction::Toggle) => {
                    crate::hotkey_manager::toggle_from_cli(app);
                    (false, "accepted".into())
                }
                Err(error) => (true, format!("invalid trigger URL: {error}")),
            }
        }
        "voicedeck_transcribe_file" => {
            if !crate::settings::load(app)
                .file_transcription_enabled
                .unwrap_or(true)
            {
                return (true, "file transcription is disabled in Labs".into());
            }
            let Some(path) = arguments.get("path").and_then(Value::as_str) else {
                return (true, "path is required".into());
            };
            match crate::file_queue::enqueue(app, std::path::PathBuf::from(path)) {
                Ok(job) => (false, serde_json::to_string(&job).unwrap_or_default()),
                Err(error) => (true, error),
            }
        }
        "voicedeck_file_job" => {
            let Some(job_id) = arguments.get("id").and_then(Value::as_u64) else {
                return (true, "id is required".into());
            };
            match crate::file_queue::get(job_id) {
                Some(job) => (false, serde_json::to_string(&job).unwrap_or_default()),
                None => (true, "file job not found".into()),
            }
        }
        "voicedeck_start_dictation" => {
            crate::hotkey_manager::start_from_cli(app);
            (false, "accepted".into())
        }
        "voicedeck_stop_dictation" => {
            crate::hotkey_manager::stop_from_cli(app);
            (false, "accepted".into())
        }
        "voicedeck_cancel_dictation" => {
            crate::hotkey_manager::cancel_from_cli(app);
            (false, "accepted".into())
        }
        _ => (true, "unknown tool".into()),
    }
}

fn mcp_handle(app: &tauri::AppHandle, body: &str, control: bool) -> Value {
    let request: Value = match serde_json::from_str(body) {
        Ok(value) => value,
        Err(_) => return mcp_error(Value::Null, -32700, "parse error"),
    };
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let method = request.get("method").and_then(|m| m.as_str()).unwrap_or("");
    match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "voicedeck", "version": app.package_info().version.to_string()}
            }
        }),
        "notifications/initialized" => Value::Null,
        "tools/list" => json!({"jsonrpc": "2.0", "id": id, "result": {"tools": mcp_tools()}}),
        "tools/call" => {
            let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
            let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
            log::info!("loopback api: MCP tools/call {name}");
            let Ok(domain) = mcp_tool_domain(name) else {
                return mcp_error(id, -32602, "unknown tool");
            };
            let arguments = params.get("arguments").cloned().unwrap_or(Value::Null);
            let args_hash = crate::mcp::hash_args(&arguments);
            let mut audit: Option<(std::path::PathBuf, String, Option<String>)> = None;
            if let Some(domain) = domain {
                let path = match mcp_audit_path(app) {
                    Ok(path) => path,
                    Err(error) => {
                        return mcp_text(id, &format!("MCP audit unavailable: {error}"), true)
                    }
                };
                let settings = crate::settings::load(app);
                let session = crate::mcp::approved_in_session(domain);
                // "Allow dictation control" covers dictation only: files.trigger
                // needs its own grant or a per-call approval (#698).
                let granted = crate::mcp::domain_granted_in(&settings, session, control, domain);
                let mode = crate::mcp::parse_approval_mode(settings.mcp_approval_mode.as_deref());
                match crate::mcp::decide(domain, granted, mode, session) {
                    crate::mcp::PolicyDecision::Deny => {
                        let _ = crate::mcp::begin_audit(
                            &path,
                            name,
                            Some(domain),
                            &args_hash,
                            "denied",
                            "denied",
                        );
                        return mcp_text(id, "MCP domain is denied by policy", true);
                    }
                    crate::mcp::PolicyDecision::NeedsApproval => {
                        let audit_id = match crate::mcp::begin_audit(
                            &path,
                            name,
                            Some(domain),
                            &args_hash,
                            "needs_approval",
                            "pending",
                        ) {
                            Ok(audit_id) => audit_id,
                            Err(error) => {
                                return mcp_text(
                                    id,
                                    &format!("MCP audit unavailable: {error}"),
                                    true,
                                )
                            }
                        };
                        let args_preview = crate::mcp::approval_args_preview(&arguments, 200);
                        if !crate::mcp::request_approval(
                            app,
                            name,
                            domain,
                            &args_hash,
                            &args_preview,
                        ) {
                            let _ = crate::mcp::finish_audit(
                                &path,
                                &audit_id,
                                Some("rejected"),
                                "denied",
                                "not_approved",
                                0,
                            );
                            return mcp_text(id, "MCP tool call was not approved", true);
                        }
                        audit = Some((path, audit_id, Some("approved".into())));
                    }
                    crate::mcp::PolicyDecision::Allow => {
                        let audit_id = match crate::mcp::begin_audit(
                            &path,
                            name,
                            Some(domain),
                            &args_hash,
                            "allowed",
                            "pending",
                        ) {
                            Ok(audit_id) => audit_id,
                            Err(error) => {
                                return mcp_text(
                                    id,
                                    &format!("MCP audit unavailable: {error}"),
                                    true,
                                )
                            }
                        };
                        audit = Some((path, audit_id, None));
                    }
                }
            }
            let (is_error, text) = mcp_execute_tool(app, name, &arguments);
            if let Some((path, audit_id, decision)) = audit {
                let (result_code, result_count) = crate::mcp::result_metadata(is_error, &text);
                let _ = crate::mcp::finish_audit(
                    &path,
                    &audit_id,
                    decision.as_deref(),
                    if is_error { "error" } else { "ok" },
                    result_code,
                    result_count,
                );
            }
            mcp_text(id, &text, is_error)
        }
        _ => mcp_error(id, -32601, "method not found"),
    }
}

#[tauri::command]
pub fn get_loopback_api_state(
    app: tauri::AppHandle,
    window: tauri::Window,
) -> Result<LoopbackState, String> {
    crate::require_studio(&window)?;
    Ok(state(&app))
}

#[tauri::command]
pub fn set_loopback_api(
    app: tauri::AppHandle,
    window: tauri::Window,
    enabled: bool,
    port: u16,
) -> Result<LoopbackState, String> {
    crate::require_studio(&window)?;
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
pub fn set_mcp(
    app: tauri::AppHandle,
    window: tauri::Window,
    enabled: bool,
    allow_control: bool,
) -> Result<LoopbackState, String> {
    crate::require_studio(&window)?;
    crate::settings::update(&app, |s| {
        s.mcp_enabled = Some(enabled);
        s.mcp_allow_control = Some(allow_control);
    })?;
    if !enabled {
        crate::mcp::reset_session_approvals();
    }
    Ok(state(&app))
}

#[tauri::command]
pub fn set_loopback_api_history(
    app: tauri::AppHandle,
    window: tauri::Window,
    enabled: bool,
) -> Result<LoopbackState, String> {
    crate::require_studio(&window)?;
    crate::settings::update(&app, |s| s.loopback_api_save_history = Some(enabled))?;
    Ok(state(&app))
}

#[tauri::command]
pub fn rotate_loopback_token(
    app: tauri::AppHandle,
    window: tauri::Window,
) -> Result<LoopbackState, String> {
    crate::require_studio(&window)?;
    crate::secrets::rotate_loopback_token()?;
    if running() {
        let token = crate::secrets::loopback_token().unwrap_or_default();
        let port = setting_port(&app);
        if let Err(error) = write_discovery(&app, port, &token) {
            log::warn!("loopback api: updating discovery file failed: {error}");
        }
    }
    Ok(state(&app))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_start_does_not_leave_the_old_discovery_file_behind() {
        // #722: the stale file names a port and a token; it must be gone
        // before the bind, so a failed start leaves none for the MCP bridge.
        let src = include_str!("loopback_api.rs");
        let start = src.find("pub fn start(").expect("start");
        let body = &src[start..];
        let body = &body[..body.find("\n}\n").expect("end of start")];
        let removed = body
            .find("remove_file(path)")
            .expect("stale discovery removal");
        let bound = body.find("TcpListener::bind(").expect("bind");
        let written = body.find("write_discovery(").expect("discovery write");
        assert!(removed < bound, "the stale file is removed after the bind");
        assert!(removed < written, "the stale file survives until the write");
    }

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
    fn api_models_payload_has_openai_list_shape() {
        let payload = api_models_payload(&["whisper-1".into(), "gigaam".into()]);
        assert_eq!(payload["object"], "list");
        assert_eq!(payload["data"].as_array().unwrap().len(), 2);
        assert_eq!(payload["data"][0]["id"], "whisper-1");
        assert_eq!(payload["data"][0]["object"], "model");
        assert_eq!(payload["data"][0]["owned_by"], "voicedeck");
    }

    #[test]
    fn token_compare_is_exact() {
        assert!(token_matches("abc", "abc"));
        assert!(!token_matches("abc", "abd"));
        assert!(!token_matches("", ""));
        assert!(!token_matches("abc", ""));
    }

    #[test]
    fn mcp_file_tools_need_control() {
        assert!(mcp_file_tool_requires_control("voicedeck_transcribe_file"));
        assert!(mcp_file_tool_requires_control("voicedeck_file_job"));
        assert!(!mcp_file_tool_requires_control("voicedeck_status"));
        assert!(!mcp_file_tool_requires_control("voicedeck_start_dictation"));
    }

    #[test]
    fn allow_control_grants_dictation_but_not_file_processing() {
        // #698: turning on "allow dictation control" must not hand out
        // files.trigger; a file call is approved or granted on its own.
        use crate::mcp::domain_granted;
        assert!(domain_granted("dictation.trigger", false, false, true));
        assert!(!domain_granted("files.trigger", false, false, true));
        assert!(domain_granted("files.trigger", true, false, false));
        assert!(domain_granted("files.trigger", false, true, false));
        assert!(!domain_granted("files.trigger", false, false, false));
        // #761: the same rule through the function the MCP handler calls,
        // with the settings snapshot as the only input.
        use crate::mcp::domain_granted_in;
        let mut control_only = crate::settings::Settings::default();
        control_only.mcp_allow_control = Some(true);
        assert!(domain_granted_in(
            &control_only,
            false,
            true,
            "dictation.trigger"
        ));
        assert!(!domain_granted_in(
            &control_only,
            false,
            true,
            "files.trigger"
        ));
        control_only.mcp_granted_domains = Some(vec!["files.trigger".into()]);
        assert!(domain_granted_in(
            &control_only,
            false,
            false,
            "files.trigger"
        ));
        let plain = crate::settings::Settings::default();
        assert!(!domain_granted_in(&plain, false, false, "files.trigger"));
        assert!(domain_granted_in(&plain, true, false, "files.trigger"));
        let preview = crate::mcp::approval_args_preview(
            &serde_json::json!({"path": "C:/Users/me/meeting.mp3"}),
            200,
        );
        assert_eq!(preview, r#"{"path":"C:/Users/me/meeting.mp3"}"#);
        let long =
            crate::mcp::approval_args_preview(&serde_json::json!({"path": "x".repeat(400)}), 200);
        assert_eq!(long.chars().count(), 200);
        assert!(long.ends_with('…'));
        assert_eq!(crate::mcp::approval_args_preview(&Value::Null, 200), "{}");
    }

    #[test]
    fn file_job_paths_are_parsed_strictly() {
        assert_eq!(job_id_from_path("/v1/transcriptions/12"), Some(12));
        assert_eq!(job_id_from_path("/v1/transcriptions/"), None);
        assert_eq!(job_id_from_path("/v1/transcriptions/abc"), None);
        assert_eq!(job_id_from_path("/v1/transcriptions/12/extra"), None);
        assert_eq!(job_id_from_path("/v1/transcriptions"), None);
    }

    #[test]
    fn header_lookup_is_case_insensitive() {
        let head = "POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Length: 42\r\n\r\n";
        assert_eq!(header_value(head, "content-length").as_deref(), Some("42"));
        assert_eq!(header_value(head, "Content-Type"), None);
    }

    #[test]
    fn mcp_tools_are_listed() {
        let tools = mcp_tools();
        let names: Vec<&str> = tools
            .as_array()
            .expect("tools")
            .iter()
            .filter_map(|tool| tool.get("name").and_then(|n| n.as_str()))
            .collect();
        assert!(names.contains(&"voicedeck_status"));
        assert!(names.contains(&"voicedeck_start_dictation"));
    }

    #[test]
    fn mcp_errors_use_json_rpc_codes() {
        let error = mcp_error(Value::Null, -32601, "method not found");
        assert_eq!(error["error"]["code"], -32601);
        assert_eq!(error["jsonrpc"], "2.0");
    }

    #[test]
    fn malformed_request_is_rejected() {
        assert!(parse_head("").is_none());
        assert!(parse_head("GET\r\n\r\n").is_none());
    }
}
