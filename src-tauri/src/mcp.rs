//! MCP permission policy, audit trail, approval queue and trigger URL parser
//! (#317).
//!
//! External AI clients reach the loopback MCP endpoint with the normal
//! loopback bearer token. Sensitive tools are grouped into domains; a domain
//! either has an explicit grant, needs in-app approval, or is denied. Every
//! decision is written to `mcp-audit.jsonl` before the tool runs.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::Emitter;

pub const DOMAINS: &[&str] = &[
    "dictionary.read",
    "history.read",
    "models.read",
    "dictation.trigger",
    "files.trigger",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalMode {
    Prompt,
    Session,
    Deny,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolicyDecision {
    Allow,
    NeedsApproval,
    Deny,
}

pub fn parse_approval_mode(raw: Option<&str>) -> ApprovalMode {
    match raw.map(str::trim) {
        Some("session") => ApprovalMode::Session,
        Some("deny") => ApprovalMode::Deny,
        _ => ApprovalMode::Prompt,
    }
}

/// Pure permission matrix: domain + explicit grant + approval mode + whether
/// the domain was approved for this session.
pub fn decide(
    domain: &str,
    granted: bool,
    mode: ApprovalMode,
    session_approved: bool,
) -> PolicyDecision {
    if !DOMAINS.contains(&domain) {
        return PolicyDecision::Deny;
    }
    if granted {
        return PolicyDecision::Allow;
    }
    match mode {
        ApprovalMode::Deny => PolicyDecision::Deny,
        ApprovalMode::Session if session_approved => PolicyDecision::Allow,
        _ => PolicyDecision::NeedsApproval,
    }
}

/// Whether a domain is allowed without asking. The loopback setting "allow
/// dictation control" covers dictation only: file processing needs an explicit
/// grant (always / this session) or a per-call approval (#698).
pub fn domain_granted(
    domain: &str,
    explicit_grant: bool,
    session_approved: bool,
    allow_control: bool,
) -> bool {
    explicit_grant || session_approved || (allow_control && domain == "dictation.trigger")
}

/// [`domain_granted`] from the settings snapshot a request sees: the explicit
/// grants come from the settings, the "allow dictation control" flag from the
/// caller's snapshot. The MCP handler goes through this function, so the
/// wiring of both flags is under test and not only the rule (#698, #761).
pub fn domain_granted_in(
    settings: &crate::settings::Settings,
    session_approved: bool,
    control: bool,
    domain: &str,
) -> bool {
    let explicit_grant = settings
        .mcp_granted_domains
        .as_ref()
        .is_some_and(|list| list.iter().any(|item| item == domain));
    domain_granted(domain, explicit_grant, session_approved, control)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriggerAction {
    Dictate,
    Stop,
    Cancel,
    Toggle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriggerError {
    WrongScheme,
    WrongHost,
    MissingAction,
    UnknownAction,
    ExtraParts,
    QueryNotAllowed,
}

impl std::fmt::Display for TriggerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            TriggerError::WrongScheme => "unsupported scheme",
            TriggerError::WrongHost => "trigger host must be 'trigger'",
            TriggerError::MissingAction => "missing trigger action",
            TriggerError::UnknownAction => "unknown trigger action",
            TriggerError::ExtraParts => "unexpected extra path segment",
            TriggerError::QueryNotAllowed => "query parameters are not allowed",
        };
        f.write_str(text)
    }
}

/// Parse `voicedeck://trigger/<action>` strictly; unknown or extra parts are
/// rejected with a typed error.
pub fn parse_trigger_url(raw: &str) -> Result<TriggerAction, TriggerError> {
    let raw = raw.trim();
    let (scheme, rest) = raw.split_once("://").ok_or(TriggerError::WrongScheme)?;
    if !scheme.eq_ignore_ascii_case("voicedeck") {
        return Err(TriggerError::WrongScheme);
    }
    if rest.contains('?') || rest.contains('#') {
        return Err(TriggerError::QueryNotAllowed);
    }
    let mut parts = rest.split('/');
    let host = parts.next().unwrap_or("");
    if !host.eq_ignore_ascii_case("trigger") {
        return Err(TriggerError::WrongHost);
    }
    let action = parts.next().unwrap_or("");
    if action.is_empty() {
        return Err(TriggerError::MissingAction);
    }
    if parts.any(|part| !part.is_empty()) {
        return Err(TriggerError::ExtraParts);
    }
    match action.to_ascii_lowercase().as_str() {
        "dictate" | "start" => Ok(TriggerAction::Dictate),
        "stop" => Ok(TriggerAction::Stop),
        "cancel" => Ok(TriggerAction::Cancel),
        "toggle" => Ok(TriggerAction::Toggle),
        _ => Err(TriggerError::UnknownAction),
    }
}

/// A bounded, single-line JSON preview of the tool arguments for the
/// in-app approval card (#698): the user must see which file or query a
/// call is about before answering.
pub fn approval_args_preview(arguments: &Value, max_chars: usize) -> String {
    if arguments.is_null() {
        return "{}".to_string();
    }
    let compact = serde_json::to_string(arguments).unwrap_or_default();
    if compact.chars().count() <= max_chars {
        return compact;
    }
    let mut cut: String = compact.chars().take(max_chars.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

pub fn hash_args(args: &Value) -> String {
    let encoded = serde_json::to_vec(args).unwrap_or_default();
    let digest = Sha256::digest(&encoded);
    digest[..12]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuditEntry {
    pub id: String,
    pub timestamp_ms: u64,
    pub tool: String,
    #[serde(default)]
    pub domain: Option<String>,
    pub args_hash: String,
    /// pending | allowed | needs_approval | approved | rejected | denied
    pub decision: String,
    /// pending | ok | error | denied
    pub status: String,
    /// Stable result code (ok, accepted, error, not_approved) — never free text.
    #[serde(default)]
    pub result_code: String,
    /// Number of returned items when the tool returns a list.
    #[serde(default)]
    pub result_count: u64,
    /// Result snippet written by older builds (#489). It is accepted when
    /// reading old logs but is never serialized again: the next audit write
    /// drops it from the rewritten file.
    #[serde(rename = "result", default, skip_serializing)]
    pub legacy_result: Option<String>,
}

static AUDIT_NEXT: AtomicU64 = AtomicU64::new(1);
/// Serializes the whole read-modify-write audit cycle (#490), like HISTORY_LOCK.
static AUDIT_LOCK: Mutex<()> = Mutex::new(());

pub fn audit_file(dir: &Path) -> PathBuf {
    dir.join("mcp-audit.jsonl")
}

pub fn read_audit(path: &Path) -> Vec<AuditEntry> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    raw.lines()
        .filter_map(|line| serde_json::from_str::<AuditEntry>(line).ok())
        .collect()
}

fn write_audit(path: &Path, entries: &[AuditEntry]) -> Result<(), String> {
    let mut body = String::new();
    for entry in entries {
        body.push_str(&serde_json::to_string(entry).map_err(|e| e.to_string())?);
        body.push('\n');
    }
    crate::atomic_file::write_atomic(path, body.as_bytes())?;
    crate::paths::restrict_file(path);
    Ok(())
}

/// Write the decision record before execution; returns the audit id.
pub fn begin_audit(
    path: &Path,
    tool: &str,
    domain: Option<&str>,
    args_hash: &str,
    decision: &str,
    status: &str,
) -> Result<String, String> {
    let _guard = AUDIT_LOCK
        .lock()
        .map_err(|_| "MCP audit lock poisoned".to_string())?;
    let seq = AUDIT_NEXT.fetch_add(1, Ordering::Relaxed);
    let timestamp_ms = now_ms();
    let id = format!("mcp-{timestamp_ms}-{seq}");
    let entry = AuditEntry {
        id: id.clone(),
        timestamp_ms,
        tool: tool.to_string(),
        domain: domain.map(str::to_string),
        args_hash: args_hash.to_string(),
        decision: decision.to_string(),
        status: status.to_string(),
        result_code: String::new(),
        result_count: 0,
        legacy_result: None,
    };
    let mut entries = read_audit(path);
    entries.push(entry);
    write_audit(path, &entries)?;
    Ok(id)
}

/// Update the record written before execution with safe completion metadata
/// only: a stable result code and an optional item count (#489).
pub fn finish_audit(
    path: &Path,
    id: &str,
    decision: Option<&str>,
    status: &str,
    result_code: &str,
    result_count: u64,
) -> Result<(), String> {
    let _guard = AUDIT_LOCK
        .lock()
        .map_err(|_| "MCP audit lock poisoned".to_string())?;
    let mut entries = read_audit(path);
    let Some(entry) = entries.iter_mut().find(|entry| entry.id == id) else {
        return Ok(());
    };
    if let Some(decision) = decision {
        entry.decision = decision.to_string();
    }
    entry.status = status.to_string();
    entry.result_code = result_code.chars().take(40).collect();
    entry.result_count = result_count;
    write_audit(path, &entries)
}

/// Derive metadata from a tool response without persisting any of its text
/// (#489): only a small fixed code and a list length when the JSON shape is
/// a known list.
pub fn result_metadata(is_error: bool, text: &str) -> (&'static str, u64) {
    if is_error {
        return ("error", 0);
    }
    if text == "accepted" {
        return ("accepted", 0);
    }
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return ("ok", 0);
    };
    let list_len = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_array)
            .map(|items| items.len() as u64)
    };
    let count = list_len("entries")
        .or_else(|| list_len("models"))
        .or_else(|| {
            value
                .get("custom_words")
                .map(|_| list_len("custom_words").unwrap_or(0) + list_len("snippets").unwrap_or(0))
        })
        .unwrap_or(0);
    ("ok", count)
}

