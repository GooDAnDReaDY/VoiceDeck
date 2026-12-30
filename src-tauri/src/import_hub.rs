//! Import Hub (#415): bring user-owned dictionary rules, snippets and
//! history from VoiceDeck backups and generic JSON/JSONL/CSV/TXT exports of
//! other dictation apps (Wispr Flow, Superwhisper or any tool that exports
//! those lists).
//!
//! Legal note: import only your own exported data. We do not scrape closed
//! APIs or bundle third-party schemas/assets.
//!
//! Supported fields (unknown fields are skipped and reported by count):
//! - dictionary: `custom_words` / `dictionary` / `words` — strings, or
//!   `{ term | word | heard, replacement | to }` objects; CSV columns or
//!   plain lines (`heard => replacement` or a single term).
//! - snippets: `snippets` / `{ trigger, replacement }`; CSV with those headers.
//! - history: `history` / `entries` / JSONL objects with
//!   `text | transcription | content`, optional `translation`, `raw_text`,
//!   `created_at | timestamp | date`, `duration_ms`, `id | external_id`.
//!
//! Deduplication is stable by `(source, external_id)` and by
//! `(created_at, text)` for history, case-insensitive term for dictionary
//! and case-insensitive trigger for snippets. A second import of the same
//! file adds zero records.

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tauri::Emitter;

use crate::snippets::Snippet;

const MAX_IMPORT_BYTES: u64 = 32 * 1024 * 1024;
const MAX_HISTORY_TEXT_CHARS: usize = 200_000;

#[derive(Clone, Debug, Default)]
pub struct ImportedHistory {
    pub external_id: Option<String>,
    pub created_at: Option<String>,
    pub text: String,
    pub translation: Option<String>,
    pub raw_text: Option<String>,
    pub duration_ms: Option<u64>,
}

#[derive(Clone, Default)]
pub struct ParsedImport {
    pub source: String,
    pub format: String,
    pub dictionary: Vec<String>,
    pub snippets: Vec<Snippet>,
    pub history: Vec<ImportedHistory>,
    /// Physical line numbers of JSONL records that failed to parse (#514).
    pub malformed_lines: Vec<usize>,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct ImportCounts {
    pub total: usize,
    pub new: usize,
    pub duplicates: usize,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct ImportPreview {
    pub source: String,
    pub format: String,
    pub content_sha256: String,
    pub dictionary: ImportCounts,
    pub snippets: ImportCounts,
    pub history: ImportCounts,
    /// Existing History rows / WAV files that this import would evict (#504).
    pub history_evicted_entries: usize,
    pub history_evicted_audio: usize,
    /// Why History rows are skipped before content checks (#513).
    pub history_blocked_reason: Option<String>,
    /// Entries repeated inside the same file by external id/content (#513).
    pub history_repeated_rows: usize,
    /// JSONL lines that could not be parsed (#514).
    pub malformed_lines: Vec<usize>,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct ImportResult {
    pub source: String,
    pub format: String,
    pub dictionary_imported: usize,
    pub dictionary_skipped: usize,
    pub snippets_imported: usize,
    pub snippets_skipped: usize,
    pub history_imported: usize,
    pub history_skipped: usize,
    pub history_blocked_reason: Option<String>,
    pub history_repeated_rows: usize,
    pub malformed_lines: Vec<usize>,
    pub errors: Vec<String>,
}

#[derive(Default)]
pub struct ImportPlan {
    pub dictionary: Vec<String>,
    pub snippets: Vec<Snippet>,
    pub history: Vec<ImportedHistory>,
    pub dictionary_counts: ImportCounts,
    pub snippet_counts: ImportCounts,
    pub history_counts: ImportCounts,
    pub history_repeated_rows: usize,
    pub dictionary_external: Vec<(String, String)>, // (rule, external_id)
    pub history_external: Vec<(usize, String)>,     // (history index, external_id)
}

fn hash_id(source: &str, kind: &str, parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(source.as_bytes());
    hasher.update(b"|");
    hasher.update(kind.as_bytes());
    for part in parts {
        hasher.update(b"|");
        hasher.update(part.as_bytes());
    }
    let bytes = hasher.finalize();
    let digest: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}:{}", kind, &digest[..16])
}

pub fn normalize_source_hint(
    raw: Option<&str>,
    name: &str,
    content_source: Option<&str>,
) -> String {
    let label = |value: &str| -> Option<String> {
        let trimmed = value.trim().to_ascii_lowercase().replace(['_', ' '], "-");
        match trimmed.as_str() {
            "voicedeck" => Some("voicedeck".into()),
            "wispr-flow" | "wisprflow" => Some("wispr-flow".into()),
            "superwhisper" | "super-whisper" => Some("superwhisper".into()),
            "generic" => Some("generic".into()),
            _ => None,
        }
    };
    if let Some(hint) = raw.and_then(label) {
        return hint;
    }
    if let Some(source) = content_source.and_then(label) {
        return source;
    }
    let lower = name.to_ascii_lowercase();
    if lower.contains("voicedeck") {
        "voicedeck".into()
    } else if lower.contains("wispr") {
        "wispr-flow".into()
    } else if lower.contains("superwhisper") || lower.contains("super-whisper") {
        "superwhisper".into()
    } else {
        "generic".into()
    }
}

fn num_from(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Number(n) => n.as_u64().or_else(|| n.as_f64().map(|f| f.max(0.0) as u64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn text_from(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn iso_to_epoch(raw: &str) -> Option<u64> {
    // Byte-safe fixed-format ISO parser (#512): a localized string with
    // non-ASCII characters must never panic on a UTF-8 slice boundary.
    let bytes = raw.trim().as_bytes();
    if bytes.len() < 19 {
        return None;
    }
    let digits = |range: std::ops::Range<usize>| -> Option<i64> {
        let part = bytes.get(range)?;
        if !part.iter().all(|b| b.is_ascii_digit()) {
            return None;
        }
        std::str::from_utf8(part).ok()?.parse().ok()
    };
    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let year = digits(0..4)?;
    let month = digits(5..7)?;
    let day = digits(8..10)?;
    let hour = digits(11..13)?;
    let minute = digits(14..16)?;
    let second = digits(17..19)?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    if !(1..=31).contains(&day) || day > max_day || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let mut secs = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second;
    // Optional fractional seconds, then optional timezone: Z or ±HH:MM/±HHMM.
    // Anything else is malformed and must not silently become UTC (#512).
    let rest = &bytes[19..];
    let mut index = 0usize;
    if index < rest.len() && matches!(rest[index], b'.' | b',') {
        index += 1;
        let start = index;
        while index < rest.len() && rest[index].is_ascii_digit() {
            index += 1;
        }
        if index == start {
            return None;
        }
    }
    if index < rest.len() {
        match rest[index] {
            b'Z' | b'z' => {
                index += 1;
                if index != rest.len() {
                    return None;
                }
            }
            b'+' | b'-' => {
                let sign = if rest[index] == b'-' { -1 } else { 1 };
                index += 1;
                let hh_part = rest.get(index..index + 2)?;
                if !hh_part.iter().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                let hh: i64 = std::str::from_utf8(hh_part).ok()?.parse().ok()?;
                if hh > 23 {
                    return None;
                }
                index += 2;
                if index < rest.len() && rest[index] == b':' {
                    index += 1;
                }
                let mm_part = rest.get(index..index + 2)?;
                if !mm_part.iter().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                let mm: i64 = std::str::from_utf8(mm_part).ok()?.parse().ok()?;
                if mm > 59 {
                    return None;
                }
                index += 2;
                if index != rest.len() {
                    return None;
                }
                secs -= sign * (hh * 3600 + mm * 60);
            }
            _ => return None,
        }
    }
    (secs >= 0).then_some(secs as u64)
}

fn normalize_epoch_value(value: u64) -> String {
    if value > 10_000_000_000 {
        (value / 1000).to_string()
    } else {
        value.to_string()
    }
}

/// Return a canonical epoch-seconds string, or None when the value is missing
/// or unsupported. Callers use a deterministic fallback ("0") so repeated
/// imports of the same undated row keep the same dedup key (#510).
fn normalize_timestamp(raw: Option<&Value>) -> Option<String> {
    match raw? {
        Value::Number(n) => {
            let value = n
                .as_u64()
                .or_else(|| n.as_f64().filter(|f| *f >= 0.0).map(|f| f as u64))?;
            Some(normalize_epoch_value(value))
        }
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return None;
            }
            if trimmed.chars().all(|ch| ch.is_ascii_digit() || ch == '.') {
                let mut parts = trimmed.split('.');
                let int = parts.next().unwrap_or("");
                let frac = parts.next().unwrap_or("");
                if int.is_empty()
                    || parts.next().is_some()
                    || (!frac.is_empty() && !frac.chars().all(|ch| ch.is_ascii_digit()))
                    || (trimmed.contains('.') && frac.is_empty())
                {
                    return None;
                }
                let value = int.parse::<u64>().ok()?;
                return Some(normalize_epoch_value(value));
            }
            iso_to_epoch(trimmed).map(|value| value.to_string())
        }
        _ => None,
    }
}

fn now_epoch() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn dictionary_rule_from_object(obj: &serde_json::Map<String, Value>) -> Option<String> {
    let term = ["term", "word", "text", "rule", "heard", "wrong", "from"]
        .iter()
        .find_map(|key| obj.get(*key).and_then(|v| text_from(Some(v))))
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())?;
    let replacement = ["replacement", "to", "right", "correct", "suggestion"]
        .iter()
        .find_map(|key| obj.get(*key).and_then(|v| text_from(Some(v))))
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let rule = match replacement {
        Some(right) if !right.eq_ignore_ascii_case(&term) => format!("{term} => {right}"),
        _ => term,
    };
    normalize_dictionary_rule(&rule)
}

fn normalize_dictionary_rule(raw: &str) -> Option<String> {
    let rule = raw.trim();
    if rule.is_empty()
        || rule.starts_with('#')
        || rule.chars().count() > crate::dictionary::MAX_ENTRY_CHARS
        || crate::dictionary::parse_entry(rule).is_none()
    {
        return None;
    }
    Some(rule.to_string())
}

fn parse_dictionary_value(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(s) => {
            if let Some(rule) = normalize_dictionary_rule(s) {
                out.push(rule);
            }
        }
        Value::Object(obj) => {
            if let Some(rule) = dictionary_rule_from_object(obj) {
                out.push(rule);
            }
        }
        _ => {}
    }
}

fn parse_snippet_value(value: &Value, out: &mut Vec<Snippet>) {
    let snippet = match value {
        Value::Object(obj) => {
            let trigger = ["trigger", "shortcut", "from", "key"]
                .iter()
                .find_map(|key| obj.get(*key).and_then(|v| text_from(Some(v))))
                .unwrap_or_default();
            let replacement = ["replacement", "text", "to", "value", "expansion"]
                .iter()
                .find_map(|key| obj.get(*key).and_then(|v| text_from(Some(v))))
                .unwrap_or_default();
            Snippet {
                trigger: trigger.trim().to_string(),
                replacement: replacement.trim().to_string(),
            }
        }
        Value::String(s) => {
            if let Some((trigger, replacement)) = s.split_once("=>") {
                Snippet {
                    trigger: trigger.trim().to_string(),
                    replacement: replacement.trim().to_string(),
                }
            } else {
                return;
            }
        }
        _ => return,
    };
    if !snippet.trigger.is_empty()
        && snippet.trigger.chars().count() <= 120
        && !snippet.replacement.is_empty()
        && snippet.replacement.chars().count() <= 4_000
    {
        out.push(snippet);
    }
}

fn parse_history_object(obj: &serde_json::Map<String, Value>, out: &mut Vec<ImportedHistory>) {
    let text = [
        "text",
        "transcription",
        "content",
        "sanitized",
        "result",
        "cleaned",
    ]
    .iter()
    .find_map(|key| obj.get(*key).and_then(|v| text_from(Some(v))))
    .map(|value| value.trim().to_string())
    .unwrap_or_default();
    if text.is_empty() || text.chars().count() > MAX_HISTORY_TEXT_CHARS {
        return;
    }
    out.push(ImportedHistory {
        external_id: ["external_id", "id", "uuid"]
            .iter()
            .find_map(|key| obj.get(*key).and_then(|v| text_from(Some(v))))
            .map(|value| value.trim().chars().take(128).collect::<String>())
            .filter(|value| !value.is_empty()),
        created_at: normalize_timestamp(
            [
                "created_at",
                "timestamp",
                "date",
                "createdAt",
                "started_at",
                "time",
            ]
            .iter()
            .find_map(|key| obj.get(*key)),
        ),
        text,
        translation: ["translation", "translated_text"]
            .iter()
            .find_map(|key| obj.get(*key).and_then(|v| text_from(Some(v))))
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty()),
        raw_text: ["raw_text", "original_text", "raw", "original"]
            .iter()
            .find_map(|key| obj.get(*key).and_then(|v| text_from(Some(v))))
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty()),
        duration_ms: ["duration_ms", "duration"]
            .iter()
            .find_map(|key| obj.get(*key).and_then(|v| num_from(Some(v)))),
    });
}

