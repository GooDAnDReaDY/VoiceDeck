//! Crash and feedback reports (#319): a panic writes a sanitized report to
//! the app data dir. The user previews it in Studio and decides: copy it,
//! open a prefilled GitHub issue, or delete it. Nothing is sent silently.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::Manager;

const MAX_REPORTS: usize = 20;
const MAX_BODY: usize = 16 * 1024;
const ISSUE_BODY_LIMIT: usize = 5_000;
const LOG_TAIL_BYTES: u64 = 8 * 1024;
const LOG_TAIL_CHARS: usize = 4_000;
/// Cached opt-in so the panic hook never takes the settings mutex while a
/// panic may have happened while that mutex was held.
static LOG_TAIL_ENABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn set_log_tail_enabled(enabled: bool) {
    LOG_TAIL_ENABLED.store(enabled, std::sync::atomic::Ordering::Relaxed);
}

#[derive(Serialize, Deserialize, Clone)]
pub struct StoredReport {
    pub id: String,
    pub created_at: String,
    pub version: String,
    pub message: String,
    pub body: String,
}

#[derive(Serialize, Clone)]
pub struct CrashReportInfo {
    pub id: String,
    pub created_at: String,
    pub version: String,
    pub message: String,
}

fn reports_dir(app: &tauri::AppHandle) -> Option<PathBuf> {
    let dir = app.path().app_data_dir().ok()?.join("crash");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Remove URLs completely: query strings, tokens in paths and host names are
/// not useful in a crash preview and may identify the user or a service.
fn redact_urls(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    loop {
        let next = [rest.find("http://"), rest.find("https://")]
            .into_iter()
            .flatten()
            .min();
        let Some(start) = next else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        let end = after.find(char::is_whitespace).unwrap_or(after.len());
        out.push_str("<url>");
        rest = &after[end..];
    }
    out
}

/// Remove user paths, URLs, e-mail addresses and long tokens from any text
/// that is about to leave the machine.
pub(crate) fn sanitize(text: &str) -> String {
    let mut roots: Vec<String> = ["HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|value| value.to_string_lossy().into_owned())
        .filter(|value| value.len() > 3)
        .collect();
    roots.sort_by_key(|value| std::cmp::Reverse(value.len()));
    roots.dedup();
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let mut line = line.to_string();
        for root in &roots {
            line = line.replace(root, "~");
            let slashed = root.replace('\\', "/");
            line = line.replace(&slashed, "~");
        }
        line = redact_urls(&line);
        let chars: Vec<char> = line.chars().collect();
        let mut redacted = String::with_capacity(line.len());
        let mut index = 0usize;
        while index < chars.len() {
            let ch = chars[index];
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                let start = index;
                while index < chars.len()
                    && (chars[index].is_ascii_alphanumeric()
                        || chars[index] == '-'
                        || chars[index] == '_')
                {
                    index += 1;
                }
                let run = index - start;
                let has_digit = chars[start..index].iter().any(|c| c.is_ascii_digit());
                let has_alpha = chars[start..index].iter().any(|c| c.is_ascii_alphabetic());
                if run >= 32 && has_digit && has_alpha {
                    redacted.push_str("<redacted>");
                } else {
                    redacted.extend(&chars[start..index]);
                }
                continue;
            }
            redacted.push(ch);
            index += 1;
        }
        // E-mail addresses survive the token pass (the @ and dots split the
        // runs), so they are replaced per whitespace-separated word.
        let mut mail_safe = String::new();
        for (position, part) in redacted.split(' ').enumerate() {
            if position > 0 {
                mail_safe.push(' ');
            }
            let looks_like_mail = part
                .split_once('@')
                .map(|(_, domain)| domain.contains('.'))
                .unwrap_or(false);
            if looks_like_mail {
                mail_safe.push_str("<email>");
            } else {
                mail_safe.push_str(part);
            }
        }
        out.push_str(&mail_safe);
        out.push('\n');
    }
    out
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn read_log_tail(path: &Path, max_bytes: u64) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(max_bytes)))
        .ok()?;
    let mut raw = Vec::new();
    file.read_to_end(&mut raw).ok()?;
    let text = String::from_utf8_lossy(&raw);
    let tail = text.trim_end();
    if tail.is_empty() {
        None
    } else {
        Some(tail.to_string())
    }
}