static SESSION_APPROVED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
static PENDING: OnceLock<Mutex<HashMap<String, PendingApproval>>> = OnceLock::new();

struct PendingApproval {
    domain: String,
    tx: mpsc::Sender<String>,
}

pub fn approved_in_session(domain: &str) -> bool {
    SESSION_APPROVED
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .map(|set| set.contains(domain))
        .unwrap_or(false)
}

pub fn mark_session_approved(domain: &str) {
    if let Ok(mut set) = SESSION_APPROVED
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
    {
        set.insert(domain.to_string());
    }
}

pub fn reset_session_approvals() {
    if let Ok(mut set) = SESSION_APPROVED
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
    {
        set.clear();
    }
}

/// Lifetime of one in-app approval request (#491).
pub const APPROVAL_TIMEOUT_MS: u64 = 60_000;

/// Wait for an in-app approval decision. Returns true only for a non-deny
/// answer; timeout and missing UI are treated as denial.
pub fn request_approval(
    app: &tauri::AppHandle,
    tool: &str,
    domain: &str,
    args_hash: &str,
    args_preview: &str,
) -> bool {
    let seq = AUDIT_NEXT.fetch_add(1, Ordering::Relaxed);
    let id = format!("approval-{}-{seq}", now_ms());
    let (tx, rx) = mpsc::channel::<String>();
    if let Ok(mut pending) = PENDING.get_or_init(|| Mutex::new(HashMap::new())).lock() {
        pending.insert(
            id.clone(),
            PendingApproval {
                domain: domain.to_string(),
                tx,
            },
        );
    }
    let _ = app.emit(
        "mcp-approval",
        serde_json::json!({
            "id": id,
            "tool": tool,
            "domain": domain,
            "args_hash": args_hash,
            "args_preview": args_preview,
            "expires_in_ms": APPROVAL_TIMEOUT_MS,
        }),
    );
    let decision = rx
        .recv_timeout(Duration::from_millis(APPROVAL_TIMEOUT_MS))
        .unwrap_or_else(|_| "deny".into());
    if let Ok(mut pending) = PENDING.get_or_init(|| Mutex::new(HashMap::new())).lock() {
        pending.remove(&id);
    }
    decision != "deny"
}