fn history_text_present(obj: &serde_json::Map<String, Value>) -> bool {
    [
        "text",
        "transcription",
        "content",
        "sanitized",
        "result",
        "cleaned",
    ]
    .iter()
    .any(|key| {
        obj.get(*key)
            .and_then(|value| text_from(Some(value)))
            .is_some_and(|value| !value.trim().is_empty())
    })
}

/// A VoiceDeck HistoryEntry (or generic history row) has history text plus
/// history metadata; its `words`/`trigger`/`snippets` fields may be null and
/// must not turn it into a dictionary/snippet object (#509).
fn looks_like_history_entry(obj: &serde_json::Map<String, Value>) -> bool {
    if !history_text_present(obj) {
        return false;
    }
    let snippet_trigger = obj
        .get("trigger")
        .or_else(|| obj.get("shortcut"))
        .and_then(|value| text_from(Some(value)))
        .is_some_and(|value| !value.trim().is_empty());
    // A VoiceDeck HistoryEntry always has strong history metadata even when
    // `trigger` is set (e.g. a meeting export with trigger=manual) (#509).
    let strong_history_meta = [
        "created_at",
        "timestamp",
        "date",
        "createdAt",
        "started_at",
        "time",
        "duration_ms",
        "duration",
        "audio_file",
        "model",
    ]
    .iter()
    .any(|key| obj.get(*key).is_some_and(|value| !value.is_null()));
    let id_only = ["id", "external_id", "uuid"].iter().any(|key| {
        obj.get(*key)
            .and_then(|value| text_from(Some(value)))
            .is_some_and(|value| !value.trim().is_empty())
    }) && !snippet_trigger;
    strong_history_meta || id_only
}

fn dictionary_fields_present(obj: &serde_json::Map<String, Value>) -> bool {
    let has_term = ["term", "word", "heard", "wrong"].iter().any(|key| {
        obj.get(*key)
            .and_then(|v| text_from(Some(v)))
            .is_some_and(|v| !v.trim().is_empty())
    });
    let has_replacement = ["replacement", "to", "right", "correct", "suggestion"]
        .iter()
        .any(|key| {
            obj.get(*key)
                .and_then(|v| text_from(Some(v)))
                .is_some_and(|v| !v.trim().is_empty())
        });
    let has_text = ["text", "from"].iter().any(|key| {
        obj.get(*key)
            .and_then(|v| text_from(Some(v)))
            .is_some_and(|v| !v.trim().is_empty())
    });
    has_term || (has_text && has_replacement)
}

