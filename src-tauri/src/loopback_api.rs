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

fn discovery_payload(port: u16, app_version: &str, token: &str) -> Value {
    json!({
        "apiVersion": API_VERSION,
        "appVersion": app_version,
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
    })
}

fn write_discovery(
    app: &tauri::AppHandle,
    port: u16,
    token: &str,
) -> Result<std::path::PathBuf, String> {
    let path = discovery_path(app)?;
    let body = discovery_payload(port, &app.package_info().version.to_string(), token);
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

fn capabilities_payload(version: &str, active_model: Option<String>, models: Vec<String>) -> Value {
    json!({
        "api_version": API_VERSION,
        "version": version,
        "active_model": active_model,
        "models": models,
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
}

fn model_id_from_models_path(path: &str) -> Option<&str> {
    path.strip_prefix("/v1/models/")
}

fn variants_id_from_path(path: &str) -> Option<&str> {
    path.strip_prefix("/history/")
        .and_then(|rest| rest.strip_suffix("/variants"))
        .filter(|id| !id.is_empty() && !id.contains('/'))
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
        _ if method == "GET" && model_id_from_models_path(&path).is_some() => {
            let requested = model_id_from_models_path(&path).unwrap_or("");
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
            let payload = capabilities_payload(
                &app.package_info().version.to_string(),
                active,
                crate::models::api_model_ids(app),
            );
            json_response(&payload.to_string())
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
        _ if method == "GET" && variants_id_from_path(&path).is_some() => {
            let id = variants_id_from_path(&path).unwrap_or("");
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

fn mcp_file_tool_requires_control(name: &str) -> bool {
    matches!(name, "voicedeck_transcribe_file" | "voicedeck_file_job")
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
            if mcp_file_tool_requires_control(name) && !control {
                return mcp_text(
                    id,
                    "file transcription control is disabled in VoiceDeck settings",
                    true,
                );
            }
            match name {
                "voicedeck_status" => {
                    let (recording, streaming) = app
                        .state::<crate::hotkey_manager::HotkeyManager>()
                        .inner
                        .lock()
                        .map(|inner| (inner.recording, inner.streaming))
                        .unwrap_or((false, false));
                    mcp_text(
                        id,
                        &json!({
                            "version": app.package_info().version.to_string(),
                            "recording": recording,
                            "streaming": streaming,
                        })
                        .to_string(),
                        false,
                    )
                }
                "voicedeck_last_transcript" => {
                    let text = crate::history::latest_text(app).unwrap_or_default();
                    mcp_text(id, &text, false)
                }
                "voicedeck_asr_stats" => {
                    let stats = crate::asr_stats::snapshot();
                    mcp_text(
                        id,
                        &serde_json::to_string(&stats).unwrap_or_default(),
                        false,
                    )
                }
                "voicedeck_transcribe_file" => {
                    if !crate::settings::load(app)
                        .file_transcription_enabled
                        .unwrap_or(true)
                    {
                        return mcp_text(id, "file transcription is disabled in Labs", true);
                    }
                    let Some(path) = params
                        .get("arguments")
                        .and_then(|arguments| arguments.get("path"))
                        .and_then(Value::as_str)
                    else {
                        return mcp_error(id, -32602, "path is required");
                    };
                    match crate::file_queue::enqueue(app, std::path::PathBuf::from(path)) {
                        Ok(job) => {
                            mcp_text(id, &serde_json::to_string(&job).unwrap_or_default(), false)
                        }
                        Err(error) => mcp_text(id, &error, true),
                    }
                }
                "voicedeck_file_job" => {
                    let Some(job_id) = params
                        .get("arguments")
                        .and_then(|arguments| arguments.get("id"))
                        .and_then(Value::as_u64)
                    else {
                        return mcp_error(id, -32602, "id is required");
                    };
                    match crate::file_queue::get(job_id) {
                        Some(job) => {
                            mcp_text(id, &serde_json::to_string(&job).unwrap_or_default(), false)
                        }
                        None => mcp_text(id, "file job not found", true),
                    }
                }
                "voicedeck_start_dictation"
                | "voicedeck_stop_dictation"
                | "voicedeck_cancel_dictation" => {
                    if !control {
                        return mcp_text(
                            id,
                            "dictation control is disabled in VoiceDeck settings",
                            true,
                        );
                    }
                    match name {
                        "voicedeck_start_dictation" => crate::hotkey_manager::start_from_cli(app),
                        "voicedeck_stop_dictation" => crate::hotkey_manager::stop_from_cli(app),
                        _ => crate::hotkey_manager::cancel_from_cli(app),
                    }
                    mcp_text(id, "accepted", false)
                }
                _ => mcp_error(id, -32602, "unknown tool"),
            }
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

#[cfg(test)]
mod readiness_tests {
    use super::*;

    #[test]
    fn discovery_payload_is_complete_and_owner_scoped() {
        let value = discovery_payload(47893, "0.2.9", "secret-token");
        assert_eq!(value["apiVersion"], "1");
        assert_eq!(value["appVersion"], "0.2.9");
        assert_eq!(value["baseUrl"], "http://127.0.0.1:47893");
        assert_eq!(value["port"], 47893);
        assert_eq!(value["token"], "secret-token");
        let caps = value["capabilities"].as_array().unwrap();
        for cap in [
            "dictation",
            "mcp",
            "openai.transcriptions",
            "openai.models",
            "history.variants",
            "capabilities",
        ] {
            assert!(caps.iter().any(|item| item == cap), "{cap}");
        }
    }

    #[test]
    fn http_and_openai_errors_have_exact_headers_and_lengths() {
        let response = http_response(200, "OK", "text/plain; charset=utf-8", "Привет");
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(response.contains("Content-Type: text/plain; charset=utf-8\r\n"));
        assert!(response.contains("Content-Length: 12\r\n"));
        assert!(response.contains("Connection: close\r\n\r\nПривет"));
        let closed_response = closed(404, "Not Found");
        assert!(closed_response.contains("HTTP/1.1 404 Not Found\r\n"));
        assert!(closed_response.contains("Content-Length: 0\r\n"));
        let busy = openai_busy_response();
        assert!(busy.contains("HTTP/1.1 503 Service Unavailable\r\n"));
        assert!(busy.contains("Retry-After: 1\r\n"));
        let body = busy.split("\r\n\r\n").nth(1).unwrap();
        assert!(busy.contains(&format!("Content-Length: {}\r\n", body.len())));
        let error = openai_error_response(&crate::openai_api::ApiError::unauthorized());
        assert!(error.starts_with("HTTP/1.1 401 Unauthorized\r\n"));
        assert!(error.contains("invalid_api_key"));
    }

    #[test]
    fn model_object_and_request_head_edges_are_stable() {
        let object = api_model_object("gigaam");
        assert_eq!(object["id"], "gigaam");
        assert_eq!(object["object"], "model");
        assert_eq!(object["created"], 0);
        assert_eq!(object["owned_by"], "voicedeck");
        let head = "GET  /status?verbose=1 HTTP/1.1\r\nAuthorization:  Bearer tok \r\n\r\n";
        let (method, path, auth) = parse_head(head).expect("head");
        assert_eq!(method, "GET");
        assert_eq!(path, "/status?verbose=1");
        assert_eq!(auth.as_deref(), Some("Bearer tok"));
        assert!(parse_head("GET /only-path").is_some());
        assert!(parse_head("GET").is_none());
    }
}

#[cfg(test)]
mod route_contract_tests {
    use super::*;

    #[test]
    fn capabilities_payload_exposes_api_and_model_flags() {
        let value =
            capabilities_payload("0.2.9", Some("gigaam.gguf".into()), vec!["gigaam".into()]);
        assert_eq!(value["api_version"], "1");
        assert_eq!(value["version"], "0.2.9");
        assert_eq!(value["active_model"], "gigaam.gguf");
        assert_eq!(value["models"][0], "gigaam");
        assert_eq!(value["openai"]["transcriptions"], true);
        assert_eq!(value["openai"]["models"], true);
        assert_eq!(value["openai"]["prompt"], "model-dependent");
        assert_eq!(value["openai"]["temperature"], "model-dependent");
        assert_eq!(
            value["limits"]["max_audio_bytes"],
            crate::openai_api::MAX_AUDIO_FILE_BYTES
        );
        assert_eq!(
            value["limits"]["max_concurrent_connections"],
            MAX_CONCURRENT_CONNECTIONS
        );
    }

    #[test]
    fn model_and_variant_paths_are_parsed_strictly() {
        assert_eq!(
            model_id_from_models_path("/v1/models/whisper-1"),
            Some("whisper-1")
        );
        assert_eq!(model_id_from_models_path("/v1/models/"), Some(""));
        assert_eq!(model_id_from_models_path("/v1/models"), None);
        assert_eq!(model_id_from_models_path("/v1/modelsX/a"), None);
        assert_eq!(variants_id_from_path("/history/abc/variants"), Some("abc"));
        assert_eq!(variants_id_from_path("/history//variants"), None);
        assert_eq!(variants_id_from_path("/history/a/b/variants"), None);
        assert_eq!(variants_id_from_path("/history/abc/variants/extra"), None);
        assert_eq!(variants_id_from_path("/history/abc"), None);
    }
}