fn log_tail_from_dir(dir: &std::path::Path, enabled: bool) -> Option<String> {
    if !enabled {
        return None;
    }
    let mut sections = Vec::new();
    for name in ["voice.log", "engine-worker.log"] {
        if let Some(tail) = read_log_tail(&dir.join(name), LOG_TAIL_BYTES) {
            sections.push(format!("--- {name} ---\n{tail}"));
        }
    }
    if sections.is_empty() {
        None
    } else {
        // Keep the newest lines, not the beginning of the 8 KiB window: the
        // last lines before a panic are the useful diagnostic context.
        Some(take_last_chars(&sections.join("\n"), LOG_TAIL_CHARS))
    }
}

fn configured_log_tail(_app: &tauri::AppHandle) -> Option<String> {
    log_tail_from_dir(
        &crate::paths::logs_dir(),
        LOG_TAIL_ENABLED.load(std::sync::atomic::Ordering::Relaxed),
    )
}

fn build_body(app: &tauri::AppHandle, message: &str, location: &str) -> String {
    let mut body = String::new();
    body.push_str("VoiceDeck crash report\n");
    body.push_str(&format!(
        "version: {}\nos: {} {}\n",
        app.package_info().version,
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    body.push_str(&format!("panic: {message}\n"));
    body.push_str(&format!("location: {location}\n\n"));
    if let Some(tail) = configured_log_tail(app) {
        body.push_str("--- log tail (opt-in) ---\n");
        body.push_str(&tail);
        body.push('\n');
    } else {
        body.push_str(
            "The local log file is attached manually: it can contain paths and user text.\n",
        );
    }
    let body = sanitize(&body);
    take_chars(&body, MAX_BODY)
}

/// Truncate on a character boundary; `String::truncate` panics inside a
/// multi-byte character.
fn take_chars(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

/// Keep the last `limit` characters on a character boundary.
fn take_last_chars(text: &str, limit: usize) -> String {
    let count = text.chars().count();
    text.chars().skip(count.saturating_sub(limit)).collect()
}

fn write_report(app: &tauri::AppHandle, report: &StoredReport) {
    let Some(dir) = reports_dir(app) else {
        return;
    };
    let path = dir.join(format!("{}.json", report.id));
    if let Ok(json) = serde_json::to_vec_pretty(report) {
        let _ = crate::atomic_file::write_atomic(&path, &json);
    }
    prune_reports(&dir);
}

fn prune_reports(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(u64, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                return None;
            }
            let stamp = std::fs::metadata(&path)
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            Some((stamp, path))
        })
        .collect();
    files.sort_by_key(|(stamp, _)| *stamp);
    while files.len() > MAX_REPORTS {
        if let Some((_, path)) = files.first().cloned() {
            let _ = std::fs::remove_file(path);
            files.remove(0);
        }
    }
}

/// Install the panic hook once, early in the setup.
static PANIC_HOOK_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn install(app: &tauri::AppHandle) {
    set_log_tail_enabled(
        crate::settings::load(app)
            .crash_report_log_tail
            .unwrap_or(false),
    );
    let handle = app.clone();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // A panic raised inside the logger (or inside this hook) must not
        // re-enter the same non-reentrant mutex and freeze the thread.
        if PANIC_HOOK_ACTIVE.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let message = if let Some(text) = info.payload().downcast_ref::<&str>() {
            (*text).to_string()
        } else if let Some(text) = info.payload().downcast_ref::<String>() {
            text.clone()
        } else {
            "panic".to_string()
        };
        let location = info
            .location()
            .map(|loc| format!("{}:{}", loc.file(), loc.line()))
            .unwrap_or_else(|| "unknown".to_string());
        let id = format!(
            "{}-{}-{:08x}",
            now_ms(),
            std::process::id(),
            rand::random::<u32>()
        );
        let report = StoredReport {
            id: id.clone(),
            created_at: crate::history::now_rfc3339(),
            version: handle.package_info().version.to_string(),
            message: sanitize(&message).chars().take(300).collect(),
            body: build_body(&handle, &message, &location),
        };
        write_report(&handle, &report);
        PANIC_HOOK_ACTIVE.store(false, std::sync::atomic::Ordering::SeqCst);
        previous(info);
    }));
}