fn collect_value(
    value: &Value,
    parsed: &mut ParsedImport,
    content_source: Option<&mut Option<String>>,
) {
    match value {
        Value::Array(items) => {
            let mut content_source = content_source;
            for item in items {
                collect_value(item, parsed, content_source.as_deref_mut());
            }
        }
        Value::Object(obj) => {
            if let Some(source) = obj
                .get("source")
                .or_else(|| obj.get("app"))
                .or_else(|| obj.get("export_source"))
                .and_then(|v| text_from(Some(v)))
            {
                if let Some(slot) = content_source {
                    if slot.is_none() {
                        *slot = Some(source);
                    }
                }
            }
            let history_entry = looks_like_history_entry(obj);
            let snippet_trigger = obj
                .get("trigger")
                .or_else(|| obj.get("shortcut"))
                .and_then(|value| text_from(Some(value)))
                .is_some_and(|value| !value.trim().is_empty());
            let mut handled_wrapper = false;
            for key in ["custom_words", "dictionary", "dictionary_words", "terms"] {
                if let Some(Value::Array(items)) = obj.get(key) {
                    handled_wrapper = true;
                    for item in items {
                        parse_dictionary_value(item, &mut parsed.dictionary);
                    }
                }
            }
            // `words` is a dictionary wrapper in generic exports, but a
            // HistoryEntry carries `words` as word timings (or null) (#509).
            if !history_entry {
                if let Some(Value::Array(items)) = obj.get("words") {
                    handled_wrapper = true;
                    for item in items {
                        parse_dictionary_value(item, &mut parsed.dictionary);
                    }
                }
            }
            if !snippet_trigger || history_entry {
                for key in ["snippets", "text_expansions", "shortcuts"] {
                    if let Some(Value::Array(items)) = obj.get(key) {
                        handled_wrapper = true;
                        for item in items {
                            parse_snippet_value(item, &mut parsed.snippets);
                        }
                    }
                }
            }
            for key in [
                "history",
                "entries",
                "dictations",
                "transcriptions",
                "items",
            ] {
                if let Some(Value::Array(items)) = obj.get(key) {
                    handled_wrapper = true;
                    for item in items {
                        match item {
                            Value::Object(entry) => {
                                parse_history_object(entry, &mut parsed.history)
                            }
                            Value::String(text) if !text.trim().is_empty() => {
                                parsed.history.push(ImportedHistory {
                                    external_id: None,
                                    created_at: None,
                                    text: text.trim().to_string(),
                                    translation: None,
                                    raw_text: None,
                                    duration_ms: None,
                                });
                            }
                            _ => {}
                        }
                    }
                }
            }
            if !handled_wrapper {
                // Decide a bare object by its actual field types/content,
                // never by the mere presence of null optional fields (#509).
                if history_entry {
                    parse_history_object(obj, &mut parsed.history);
                } else if snippet_trigger {
                    parse_snippet_value(value, &mut parsed.snippets);
                } else if dictionary_fields_present(obj) {
                    parse_dictionary_value(value, &mut parsed.dictionary);
                } else if history_text_present(obj) {
                    parse_history_object(obj, &mut parsed.history);
                } else if obj.contains_key("term")
                    || obj.contains_key("word")
                    || obj.contains_key("heard")
                {
                    parse_dictionary_value(value, &mut parsed.dictionary);
                }
            }
        }
        _ => {}
    }
}

/// Streaming RFC-4180-style CSV parser (#511): handles CRLF, commas, doubled
/// quotes and newlines inside quoted fields; malformed quotes are an error.
fn parse_csv_records(content: &str) -> Result<Vec<Vec<String>>, String> {
    let mut records: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut field_quoted = false;
    let mut line = 1usize;
    let mut chars = content.chars().peekable();
    while let Some(ch) = chars.next() {
        if in_quotes {
            match ch {
                '"' => {
                    if chars.peek() == Some(&'"') {
                        field.push('"');
                        chars.next();
                    } else {
                        in_quotes = false;
                    }
                }
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    field.push('\n');
                    line += 1;
                }
                '\n' => {
                    field.push('\n');
                    line += 1;
                }
                other => field.push(other),
            }
            continue;
        }
        match ch {
            '"' => {
                if field.is_empty() && !field_quoted {
                    in_quotes = true;
                    field_quoted = true;
                } else {
                    return Err(format!("CSV line {line}: unexpected quote"));
                }
            }
            ',' => {
                row.push(std::mem::take(&mut field).trim().to_string());
                field_quoted = false;
            }
            '\r' | '\n' => {
                if ch == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                row.push(std::mem::take(&mut field).trim().to_string());
                field_quoted = false;
                if !(row.len() == 1 && row[0].is_empty()) {
                    records.push(std::mem::take(&mut row));
                } else {
                    row.clear();
                }
                line += 1;
            }
            other => {
                if field_quoted {
                    // Allow whitespace between a closing quote and delimiter.
                    if !other.is_whitespace() {
                        return Err(format!("CSV line {line}: unexpected character after quote"));
                    }
                } else {
                    field.push(other);
                }
            }
        }
    }
    if in_quotes {
        return Err(format!("CSV line {line}: unterminated quoted field"));
    }
    if !field.is_empty() || field_quoted || !row.is_empty() {
        row.push(field.trim().to_string());
        if !(row.len() == 1 && row[0].is_empty()) {
            records.push(row);
        }
    }
    Ok(records)
}

const CSV_HEADERS: &[&str] = &[
    "trigger",
    "shortcut",
    "from",
    "key",
    "replacement",
    "expansion",
    "to",
    "value",
    "text",
    "transcription",
    "content",
    "dictation",
    "cleaned",
    "result",
    "sanitized",
    "created_at",
    "timestamp",
    "date",
    "time",
    "id",
    "external_id",
    "uuid",
    "duration_ms",
    "duration",
    "term",
    "word",
    "heard",
    "wrong",
    "right",
    "correct",
    "translation",
    "translated_text",
    "raw_text",
    "original_text",
    "raw",
    "original",
];

fn looks_like_csv(content: &str) -> bool {
    let first_line = content.lines().next().unwrap_or("").trim();
    if !first_line.contains(',') {
        return false;
    }
    let Ok(records) = parse_csv_records(first_line) else {
        return false;
    };
    let Some(header) = records.first() else {
        return false;
    };
    if header.len() < 2 {
        return false;
    }
    header
        .iter()
        .filter(|cell| {
            let lower = cell.to_ascii_lowercase();
            CSV_HEADERS.contains(&lower.as_str())
        })
        .count()
        >= 2
}