#[tauri::command]
pub fn mcp_approval_decision(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
    decision: String,
) -> Result<bool, String> {
    crate::require_desktop(&window)?;
    let decision = decision.trim().to_ascii_lowercase();
    if !matches!(decision.as_str(), "deny" | "once" | "session" | "always") {
        return Err("invalid approval decision".into());
    }
    let pending = PENDING
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .map_err(|_| "MCP approval lock poisoned".to_string())?
        .get(&id)
        .map(|entry| (entry.domain.clone(), entry.tx.clone()));
    let Some((domain, tx)) = pending else {
        return Ok(false);
    };
    if decision == "session" {
        mark_session_approved(&domain);
    } else if decision == "always" {
        crate::settings::update(&app, |s| {
            let mut domains = s.mcp_granted_domains.clone().unwrap_or_default();
            if !domains.iter().any(|item| item == &domain) {
                domains.push(domain.clone());
            }
            s.mcp_granted_domains = Some(domains);
        })?;
    }
    let _ = tx.send(decision);
    Ok(true)
}

/// Resolve the running app's MCP endpoint from the owner-only
/// `local-api.json` discovery file the app writes after it bound its port
/// (#722). Reading the port and token from the same file means an unrelated
/// local process that grabbed the configured port first never receives the
/// bearer token: the app would have failed to bind and written no file.
fn bridge_endpoint_from_discovery(raw: &str) -> Option<(String, String)> {
    let value: Value = serde_json::from_str(raw).ok()?;
    if value.get("apiVersion").and_then(Value::as_str) != Some(crate::loopback_api::API_VERSION) {
        return None;
    }
    let base = value.get("baseUrl").and_then(Value::as_str)?;
    let token = value.get("token").and_then(Value::as_str)?;
    if !base.starts_with("http://127.0.0.1:") || token.is_empty() {
        return None;
    }
    Some((format!("{base}/mcp"), token.to_string()))
}