fn load(app: &tauri::AppHandle, id: &str) -> Result<StoredReport, String> {
    if !valid_id(id) {
        return Err("invalid report id".into());
    }
    let dir = reports_dir(app).ok_or("app data dir unavailable")?;
    let raw = std::fs::read(dir.join(format!("{id}.json"))).map_err(|e| e.to_string())?;
    serde_json::from_slice(&raw).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_crash_reports(app: tauri::AppHandle) -> Vec<CrashReportInfo> {
    let Some(dir) = reports_dir(&app) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut reports: Vec<CrashReportInfo> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                return None;
            }
            let raw = std::fs::read(&path).ok()?;
            let report: StoredReport = serde_json::from_slice(&raw).ok()?;
            Some(CrashReportInfo {
                id: report.id,
                created_at: report.created_at,
                version: report.version,
                message: report.message,
            })
        })
        .collect();
    reports.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    reports
}

#[tauri::command]
pub fn read_crash_report(app: tauri::AppHandle, id: String) -> Result<StoredReport, String> {
    load(&app, &id)
}

#[tauri::command]
pub fn delete_crash_report(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    if !valid_id(&id) {
        return Err("invalid report id".into());
    }
    let dir = reports_dir(&app).ok_or("app data dir unavailable")?;
    std::fs::remove_file(dir.join(format!("{id}.json"))).map_err(|e| e.to_string())
}

/// Percent-encode a URL component (RFC 3986 unreserved characters stay).
/// Percent-encode `value`, stopping at a character boundary once the encoded
/// form reaches `limit` bytes.
fn encode_limited(value: &str, limit: usize) -> String {
    let mut out = String::with_capacity(limit.min(value.len()));
    for ch in value.chars() {
        let mut raw = [0u8; 4];
        let mut piece = String::new();
        for byte in ch.encode_utf8(&mut raw).bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    piece.push(byte as char)
                }
                _ => piece.push_str(&format!("%{byte:02X}")),
            }
        }
        if out.len() + piece.len() > limit {
            break;
        }
        out.push_str(&piece);
    }
    out
}

fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(*byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn open_url(url: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        std::process::Command::new(crate::paths::file_manager())
            .arg(url)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new(crate::paths::open_handler())
            .arg(url)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new(crate::paths::open_handler())
            .arg(url)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Open a prefilled GitHub issue with the sanitized report. The user still
/// reviews and submits it in the browser.
#[tauri::command]
pub fn open_crash_report_issue(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let report = load(&app, &id)?;
    let title = format!("crash in {}", report.version);
    let mut body = take_chars(&report.body, ISSUE_BODY_LIMIT);
    body.push_str("\n\n---\nSent from the VoiceDeck crash reporter after a preview.");
    // `cmd /C start` on Windows rejects command lines over 8191 characters,
    // and non-ASCII text triples in percent-encoding: keep the body budget
    // below that limit instead of letting the issue page silently fail.
    let encoded_body = encode_limited(&body, 6_000);
    let url = format!(
        "https://github.com/GooDAnDReaDY/VoiceDeck/issues/new?title={}&body={}",
        encode(&title),
        encoded_body
    );
    open_url(&url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoded_issue_body_stops_at_the_limit() {
        let body = "я".repeat(5_000);
        let encoded = encode_limited(&body, 6_000);
        assert!(encoded.len() <= 6_000);
        assert!(!encoded.ends_with('%'));
        assert!(encoded.ends_with("%8F"));
    }

    #[test]
    fn home_paths_are_replaced() {
        let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE"));
        let Ok(home) = home else { return };
        if home.len() < 4 {
            return;
        }
        let text = format!("failed to open {home}/Music/a.wav");
        assert!(!sanitize(&text).contains(&home));
    }

    #[test]
    fn long_tokens_are_redacted() {
        let marker = concat!(
            "0123", "4567", "89ab", "cdef", "0123", "4567", "89ab", "cdef", "0123", "4567", "89ab",
            "cdef"
        );
        let sanitized = sanitize(&format!("payload {marker} used"));
        assert!(sanitized.contains("<redacted>"));
        assert!(!sanitized.contains(marker));
    }

    #[test]
    fn truncation_stays_on_a_character_boundary() {
        let text = "тест ".repeat(10);
        let clipped = take_chars(&text, 7);
        assert_eq!(clipped, "тест те");
    }

    #[test]
    fn email_addresses_are_replaced() {
        let sanitized = sanitize("mail me at user@example.com now");
        assert!(sanitized.contains("<email>"));
        assert!(!sanitized.contains("user@example.com"));
    }

    #[test]
    fn plain_words_survive() {
        let sanitized = sanitize("capture started on microphone");
        assert_eq!(sanitized.trim(), "capture started on microphone");
    }

    #[test]
    fn url_encoding_round_trips_ascii_and_utf8() {
        assert_eq!(encode("a b"), "a%20b");
        assert_eq!(encode("тест"), "%D1%82%D0%B5%D1%81%D1%82");
    }

    #[test]
    fn report_ids_are_strict() {
        assert!(valid_id("1760000000000-1234"));
        assert!(!valid_id("../etc/passwd"));
        assert!(!valid_id(""));
    }

    #[test]
    fn urls_are_redacted_from_reports() {
        let sanitized = sanitize("get https://example.com/a?token=secret failed");
        assert!(sanitized.contains("<url>"));
        assert!(!sanitized.contains("example.com"));
        assert!(!sanitized.contains("secret"));
    }

    #[test]
    fn log_tail_is_read_from_the_end_and_bounded() {
        let dir = std::env::temp_dir().join(format!("vd-crash-tail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("voice.log");
        std::fs::write(&path, "old line\n\nlatest line\n").unwrap();
        let tail = read_log_tail(&path, 16).unwrap();
        assert!(tail.contains("latest line"));
        assert!(!tail.contains("old line"));
        let clipped = take_chars(&"x".repeat(LOG_TAIL_CHARS + 10), LOG_TAIL_CHARS);
        assert_eq!(clipped.chars().count(), LOG_TAIL_CHARS);
        let newest = take_last_chars(
            &format!("old {}", "x".repeat(LOG_TAIL_CHARS)),
            LOG_TAIL_CHARS,
        );
        assert!(newest.ends_with(&"x".repeat(LOG_TAIL_CHARS - 4)));
        assert!(!newest.contains("old "));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn log_tail_is_off_by_default_and_keeps_newest_lines() {
        let dir = std::env::temp_dir().join(format!("vd-crash-tail-gate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = format!(
            "oldest\n{}\nnewest-marker\n",
            "x".repeat(LOG_TAIL_CHARS + 100)
        );
        std::fs::write(dir.join("voice.log"), log).unwrap();
        assert!(log_tail_from_dir(&dir, false).is_none());
        let tail = log_tail_from_dir(&dir, true).unwrap();
        assert!(tail.contains("newest-marker"), "newest line must survive");
        assert!(!tail.contains("oldest"), "old lines must be dropped");
        assert!(tail.chars().count() <= LOG_TAIL_CHARS);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