fn parse_csv(content: &str, parsed: &mut ParsedImport) -> Result<(), String> {
    let records = parse_csv_records(content)?;
    if records.is_empty() {
        return Ok(());
    }
    let header: Vec<String> = records[0]
        .iter()
        .map(|cell| cell.trim().to_ascii_lowercase())
        .collect();
    let col = |names: &[&str]| -> Option<usize> {
        header
            .iter()
            .position(|cell| names.iter().any(|name| cell == name))
    };
    let trigger_col = col(&["trigger", "shortcut", "from", "key"]);
    let replacement_col = col(&["replacement", "expansion", "to", "value"]);
    let text_col = col(&[
        "text",
        "transcription",
        "content",
        "dictation",
        "cleaned",
        "result",
        "sanitized",
    ]);
    let created_col = col(&["created_at", "timestamp", "date", "time"]);
    let id_col = col(&["id", "external_id", "uuid"]);
    let duration_col = col(&["duration_ms", "duration"]);
    let translation_col = col(&["translation", "translated_text"]);
    let raw_col = col(&["raw_text", "original_text", "raw", "original"]);
    let dict_right_col = col(&["replacement", "to", "right", "correct"]);
    let dict_left_col = col(&["term", "word", "heard", "wrong", "from", "text"]);
    let has_header = trigger_col.is_some()
        || text_col.is_some()
        || col(&["term", "word", "heard", "wrong"]).is_some();
    let rows: &[Vec<String>] = if has_header {
        &records[1..]
    } else {
        &records[..]
    };
    for cells in rows {
        if let (Some(t), Some(r)) = (trigger_col, replacement_col) {
            let trigger = cells.get(t).cloned().unwrap_or_default();
            let replacement = cells.get(r).cloned().unwrap_or_default();
            parse_snippet_value(
                &Value::String(format!("{trigger} => {replacement}")),
                &mut parsed.snippets,
            );
            continue;
        }
        if let Some(t) = text_col {
            let text = cells.get(t).cloned().unwrap_or_default();
            if text.trim().is_empty() {
                continue;
            }
            let mut obj = serde_json::Map::new();
            obj.insert("text".into(), Value::String(text));
            if let Some(c) = created_col {
                if let Some(value) = cells.get(c).filter(|v| !v.is_empty()) {
                    obj.insert("created_at".into(), Value::String(value.clone()));
                }
            }
            if let Some(c) = id_col {
                if let Some(value) = cells.get(c).filter(|v| !v.is_empty()) {
                    obj.insert("external_id".into(), Value::String(value.clone()));
                }
            }
            if let Some(c) = duration_col {
                if let Some(value) = cells.get(c).and_then(|v| v.parse::<u64>().ok()) {
                    obj.insert("duration_ms".into(), Value::Number(value.into()));
                }
            }
            if let Some(c) = translation_col {
                if let Some(value) = cells.get(c).filter(|v| !v.is_empty()) {
                    obj.insert("translation".into(), Value::String(value.clone()));
                }
            }
            if let Some(c) = raw_col {
                if let Some(value) = cells.get(c).filter(|v| !v.is_empty()) {
                    obj.insert("raw_text".into(), Value::String(value.clone()));
                }
            }
            parse_history_object(&obj, &mut parsed.history);
            continue;
        }
        if let (Some(left), Some(right)) = (dict_left_col, dict_right_col) {
            let heard = cells.get(left).cloned().unwrap_or_default();
            let replacement = cells.get(right).cloned().unwrap_or_default();
            if !heard.is_empty() {
                let rule = if replacement.is_empty() {
                    heard
                } else {
                    format!("{heard} => {replacement}")
                };
                parse_dictionary_value(&Value::String(rule), &mut parsed.dictionary);
            }
            continue;
        }
        let joined = cells.join(" ");
        if let Some((left, right)) = joined.split_once("=>") {
            parse_dictionary_value(
                &Value::String(format!("{} => {}", left.trim(), right.trim())),
                &mut parsed.dictionary,
            );
        } else if let Some(first) = cells.first() {
            parse_dictionary_value(&Value::String(first.clone()), &mut parsed.dictionary);
        }
    }
    Ok(())
}

fn parse_jsonl_lines(
    content: &str,
    parsed: &mut ParsedImport,
    content_source: &mut Option<String>,
) {
    parsed.format = "jsonl".into();
    for (index, line) in content.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(line) {
            Ok(value) => collect_value(&value, parsed, Some(content_source)),
            Err(_) => parsed.malformed_lines.push(index + 1),
        }
    }
}

fn malformed_jsonl_error(lines: &[usize]) -> String {
    let list: Vec<String> = lines.iter().map(|n| n.to_string()).collect();
    format!(
        "invalid JSONL: no valid records; malformed lines: {}",
        list.join(", ")
    )
}

/// Parse an export file. Format is detected by content: JSON, JSONL, CSV or
/// plain-text dictionary lines.
pub(crate) fn parse_import(
    name: &str,
    content: &str,
    source_hint: Option<&str>,
) -> Result<ParsedImport, String> {
    let raw = content.trim_start_matches('\u{feff}');
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("the file is empty".into());
    }
    let mut parsed = ParsedImport::default();
    let mut content_source: Option<String> = None;
    let lower_name = name.to_ascii_lowercase();
    let jsonl_ext = lower_name.ends_with(".jsonl") || lower_name.ends_with(".ndjson");
    let has_json_lines = raw.lines().any(|line| line.trim_start().starts_with('{'));
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            // A JSONL file starts with `{` too: if the whole document fails
            // to parse as one value the fallback below parses line by line.
            collect_value(&value, &mut parsed, Some(&mut content_source));
            parsed.format = "json".into();
        } else {
            parse_jsonl_lines(raw, &mut parsed, &mut content_source);
            if parsed.history.is_empty()
                && parsed.dictionary.is_empty()
                && parsed.snippets.is_empty()
                && !parsed.malformed_lines.is_empty()
            {
                return Err(malformed_jsonl_error(&parsed.malformed_lines));
            }
        }
    } else if jsonl_ext {
        // #514: the .jsonl extension wins over content sniffing. A broken
        // first line that happens to look like a CSV header must stay a
        // malformed JSONL line, not switch the whole file to CSV.
        parse_jsonl_lines(raw, &mut parsed, &mut content_source);
        if parsed.history.is_empty()
            && parsed.dictionary.is_empty()
            && parsed.snippets.is_empty()
            && !parsed.malformed_lines.is_empty()
        {
            return Err(malformed_jsonl_error(&parsed.malformed_lines));
        }
    } else if lower_name.ends_with(".csv")
        || (!lower_name.ends_with(".txt") && looks_like_csv(trimmed))
    {
        // #511: an explicitly chosen TXT is plain text; "Text, date" at the
        // start is punctuation, not a CSV header.
        parse_csv(raw, &mut parsed)?;
        parsed.format = "csv".into();
    } else if has_json_lines {
        // A .txt/mixed file with JSON lines inside but a broken leading line
        // still parses as JSONL and reports the malformed physical line.
        parse_jsonl_lines(raw, &mut parsed, &mut content_source);
        if parsed.history.is_empty()
            && parsed.dictionary.is_empty()
            && parsed.snippets.is_empty()
            && !parsed.malformed_lines.is_empty()
        {
            return Err(malformed_jsonl_error(&parsed.malformed_lines));
        }
    } else {
        for line in raw.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            parse_dictionary_value(&Value::String(line.to_string()), &mut parsed.dictionary);
        }
        parsed.format = "txt".into();
    }
    parsed.source = normalize_source_hint(source_hint, name, content_source.as_deref());
    // Normalize snippet duplicates inside the file (case-insensitive trigger).
    let mut seen_snippets = std::collections::HashSet::new();
    parsed
        .snippets
        .retain(|snippet| seen_snippets.insert(snippet.trigger.to_lowercase()));
    let mut seen_terms = std::collections::HashSet::new();
    parsed
        .dictionary
        .retain(|rule| seen_terms.insert(rule.to_lowercase()));
    // History rows are intentionally NOT deduplicated here: plan_import must
    // count repeated rows in `total`/`duplicates` for preview parity (#513).
    Ok(parsed)
}

fn external_id_for(source: &str, kind: &str, parts: &[&str]) -> String {
    hash_id(source, kind, parts)
}