/// MCP stdio bridge for desktop clients: reads newline-delimited JSON-RPC
/// from stdin, forwards each line to the running app's authenticated `/mcp`
/// endpoint and prints the response. Works on Windows and Unix without a
/// separate socket transport.
pub fn run_stdio_bridge() -> Result<(), String> {
    use std::io::{BufRead, Write};
    let discovery = crate::paths::app_data_dir()
        .ok_or_else(|| "app data directory is unavailable".to_string())?
        .join("local-api.json");
    let raw = std::fs::read_to_string(&discovery).map_err(|_| {
        "VoiceDeck loopback API is not running: start VoiceDeck with the loopback API enabled"
            .to_string()
    })?;
    let (url, token) = bridge_endpoint_from_discovery(&raw).ok_or_else(|| {
        "VoiceDeck loopback API discovery file is invalid; restart VoiceDeck".to_string()
    })?;
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .max_redirects(0)
            .timeout_per_call(Some(Duration::from_secs(75)))
            .http_status_as_error(false)
            .build(),
    );
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line.map_err(|e| format!("stdin: {e}"))?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let response = agent
            .post(&url)
            .header("Content-Type", "application/json")
            .header("Authorization", &format!("Bearer {token}"))
            .send(trimmed);
        match response {
            Ok(mut resp) => {
                let status = resp.status().as_u16();
                let body = resp
                    .body_mut()
                    .with_config()
                    .limit(2 * 1024 * 1024)
                    .read_to_string()
                    .unwrap_or_default();
                if status == 200 {
                    writeln!(stdout, "{body}").map_err(|e| e.to_string())?;
                } else {
                    let id = serde_json::from_str::<Value>(trimmed)
                        .ok()
                        .and_then(|value| value.get("id").cloned())
                        .unwrap_or(Value::Null);
                    let err = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {"code": -32000, "message": format!("loopback MCP returned HTTP {status}")}
                    });
                    writeln!(stdout, "{err}").map_err(|e| e.to_string())?;
                }
            }
            Err(error) => {
                let id = serde_json::from_str::<Value>(trimmed)
                    .ok()
                    .and_then(|value| value.get("id").cloned())
                    .unwrap_or(Value::Null);
                let err = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": -32000, "message": format!("loopback API is not reachable: {error}")}
                });
                writeln!(stdout, "{err}").map_err(|e| e.to_string())?;
            }
        }
        stdout.flush().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn policy_matrix_is_pure_and_explicit() {
        assert_eq!(
            decide("history.read", true, ApprovalMode::Prompt, false),
            PolicyDecision::Allow
        );
        assert_eq!(
            decide("history.read", false, ApprovalMode::Prompt, false),
            PolicyDecision::NeedsApproval
        );
        assert_eq!(
            decide("history.read", false, ApprovalMode::Session, true),
            PolicyDecision::Allow
        );
        assert_eq!(
            decide("history.read", false, ApprovalMode::Session, false),
            PolicyDecision::NeedsApproval
        );
        assert_eq!(
            decide("history.read", false, ApprovalMode::Deny, true),
            PolicyDecision::Deny
        );
        assert_eq!(
            decide("unknown.domain", true, ApprovalMode::Prompt, true),
            PolicyDecision::Deny
        );
        assert_eq!(
            decide("dictation.trigger", true, ApprovalMode::Deny, false),
            PolicyDecision::Allow
        );
    }

    #[test]
    fn trigger_url_parser_accepts_valid_and_rejects_invalid() {
        assert_eq!(
            parse_trigger_url("voicedeck://trigger/dictate"),
            Ok(TriggerAction::Dictate)
        );
        assert_eq!(
            parse_trigger_url("voicedeck://trigger/start"),
            Ok(TriggerAction::Dictate)
        );
        assert_eq!(
            parse_trigger_url("VOICEDECK://TRIGGER/STOP"),
            Ok(TriggerAction::Stop)
        );
        assert_eq!(
            parse_trigger_url("voicedeck://trigger/toggle"),
            Ok(TriggerAction::Toggle)
        );
        assert_eq!(
            parse_trigger_url("https://trigger/dictate"),
            Err(TriggerError::WrongScheme)
        );
        assert_eq!(
            parse_trigger_url("voicedeck://other/dictate"),
            Err(TriggerError::WrongHost)
        );
        assert_eq!(
            parse_trigger_url("voicedeck://trigger/"),
            Err(TriggerError::MissingAction)
        );
        assert_eq!(
            parse_trigger_url("voicedeck://trigger/explode"),
            Err(TriggerError::UnknownAction)
        );
        assert_eq!(
            parse_trigger_url("voicedeck://trigger/dictate/extra"),
            Err(TriggerError::ExtraParts)
        );
        assert_eq!(
            parse_trigger_url("voicedeck://trigger/dictate?x=1"),
            Err(TriggerError::QueryNotAllowed)
        );
    }

    #[test]
    fn audit_writes_before_and_updates_result_in_place() {
        let dir =
            std::env::temp_dir().join(format!("vd-mcp-audit-{}-{}", std::process::id(), now_ms()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = audit_file(&dir);
        let args_hash = hash_args(&json!({"query": "alpha"}));
        assert_eq!(args_hash.len(), 24);
        let id = begin_audit(
            &path,
            "voicedeck_history_search",
            Some("history.read"),
            &args_hash,
            "needs_approval",
            "pending",
        )
        .expect("begin");
        let before = read_audit(&path);
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].decision, "needs_approval");
        assert_eq!(before[0].status, "pending");
        finish_audit(&path, &id, Some("approved"), "ok", "ok", 2).expect("finish");
        let after = read_audit(&path);
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].id, id);
        assert_eq!(after[0].decision, "approved");
        assert_eq!(after[0].status, "ok");
        assert_eq!(after[0].result_code, "ok");
        assert_eq!(after[0].result_count, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn audit_stores_no_result_text_and_sanitizes_legacy_entries_on_rewrite() {
        let dir = std::env::temp_dir().join(format!(
            "vd-mcp-audit-redact-{}-{}",
            std::process::id(),
            now_ms()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = audit_file(&dir);
        std::fs::write(
            &path,
            concat!(
                r#"{"id":"legacy","timestamp_ms":1,"tool":"voicedeck_last_transcript","args_hash":"abc","decision":"allowed","status":"ok","result":"SECRET_OLD_DICTATION"}"#,
                "\n"
            ),
        )
        .expect("legacy log");
        let legacy = read_audit(&path);
        assert_eq!(legacy.len(), 1);
        assert_eq!(
            legacy[0].legacy_result.as_deref(),
            Some("SECRET_OLD_DICTATION")
        );

        let secret_text = "SECRET_NEW_DICTATION answer with custom words";
        let arguments = json!({"query": secret_text});
        let args_hash = hash_args(&arguments);
        let id = begin_audit(
            &path,
            "voicedeck_history_search",
            Some("history.read"),
            &args_hash,
            "allowed",
            "pending",
        )
        .expect("begin");
        let tool_text = json!({"entries": [{"text": secret_text}, {"text": "second"}]}).to_string();
        let (result_code, result_count) = result_metadata(false, &tool_text);
        assert_eq!((result_code, result_count), ("ok", 2));
        finish_audit(&path, &id, None, "ok", result_code, result_count).expect("finish");

        let raw = std::fs::read_to_string(&path).expect("audit file");
        assert!(!raw.contains("SECRET_NEW_DICTATION"), "{raw}");
        assert!(!raw.contains("SECRET_OLD_DICTATION"), "{raw}");
        assert!(!raw.contains("\"result\":"), "{raw}");
        assert!(raw.contains("\"result_code\":\"ok\""));
        assert!(raw.contains("\"result_count\":2"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn result_metadata_is_derived_without_keeping_response_text() {
        assert_eq!(result_metadata(true, "path is required"), ("error", 0));
        assert_eq!(result_metadata(false, "accepted"), ("accepted", 0));
        assert_eq!(
            result_metadata(false, &json!({"entries": [1, 2, 3]}).to_string()),
            ("ok", 3)
        );
        assert_eq!(
            result_metadata(false, &json!({"models": [1, 2]}).to_string()),
            ("ok", 2)
        );
        assert_eq!(
            result_metadata(
                false,
                &json!({"custom_words": ["a", "b"], "snippets": ["c"]}).to_string()
            ),
            ("ok", 3)
        );
    }

    #[test]
    fn bridge_uses_the_discovery_file_not_a_fixed_port() {
        // #722: a plausible discovery file gives base URL and token; a wrong
        // version, a non-loopback base or a missing token is refused.
        let good =
            r#"{"apiVersion":"1","baseUrl":"http://127.0.0.1:51234","port":51234,"token":"abc"}"#;
        assert_eq!(
            super::bridge_endpoint_from_discovery(good),
            Some(("http://127.0.0.1:51234/mcp".to_string(), "abc".to_string()))
        );
        let wrong_version =
            r#"{"apiVersion":"2","baseUrl":"http://127.0.0.1:51234","token":"abc"}"#;
        assert!(super::bridge_endpoint_from_discovery(wrong_version).is_none());
        let remote = r#"{"apiVersion":"1","baseUrl":"http://example.invalid:51234","token":"abc"}"#;
        assert!(super::bridge_endpoint_from_discovery(remote).is_none());
        let no_token = r#"{"apiVersion":"1","baseUrl":"http://127.0.0.1:51234"}"#;
        assert!(super::bridge_endpoint_from_discovery(no_token).is_none());
    }

    #[test]
    fn concurrent_audits_do_not_lose_entries_or_updates() {
        use std::sync::{mpsc, Arc, Barrier};

        let dir = std::env::temp_dir().join(format!(
            "vd-mcp-audit-concurrent-{}-{}",
            std::process::id(),
            now_ms()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = audit_file(&dir);
        let base_id = begin_audit(
            &path,
            "voicedeck_history_search",
            Some("history.read"),
            &hash_args(&json!({"query": "base"})),
            "allowed",
            "pending",
        )
        .expect("base begin");

        let barrier = Arc::new(Barrier::new(8));
        let (tx, rx) = mpsc::channel::<String>();
        let mut handles = Vec::new();
        for i in 0..4 {
            let path = path.clone();
            let barrier = Arc::clone(&barrier);
            let tx = tx.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                let id = begin_audit(
                    &path,
                    "voicedeck_models",
                    Some("models.read"),
                    &hash_args(&json!({"n": i})),
                    "allowed",
                    "pending",
                )
                .expect("parallel begin");
                tx.send(id).expect("send id");
            }));
        }
        for i in 0..4 {
            let path = path.clone();
            let barrier = Arc::clone(&barrier);
            let id = base_id.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                finish_audit(&path, &id, None, "ok", "ok", i).expect("parallel finish");
            }));
        }
        for handle in handles {
            handle.join().expect("thread");
        }
        drop(tx);
        let new_ids: Vec<String> = rx.into_iter().collect();
        assert_eq!(new_ids.len(), 4);
        let entries = read_audit(&path);
        assert_eq!(entries.len(), 5, "parallel begins lost an entry");
        assert!(entries.iter().any(|entry| entry.id == base_id));
        for id in &new_ids {
            assert!(entries.iter().any(|entry| entry.id == *id));
        }

        let mut finish_handles = Vec::new();
        for (index, id) in new_ids.into_iter().enumerate() {
            let path = path.clone();
            finish_handles.push(std::thread::spawn(move || {
                finish_audit(&path, &id, None, "ok", "ok", (index + 1) as u64).expect("finish new");
            }));
        }
        for handle in finish_handles {
            handle.join().expect("finish thread");
        }
        let entries = read_audit(&path);
        assert_eq!(entries.len(), 5);
        assert!(entries
            .iter()
            .filter(|entry| entry.id != base_id)
            .all(|entry| entry.status == "ok" && entry.result_code == "ok"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