/// Build the import plan against the current settings and existing history
/// provenance keys. Used by both preview and apply so their counts match.
pub(crate) fn plan_import(
    parsed: &ParsedImport,
    settings: &crate::settings::Settings,
    existing_ids: &std::collections::HashSet<(String, String)>,
    existing_content: &std::collections::HashSet<(String, String)>,
) -> ImportPlan {
    let source = parsed.source.as_str();
    let mut plan = ImportPlan::default();
    let mut words: Vec<String> = settings.custom_words.clone().unwrap_or_default();
    let max_words = 2000usize;
    plan.dictionary_counts.total = parsed.dictionary.len();
    for rule in &parsed.dictionary {
        let lower = rule.to_lowercase();
        let exists = words
            .iter()
            .any(|word| word.to_lowercase() == lower || word.to_lowercase() == rule.to_lowercase());
        if exists || words.len() >= max_words {
            plan.dictionary_counts.duplicates += 1;
            continue;
        }
        let external_id = external_id_for(source, "dict", &[rule]);
        if existing_ids.contains(&(source.to_string(), external_id.clone())) {
            plan.dictionary_counts.duplicates += 1;
            continue;
        }
        words.push(rule.clone());
        plan.dictionary.push(rule.clone());
        plan.dictionary_external.push((rule.clone(), external_id));
        plan.dictionary_counts.new += 1;
    }

    let mut triggers: std::collections::HashSet<String> = settings
        .snippets
        .clone()
        .unwrap_or_default()
        .into_iter()
        .map(|snippet| snippet.trigger.to_lowercase())
        .collect();
    let existing_snippets = settings.snippets.clone().unwrap_or_default().len();
    plan.snippet_counts.total = parsed.snippets.len();
    for snippet in &parsed.snippets {
        let trigger_lower = snippet.trigger.to_lowercase();
        if triggers.contains(&trigger_lower) || existing_snippets + plan.snippets.len() >= 500 {
            plan.snippet_counts.duplicates += 1;
            continue;
        }
        triggers.insert(trigger_lower);
        plan.snippets.push(snippet.clone());
        plan.snippet_counts.new += 1;
    }

    plan.history_counts.total = parsed.history.len();
    if !settings.save_history_enabled() {
        // #513: history saving is disabled, so preview must not promise rows
        // that apply will inevitably skip. Every row is reported skipped.
        plan.history_counts.duplicates = parsed.history.len();
        return plan;
    }
    let mut seen_ids = existing_ids.clone();
    let mut seen_content = existing_content.clone();
    for (index, entry) in parsed.history.iter().enumerate() {
        // #510: missing/unsupported dates use a deterministic "0" so a
        // repeated import of the same undated row keeps the same dedup key.
        let created_at = entry.created_at.clone().unwrap_or_else(|| "0".to_string());
        let external_id = entry
            .external_id
            .clone()
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| external_id_for(source, "history", &[&created_at, &entry.text]));
        let id_key = (source.to_string(), external_id.clone());
        let content_key = (created_at.clone(), entry.text.clone());
        if seen_ids.contains(&id_key) || seen_content.contains(&content_key) {
            plan.history_counts.duplicates += 1;
            if !existing_ids.contains(&id_key) && !existing_content.contains(&content_key) {
                plan.history_repeated_rows += 1;
            }
            continue;
        }
        seen_ids.insert(id_key);
        seen_content.insert(content_key);
        let mut normalized = entry.clone();
        normalized.created_at = Some(created_at);
        normalized.external_id = Some(external_id);
        plan.history.push(normalized);
        plan.history_external.push((
            index,
            plan.history
                .last()
                .unwrap()
                .external_id
                .clone()
                .unwrap_or_default(),
        ));
        plan.history_counts.new += 1;
    }
    plan
}

fn apply_history_storage_plan(
    plan: &mut ImportPlan,
    storage: &crate::history::ImportStoragePlan,
) -> (usize, usize) {
    let mut kept = Vec::new();
    let mut kept_external = Vec::new();
    let mut dropped = 0usize;
    for (index, entry) in plan.history.drain(..).enumerate() {
        if storage.keep.get(index).copied().unwrap_or(true) {
            if let Some((_, external)) = plan
                .history_external
                .iter()
                .find(|(stored_index, _)| *stored_index == index)
            {
                kept_external.push(
                    entry
                        .external_id
                        .clone()
                        .unwrap_or_else(|| external.clone()),
                );
            }
            kept.push(entry);
        } else {
            dropped += 1;
        }
    }
    plan.history = kept;
    plan.history_external = kept_external.into_iter().enumerate().collect();
    plan.history_counts.new = plan.history.len();
    plan.history_counts.duplicates += dropped;
    (storage.evicted_entries, storage.evicted_audio)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn import_fingerprint(
    bytes: &[u8],
    source_hint: Option<&str>,
    name: &str,
    source: &str,
    format: &str,
    storage_state: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.update(b"\0");
    hasher.update(
        source_hint
            .unwrap_or("auto")
            .trim()
            .to_ascii_lowercase()
            .as_bytes(),
    );
    hasher.update(b"\0");
    hasher.update(name.as_bytes());
    hasher.update(b"\0");
    hasher.update(source.as_bytes());
    hasher.update(b"\0");
    hasher.update(format.as_bytes());
    hasher.update(b"\0");
    hasher.update(storage_state.as_bytes());
    let digest: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    digest
}

/// Bind apply to the exact content, format/options and history state the
/// user confirmed in preview (#504, #506).
#[allow(clippy::too_many_arguments)]
pub(crate) fn verify_import_preview(
    expected: &str,
    bytes: &[u8],
    source_hint: Option<&str>,
    name: &str,
    source: &str,
    format: &str,
    storage_state: &str,
) -> Result<(), String> {
    if expected.trim().is_empty() {
        return Err("preview confirmation is required; run preview first".into());
    }
    if !import_fingerprint(bytes, source_hint, name, source, format, storage_state)
        .eq_ignore_ascii_case(expected.trim())
    {
        return Err(
            "file, import options or history changed since preview; run preview again".into(),
        );
    }
    Ok(())
}

fn read_limited(path: &str) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("cannot open file: {e}"))?;
    if meta.len() > MAX_IMPORT_BYTES {
        return Err(format!(
            "file is too large ({} MB; limit {} MB)",
            meta.len() / (1024 * 1024),
            MAX_IMPORT_BYTES / (1024 * 1024)
        ));
    }
    std::fs::read(path).map_err(|e| format!("cannot read file: {e}"))
}

fn bytes_to_text(bytes: &[u8]) -> Result<String, String> {
    String::from_utf8(bytes.to_vec()).map_err(|_| "file is not valid UTF-8 text".to_string())
}

fn existing_history_sets(
    app: &tauri::AppHandle,
    parsed: &ParsedImport,
) -> (crate::history::ImportKeySet, crate::history::ImportKeySet) {
    let _ = parsed;
    crate::history::import_existing_keys(app)
}

#[tauri::command(rename_all = "snake_case")]
pub fn import_hub_preview(
    app: tauri::AppHandle,
    window: tauri::Window,
    path: String,
    source_hint: Option<String>,
) -> Result<ImportPreview, String> {
    crate::require_studio(&window)?;
    let bytes = read_limited(&path)?;
    let content = bytes_to_text(&bytes)?;
    let name = std::path::Path::new(&path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("import");
    let parsed = parse_import(name, &content, source_hint.as_deref())?;
    let settings = crate::settings::load(&app);
    let (ids, content_keys) = existing_history_sets(&app, &parsed);
    let mut plan = plan_import(&parsed, &settings, &ids, &content_keys);
    let created: Vec<String> = plan
        .history
        .iter()
        .map(|entry| entry.created_at.clone().unwrap_or_default())
        .collect();
    let (storage, storage_state) = crate::history::prepare_import_storage(&app, &created);
    let (history_evicted_entries, history_evicted_audio) =
        apply_history_storage_plan(&mut plan, &storage);
    let history_blocked_reason = (!settings.save_history_enabled() && !parsed.history.is_empty())
        .then(|| "save_history_disabled".to_string());
    Ok(ImportPreview {
        source: parsed.source.clone(),
        format: parsed.format.clone(),
        content_sha256: import_fingerprint(
            &bytes,
            source_hint.as_deref(),
            name,
            &parsed.source,
            &parsed.format,
            &storage_state,
        ),
        dictionary: plan.dictionary_counts,
        snippets: plan.snippet_counts,
        history: plan.history_counts,
        history_evicted_entries,
        history_evicted_audio,
        history_blocked_reason,
        history_repeated_rows: plan.history_repeated_rows,
        malformed_lines: parsed.malformed_lines.clone(),
    })
}

#[tauri::command(rename_all = "snake_case")]
pub fn import_hub_apply(
    app: tauri::AppHandle,
    window: tauri::Window,
    path: String,
    source_hint: Option<String>,
    expected_sha256: String,
) -> Result<ImportResult, String> {
    crate::require_studio(&window)?;
    let bytes = read_limited(&path)?;
    let content = bytes_to_text(&bytes)?;
    let name = std::path::Path::new(&path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("import");
    let parsed = parse_import(name, &content, source_hint.as_deref())?;
    let settings = crate::settings::load(&app);
    let (ids, content_keys) = existing_history_sets(&app, &parsed);
    let mut plan = plan_import(&parsed, &settings, &ids, &content_keys);
    let created: Vec<String> = plan
        .history
        .iter()
        .map(|entry| entry.created_at.clone().unwrap_or_default())
        .collect();
    let (storage, storage_state) = crate::history::prepare_import_storage(&app, &created);
    verify_import_preview(
        &expected_sha256,
        &bytes,
        source_hint.as_deref(),
        name,
        &parsed.source,
        &parsed.format,
        &storage_state,
    )?;
    let _ = apply_history_storage_plan(&mut plan, &storage);
    let history_blocked_reason = (!settings.save_history_enabled() && !parsed.history.is_empty())
        .then(|| "save_history_disabled".to_string());
    let mut result = ImportResult {
        source: parsed.source.clone(),
        format: parsed.format.clone(),
        dictionary_skipped: plan.dictionary_counts.duplicates,
        snippets_skipped: plan.snippet_counts.duplicates,
        history_skipped: plan.history_counts.duplicates,
        history_blocked_reason,
        history_repeated_rows: plan.history_repeated_rows,
        malformed_lines: parsed.malformed_lines.clone(),
        ..Default::default()
    };

    // Each importer is isolated: one failure does not block the others.
    if !plan.dictionary.is_empty() || plan.dictionary_counts.duplicates > 0 {
        let rules = plan.dictionary.clone();
        let externals = plan.dictionary_external.clone();
        let update = crate::settings::update(&app, |s| {
            let words = s.custom_words.get_or_insert_with(Vec::new);
            let meta = s.custom_word_meta.get_or_insert_with(Default::default);
            for (rule, _external) in &externals {
                let lower = rule.to_lowercase();
                if words.iter().any(|word| word.to_lowercase() == lower) {
                    continue;
                }
                words.push(rule.clone());
                meta.insert(
                    rule.clone(),
                    crate::settings::WordMeta {
                        source: crate::settings::WordSource::Import,
                        ..Default::default()
                    },
                );
            }
        });
        match update {
            Ok(()) => result.dictionary_imported = rules.len(),
            Err(error) => result.errors.push(format!("dictionary: {error}")),
        }
    }
    if !plan.snippets.is_empty() {
        let snippets = plan.snippets.clone();
        let update = crate::settings::update(&app, |s| {
            let list = s.snippets.get_or_insert_with(Vec::new);
            for snippet in &snippets {
                if list
                    .iter()
                    .any(|existing| existing.trigger.eq_ignore_ascii_case(&snippet.trigger))
                {
                    continue;
                }
                list.push(snippet.clone());
            }
        });
        match update {
            Ok(()) => result.snippets_imported = snippets.len(),
            Err(error) => result.errors.push(format!("snippets: {error}")),
        }
    }
    if !plan.history.is_empty() {
        let source = parsed.source.clone();
        let inputs: Vec<crate::history::ImportedHistoryInput> = plan
            .history
            .iter()
            .map(|entry| crate::history::ImportedHistoryInput {
                external_id: entry.external_id.clone().unwrap_or_default(),
                created_at: entry
                    .created_at
                    .clone()
                    .unwrap_or_else(|| now_epoch().to_string()),
                text: entry.text.clone(),
                translation: entry.translation.clone(),
                raw_text: entry.raw_text.clone(),
                duration_ms: entry.duration_ms.unwrap_or(0),
            })
            .collect();
        match crate::history::record_imported(&app, &source, &inputs, &storage) {
            Ok((imported, skipped)) => {
                result.history_imported = imported;
                result.history_skipped += skipped;
                if imported > 0 {
                    let _ = app.emit("history-updated", ());
                }
            }
            Err(error) => result.errors.push(format!("history: {error}")),
        }
    }
    let _ = app.emit("settings-changed", ());
    log::info!(
        "import hub: source={} format={} dict={}/{} snippets={}/{} history={}/{}",
        result.source,
        result.format,
        result.dictionary_imported,
        plan.dictionary_counts.total,
        result.snippets_imported,
        plan.snippet_counts.total,
        result.history_imported,
        plan.history_counts.total
    );
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_bundle_with_all_sections_parses() {
        let raw = r#"{
            "source": "wispr-flow",
            "dictionary": [
                {"heard": "кубер", "replacement": "Kubernetes"},
                "ЭЛМ => LLM",
                " plain-term "
            ],
            "snippets": [
                {"trigger": "sig", "replacement": "Best regards,\nAlex"},
                "addr => 123 Main St"
            ],
            "history": [
                {"id": "h1", "text": "Hello world", "created_at": "2026-12-28T10:00:00Z", "duration_ms": 4200},
                {"external_id": "h2", "transcription": "Second", "date": 1767000000, "translation": "Второй"}
            ]
        }"#;
        let parsed = parse_import("wispr-export.json", raw, None).unwrap();
        assert_eq!(parsed.source, "wispr-flow");
        assert_eq!(parsed.format, "json");
        assert_eq!(parsed.dictionary.len(), 3);
        assert!(parsed.dictionary.iter().any(|r| r.contains("=>")));
        assert_eq!(parsed.snippets.len(), 2);
        assert_eq!(parsed.history.len(), 2);
        assert_eq!(parsed.history[0].external_id.as_deref(), Some("h1"));
        assert_eq!(parsed.history[0].duration_ms, Some(4200));
        assert!(parsed.history[1].translation.as_deref() == Some("Второй"));
    }

    #[test]
    fn csv_and_jsonl_and_txt_parse() {
        let csv = "heard,replacement\nкубер,Kubernetes\nдокер,Docker\n";
        let parsed = parse_import("dict.csv", csv, Some("generic")).unwrap();
        assert_eq!(parsed.format, "csv");
        assert_eq!(parsed.dictionary.len(), 2);

        let jsonl =
            "{\"text\":\"one\",\"created_at\":\"1767000000\"}\n{\"text\":\"two\",\"id\":\"x2\"}\n";
        let parsed = parse_import("history.jsonl", jsonl, None).unwrap();
        assert_eq!(parsed.format, "jsonl");
        assert_eq!(parsed.history.len(), 2);

        let txt = "# comment\nслово\nкубер => Kubernetes\n";
        let parsed = parse_import("words.txt", txt, None).unwrap();
        assert_eq!(parsed.format, "txt");
        assert_eq!(parsed.dictionary.len(), 2);
    }

    #[test]
    fn preview_counts_match_apply_plan_and_second_run_is_idempotent() {
        let raw = r#"{"dictionary":["слово"],"snippets":[{"trigger":"sig","replacement":"Best"}],"history":[{"id":"h1","text":"Hello","created_at":"1767000000"}]}"#;
        let parsed = parse_import("export.json", raw, Some("unique-source")).unwrap();
        let settings = crate::settings::Settings::default();
        let ids = std::collections::HashSet::new();
        let content = std::collections::HashSet::new();
        let first = plan_import(&parsed, &settings, &ids, &content);
        assert_eq!(first.dictionary_counts.new, 1);
        assert_eq!(first.snippet_counts.new, 1);
        assert_eq!(first.history_counts.new, 1);
        // Simulate applying the plan to settings and history provenance.
        let mut after = settings.clone();
        after.custom_words = Some(first.dictionary.clone());
        after.snippets = Some(first.snippets.clone());
        let mut ids2 = ids.clone();
        let mut content2 = content.clone();
        for (_, external) in &first.dictionary_external {
            ids2.insert(("unique-source".into(), external.clone()));
        }
        for (_, external) in &first.history_external {
            ids2.insert(("unique-source".into(), external.clone()));
        }
        for entry in &first.history {
            content2.insert((
                entry.created_at.clone().unwrap_or_default(),
                entry.text.clone(),
            ));
        }
        let second = plan_import(&parsed, &after, &ids2, &content2);
        assert_eq!(second.dictionary_counts.new, 0);
        assert_eq!(second.dictionary_counts.duplicates, 1);
        assert_eq!(second.snippet_counts.new, 0);
        assert_eq!(second.history_counts.new, 0);
        assert_eq!(second.history_counts.duplicates, 1);
        // Preview counts equal imported + skipped for each importer.
        for counts in [
            &first.dictionary_counts,
            &first.snippet_counts,
            &first.history_counts,
        ] {
            assert_eq!(counts.new + counts.duplicates, counts.total);
        }
    }

    #[test]
    fn iso_timestamps_convert_to_epoch_seconds() {
        assert_eq!(iso_to_epoch("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(iso_to_epoch("2026-12-28T10:00:00+03:00"), Some(1798441200));
    }
    #[test]
    fn preview_fingerprint_binds_content_options_format_and_history() {
        let bytes = b"{\"dictionary\":[\"a\"]}";
        let hash = import_fingerprint(
            bytes,
            Some("generic"),
            "a.json",
            "generic",
            "json",
            "history-1",
        );
        assert!(verify_import_preview(
            &hash,
            bytes,
            Some("generic"),
            "a.json",
            "generic",
            "json",
            "history-1"
        )
        .is_ok());
        // Same path but content changed after preview -> rejected.
        assert!(verify_import_preview(
            &hash,
            b"{\"dictionary\":[\"b\"]}",
            Some("generic"),
            "a.json",
            "generic",
            "json",
            "history-1"
        )
        .is_err());
        // Option (source) changed after preview -> rejected.
        assert!(verify_import_preview(
            &hash,
            bytes,
            Some("wispr-flow"),
            "a.json",
            "generic",
            "json",
            "history-1"
        )
        .is_err());
        // Same bytes confirmed as TXT but applied as CSV -> rejected (#506).
        assert!(verify_import_preview(
            &hash,
            bytes,
            Some("generic"),
            "a.csv",
            "generic",
            "csv",
            "history-1"
        )
        .is_err());
        // History changed (new dictation/import) -> rejected (#504).
        assert!(verify_import_preview(
            &hash,
            bytes,
            Some("generic"),
            "a.json",
            "generic",
            "json",
            "history-2"
        )
        .is_err());
        // Missing confirmation -> rejected.
        assert!(verify_import_preview(
            "",
            bytes,
            Some("generic"),
            "a.json",
            "generic",
            "json",
            "history-1"
        )
        .is_err());
    }
    #[test]
    fn native_voicedeck_history_export_json_imports_and_dedups() {
        // Mirrors History -> Export -> JSON: an array of HistoryEntry rows
        // with optional null `words`/`trigger` fields (#509).
        let raw = r#"[
          {
            "id": "vd-export-1",
            "created_at": "1798441200",
            "duration_ms": 1200,
            "source": "mic",
            "trigger": null,
            "model": "gigaam",
            "text": "Hello from native export",
            "audio_file": "x.wav",
            "words": null,
            "translation": null,
            "raw_text": null,
            "import_source": null,
            "external_id": null
          }
        ]"#;
        let parsed = parse_import("voicedeck-history.json", raw, Some("voicedeck")).unwrap();
        assert_eq!(parsed.format, "json");
        assert!(parsed.dictionary.is_empty());
        assert!(parsed.snippets.is_empty());
        assert_eq!(parsed.history.len(), 1);
        assert_eq!(parsed.history[0].text, "Hello from native export");
        assert_eq!(parsed.history[0].created_at.as_deref(), Some("1798441200"));
        assert_eq!(
            parsed.history[0].external_id.as_deref(),
            Some("vd-export-1")
        );
        let settings = crate::settings::Settings::default();
        let ids = std::collections::HashSet::new();
        let content = std::collections::HashSet::new();
        let first = plan_import(&parsed, &settings, &ids, &content);
        assert_eq!(first.history_counts.new, 1);
        let mut ids2 = ids.clone();
        let mut content2 = content.clone();
        for entry in &first.history {
            ids2.insert((
                parsed.source.clone(),
                entry.external_id.clone().unwrap_or_default(),
            ));
            content2.insert((
                entry.created_at.clone().unwrap_or_default(),
                entry.text.clone(),
            ));
        }
        let second = plan_import(&parsed, &settings, &ids2, &content2);
        assert_eq!(second.history_counts.new, 0);
        assert_eq!(second.history_counts.duplicates, 1);
    }

    #[test]
    fn undated_row_keeps_stable_dedup_key_across_runs() {
        let raw = "{\"text\":\"row without date or id\"}\n";
        let parsed_a = parse_import("rows.jsonl", raw, Some("generic")).unwrap();
        assert_eq!(parsed_a.history.len(), 1);
        assert_eq!(parsed_a.history[0].created_at, None);
        let settings = crate::settings::Settings::default();
        let ids = std::collections::HashSet::new();
        let content = std::collections::HashSet::new();
        let first = plan_import(&parsed_a, &settings, &ids, &content);
        assert_eq!(first.history_counts.new, 1);
        let entry = &first.history[0];
        assert_eq!(entry.created_at.as_deref(), Some("0"));
        // Re-parse/re-plan at another moment: the key must be identical.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let parsed_b = parse_import("rows.jsonl", raw, Some("generic")).unwrap();
        let mut ids2 = ids.clone();
        let mut content2 = content.clone();
        ids2.insert((
            parsed_a.source.clone(),
            entry.external_id.clone().unwrap_or_default(),
        ));
        content2.insert((
            entry.created_at.clone().unwrap_or_default(),
            entry.text.clone(),
        ));
        let second = plan_import(&parsed_b, &settings, &ids2, &content2);
        assert_eq!(second.history_counts.new, 0);
        assert_eq!(second.history_counts.duplicates, 1);
    }

    #[test]
    fn csv_multiline_quotes_fields_and_txt_punctuation() {
        let csv = "text,created_at,translation,raw_text\r\n\"first line\r\nsecond line, with comma and \"\"quote\"\"\",1767000000,\"Перевод\",\"raw, text\"\r\n";
        let parsed = parse_import("history.csv", csv, Some("generic")).unwrap();
        assert_eq!(parsed.format, "csv");
        assert_eq!(parsed.history.len(), 1);
        let row = &parsed.history[0];
        assert!(row
            .text
            .contains("first line\nsecond line, with comma and \"quote\""));
        assert_eq!(row.created_at.as_deref(), Some("1767000000"));
        assert_eq!(row.translation.as_deref(), Some("Перевод"));
        assert_eq!(row.raw_text.as_deref(), Some("raw, text"));

        // A comma in plain TXT is punctuation, not a CSV delimiter (#511).
        let txt = parse_import("places.txt", "Dallas, Texas\n", Some("generic")).unwrap();
        assert_eq!(txt.format, "txt");
        assert_eq!(txt.dictionary, vec!["Dallas, Texas".to_string()]);

        // Unterminated quote is a real error, not silent corruption.
        assert!(parse_import("bad.csv", "text\n\"unterminated", Some("generic")).is_err());
    }

    #[test]
    fn timestamps_normalize_numbers_and_strings_and_never_panic() {
        let numeric_ms = serde_json::json!(1767000000000u64);
        let string_ms = serde_json::json!("1767000000000");
        assert_eq!(
            normalize_timestamp(Some(&numeric_ms)).as_deref(),
            Some("1767000000")
        );
        assert_eq!(
            normalize_timestamp(Some(&string_ms)).as_deref(),
            Some("1767000000")
        );
        let compact = iso_to_epoch("2026-12-28T10:00:00-0530");
        let colon = iso_to_epoch("2026-12-28T10:00:00-05:30");
        assert_eq!(compact, colon);
        // Non-ASCII localized dates must return None, never slice-panic.
        let localized = serde_json::json!("2026年12月28日 10:00:00");
        assert_eq!(normalize_timestamp(Some(&localized)), None);
        // CSV, JSON and JSONL with the same date yield the same canonical value.
        let json = parse_import(
            "a.json",
            r#"{"history":[{"text":"x","created_at":"1767000000000"}]}"#,
            Some("generic"),
        )
        .unwrap();
        let jsonl = parse_import(
            "a.jsonl",
            "{\"text\":\"x\",\"created_at\":1767000000000}\n",
            Some("generic"),
        )
        .unwrap();
        let csv = parse_import(
            "a.csv",
            "text,created_at\nx,1767000000000\n",
            Some("generic"),
        )
        .unwrap();
        assert_eq!(json.history[0].created_at, jsonl.history[0].created_at);
        assert_eq!(json.history[0].created_at, csv.history[0].created_at);
        assert_eq!(json.history[0].created_at.as_deref(), Some("1767000000"));
    }

    #[test]
    fn preview_and_apply_plan_agree_for_duplicate_ids_and_disabled_history() {
        let raw = "{\"id\":\"same-id\",\"text\":\"first\",\"created_at\":\"1767000000\"}\n{\"id\":\"same-id\",\"text\":\"second\",\"created_at\":\"1767000001\"}\n";
        let parsed = parse_import("dups.jsonl", raw, Some("generic")).unwrap();
        let settings = crate::settings::Settings::default();
        let ids = std::collections::HashSet::new();
        let content = std::collections::HashSet::new();
        let plan = plan_import(&parsed, &settings, &ids, &content);
        assert_eq!(plan.history_counts.total, 2);
        assert_eq!(plan.history_counts.new, 1);
        assert_eq!(plan.history_counts.duplicates, 1);
        assert_eq!(plan.history_repeated_rows, 1);
        assert_eq!(plan.history.len(), 1);

        let mut no_history = settings.clone();
        no_history.save_history = Some(false);
        let disabled = plan_import(&parsed, &no_history, &ids, &content);
        assert_eq!(disabled.history_counts.total, 2);
        assert_eq!(disabled.history_counts.new, 0);
        assert_eq!(disabled.history_counts.duplicates, 2);
        assert!(disabled.history.is_empty());
    }

    #[test]
    fn malformed_jsonl_lines_are_reported_and_full_failure_is_an_error() {
        let raw = "{\"text\":\"one\",\"created_at\":\"1767000000\"}\n{not json\n{\"text\":\"three\",\"id\":\"h3\",\"created_at\":\"1767000002\"}\n";
        let parsed = parse_import("partial.jsonl", raw, Some("generic")).unwrap();
        assert_eq!(parsed.format, "jsonl");
        assert_eq!(parsed.history.len(), 2);
        assert_eq!(parsed.malformed_lines, vec![2]);
        let all_bad = "{not json\n{also bad\n";
        assert!(parse_import("bad.jsonl", all_bad, Some("generic")).is_err());
    }
    #[test]
    fn meeting_export_with_trigger_is_history_not_snippet() {
        let raw = r#"[{
          "id": "meeting-1",
          "created_at": "1798441200",
          "duration_ms": 45000,
          "source": "system",
          "trigger": "manual",
          "confirmed": "manual",
          "model": "gigaam",
          "text": "Meeting transcript",
          "audio_file": "meeting.wav"
        }]"#;
        let parsed = parse_import("voicedeck-history.json", raw, Some("voicedeck")).unwrap();
        assert!(
            parsed.snippets.is_empty(),
            "meeting trigger leaked into snippets"
        );
        assert_eq!(parsed.history.len(), 1);
        assert_eq!(parsed.history[0].text, "Meeting transcript");
    }

    #[test]
    fn txt_starting_with_text_with_comma_is_not_csv() {
        let txt = parse_import(
            "notes.txt",
            "Text, with comma\nDallas, Texas\n",
            Some("generic"),
        )
        .unwrap();
        assert_eq!(txt.format, "txt");
        assert_eq!(txt.history.len(), 0);
        assert_eq!(
            txt.dictionary,
            vec!["Text, with comma".to_string(), "Dallas, Texas".to_string()]
        );
    }

    #[test]
    fn timestamp_decimals_and_invalid_calendar_dates() {
        let decimal = serde_json::json!("1767000000.75");
        assert_eq!(
            normalize_timestamp(Some(&decimal)).as_deref(),
            Some("1767000000")
        );
        let decimal_ms = serde_json::json!("1767000000000.5");
        assert_eq!(
            normalize_timestamp(Some(&decimal_ms)).as_deref(),
            Some("1767000000")
        );
        assert!(
            iso_to_epoch("2026-02-31T10:00:00Z").is_none(),
            "31 February must be rejected, not rolled into March"
        );
        assert!(iso_to_epoch("2024-02-29T10:00:00Z").is_some());
        assert!(iso_to_epoch("2026-02-29T10:00:00Z").is_none());
    }

    #[test]
    fn identical_history_rows_are_counted_as_duplicates_in_preview() {
        let raw = "{\"text\":\"same\",\"created_at\":\"1767000000\"}\n{\"text\":\"same\",\"created_at\":\"1767000000\"}\n";
        let parsed = parse_import("same.jsonl", raw, Some("generic")).unwrap();
        assert_eq!(
            parsed.history.len(),
            2,
            "rows must reach the planner for counting"
        );
        let settings = crate::settings::Settings::default();
        let ids = std::collections::HashSet::new();
        let content = std::collections::HashSet::new();
        let plan = plan_import(&parsed, &settings, &ids, &content);
        assert_eq!(plan.history_counts.total, 2);
        assert_eq!(plan.history_counts.new, 1);
        assert_eq!(plan.history_counts.duplicates, 1);
        assert_eq!(plan.history_repeated_rows, 1);
    }

    #[test]
    fn txt_with_two_header_words_is_not_csv() {
        let parsed = parse_import(
            "notes.txt",
            "Text, date\nSecond, sentence\n",
            Some("generic"),
        )
        .unwrap();
        assert_eq!(parsed.format, "txt");
        assert!(parsed.history.is_empty());
        assert_eq!(
            parsed.dictionary,
            vec!["Text, date".to_string(), "Second, sentence".to_string()]
        );
    }

    #[test]
    fn jsonl_extension_wins_even_if_first_line_looks_like_csv_header() {
        let raw = "text,date\n{\"text\":\"valid\",\"id\":\"h1\"}\n";
        let parsed = parse_import("data.jsonl", raw, Some("generic")).unwrap();
        assert_eq!(parsed.format, "jsonl");
        assert_eq!(parsed.history.len(), 1);
        assert_eq!(parsed.history[0].text, "valid");
        assert_eq!(parsed.malformed_lines, vec![1]);
        assert!(parsed.dictionary.is_empty());
    }

    #[test]
    fn iso_timestamps_reject_invalid_offsets_and_trailing_garbage() {
        assert!(iso_to_epoch("2026-12-28T10:00:00+99:99").is_none());
        assert!(iso_to_epoch("2026-12-28T10:00:00+2460").is_none());
        assert!(iso_to_epoch("2026-12-28T10:00:00Zfoo").is_none());
        assert!(iso_to_epoch("2026-12-28T10:00:00garbage").is_none());
        assert!(iso_to_epoch("2026-12-28T10:00:00.123extra").is_none());
        assert_eq!(
            iso_to_epoch("2026-12-28T10:00:00.500+03:00"),
            iso_to_epoch("2026-12-28T10:00:00+03:00")
        );
        assert_eq!(
            iso_to_epoch("2026-12-28T10:00:00z"),
            Some(iso_to_epoch("2026-12-28T10:00:00Z").unwrap())
        );
    }

    #[test]
    fn broken_first_jsonl_line_is_report_with_original_line_number() {
        let raw = "\n\nnot-json\n{\"text\":\"valid\",\"id\":\"h1\"}\n";
        let parsed = parse_import("data.jsonl", raw, Some("generic")).unwrap();
        assert_eq!(parsed.format, "jsonl");
        assert!(
            parsed.dictionary.is_empty(),
            "broken line leaked into dictionary"
        );
        assert_eq!(parsed.history.len(), 1);
        assert_eq!(parsed.malformed_lines, vec![3]);

        // Broken first line followed by valid JSONL in a .txt file is still JSONL.
        let raw2 = "oops\n{\"text\":\"ok\",\"id\":\"h2\"}\n";
        let parsed2 = parse_import("data.txt", raw2, Some("generic")).unwrap();
        assert_eq!(parsed2.format, "jsonl");
        assert!(parsed2.dictionary.is_empty());
        assert_eq!(parsed2.malformed_lines, vec![1]);
    }
}
