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
    let s = raw.trim();
    if s.len() < 19 {
        return None;
    }
    let year: i64 = s[0..4].parse().ok()?;
    let month: i64 = s[5..7].parse().ok()?;
    let day: i64 = s[8..10].parse().ok()?;
    let hour: i64 = s[11..13].parse().ok()?;
    let minute: i64 = s[14..16].parse().ok()?;
    let second: i64 = s[17..19].parse().ok()?;
    let mut secs = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second;
    // Optional numeric offset: +03:00 / -0500.
    let rest = &s[19..];
    if let Some(pos) = rest.find(['+', '-']) {
        let offset = &rest[pos..];
        if offset.len() >= 3 {
            let sign = if offset.starts_with('-') { -1 } else { 1 };
            let hh: i64 = offset[1..3].parse().ok()?;
            let mm: i64 = if offset.len() >= 6 {
                offset[4..6].parse().unwrap_or(0)
            } else {
                0
            };
            secs -= sign * (hh * 3600 + mm * 60);
        }
    }
    (secs >= 0).then_some(secs as u64)
}

fn normalize_timestamp(raw: Option<&Value>) -> String {
    match raw {
        Some(Value::Number(n)) => {
            let value = n
                .as_u64()
                .or_else(|| n.as_f64().map(|f| f.max(0.0) as u64))
                .unwrap_or(0);
            if value > 10_000_000_000 {
                (value / 1000).to_string()
            } else {
                value.to_string()
            }
        }
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return now_epoch().to_string();
            }
            if trimmed.chars().all(|ch| ch.is_ascii_digit()) {
                return trimmed.to_string();
            }
            iso_to_epoch(trimmed).unwrap_or_else(now_epoch).to_string()
        }
        _ => now_epoch().to_string(),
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
            .map(|value| value.trim().chars().take(128).collect()),
        created_at: Some(normalize_timestamp(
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
        )),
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
            let mut handled_wrapper = false;
            for key in [
                "custom_words",
                "dictionary",
                "dictionary_words",
                "words",
                "terms",
            ] {
                if let Some(value) = obj.get(key) {
                    handled_wrapper = true;
                    if let Value::Array(items) = value {
                        for item in items {
                            parse_dictionary_value(item, &mut parsed.dictionary);
                        }
                    }
                }
            }
            for key in ["snippets", "text_expansions", "shortcuts"] {
                if let Some(Value::Array(items)) = obj.get(key) {
                    handled_wrapper = true;
                    for item in items {
                        parse_snippet_value(item, &mut parsed.snippets);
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
                // A bare item (single snippet/history row/dictionary object).
                if obj.contains_key("trigger") || obj.contains_key("shortcut") {
                    parse_snippet_value(value, &mut parsed.snippets);
                } else if obj.contains_key("text")
                    || obj.contains_key("transcription")
                    || obj.contains_key("content")
                {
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

fn split_csv_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut chars = line.chars().peekable();
    let mut quoted = false;
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                if quoted && chars.peek() == Some(&'"') {
                    current.push('"');
                    chars.next();
                } else {
                    quoted = !quoted;
                }
            }
            ',' if !quoted => {
                out.push(std::mem::take(&mut current));
            }
            _ => current.push(ch),
        }
    }
    out.push(current);
    out.into_iter()
        .map(|cell| cell.trim().to_string())
        .collect()
}

fn parse_csv(content: &str, parsed: &mut ParsedImport) {
    let lines: Vec<&str> = content.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() {
        return;
    }
    let header: Vec<String> = split_csv_line(lines[0])
        .into_iter()
        .map(|cell| cell.to_ascii_lowercase())
        .collect();
    let col = |names: &[&str]| -> Option<usize> {
        header
            .iter()
            .position(|cell| names.iter().any(|name| cell == name))
    };
    let trigger_col = col(&["trigger", "shortcut", "from", "key"]);
    let replacement_col = col(&["replacement", "expansion", "to", "value"]);
    let text_col = col(&["text", "transcription", "content", "dictation"]);
    let created_col = col(&["created_at", "timestamp", "date", "time"]);
    let id_col = col(&["id", "external_id", "uuid"]);
    let duration_col = col(&["duration_ms", "duration"]);
    let dict_right_col = col(&["replacement", "to", "right", "correct"]);
    let dict_left_col = col(&["term", "word", "heard", "wrong", "from", "text"]);
    let rows = if trigger_col.is_some()
        || text_col.is_some()
        || col(&["term", "word", "heard", "wrong"]).is_some()
    {
        &lines[1..]
    } else {
        &lines[..]
    };
    for line in rows {
        let cells = split_csv_line(line);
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
}

/// Parse an export file. Format is detected by content: JSON, JSONL, CSV or
/// plain-text dictionary lines.
pub(crate) fn parse_import(
    name: &str,
    content: &str,
    source_hint: Option<&str>,
) -> Result<ParsedImport, String> {
    let trimmed = content.trim().trim_start_matches('\u{feff}');
    if trimmed.is_empty() {
        return Err("the file is empty".into());
    }
    let mut parsed = ParsedImport::default();
    let mut content_source: Option<String> = None;
    let lower_name = name.to_ascii_lowercase();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            // A JSONL file starts with `{` too: if the whole document fails
            // to parse as one value the fallback below parses line by line.
            collect_value(&value, &mut parsed, Some(&mut content_source));
            parsed.format = "json".into();
        } else {
            for line in trimmed.lines() {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                let Ok(value) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                collect_value(&value, &mut parsed, Some(&mut content_source));
            }
            parsed.format = "jsonl".into();
        }
    } else if lower_name.ends_with(".csv") || (trimmed.contains(',') && trimmed.contains('\n')) {
        parse_csv(trimmed, &mut parsed);
        parsed.format = "csv".into();
    } else {
        for line in trimmed.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with('{') {
                if let Ok(value) = serde_json::from_str::<Value>(line) {
                    collect_value(&value, &mut parsed, Some(&mut content_source));
                    parsed.format = "jsonl".into();
                    continue;
                }
            }
            parse_dictionary_value(&Value::String(line.to_string()), &mut parsed.dictionary);
        }
        if parsed.format.is_empty() {
            parsed.format = "txt".into();
        }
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
    let mut seen_history = std::collections::HashSet::new();
    parsed.history.retain(|entry| {
        let ext = entry.external_id.clone().unwrap_or_default();
        seen_history.insert((
            ext,
            entry.text.clone(),
            entry.created_at.clone().unwrap_or_default(),
        ))
    });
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
    for (index, entry) in parsed.history.iter().enumerate() {
        let created_at = entry
            .created_at
            .clone()
            .unwrap_or_else(|| now_epoch().to_string());
        let external_id = entry
            .external_id
            .clone()
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| external_id_for(source, "history", &[&created_at, &entry.text]));
        let id_key = (source.to_string(), external_id.clone());
        let content_key = (created_at.clone(), entry.text.clone());
        if existing_ids.contains(&id_key) || existing_content.contains(&content_key) {
            plan.history_counts.duplicates += 1;
            continue;
        }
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

fn apply_history_storage_plan(app: &tauri::AppHandle, plan: &mut ImportPlan) -> (usize, usize) {
    let created: Vec<String> = plan
        .history
        .iter()
        .map(|entry| entry.created_at.clone().unwrap_or_default())
        .collect();
    let storage = crate::history::plan_import_storage(app, &created);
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

pub(crate) fn import_fingerprint(bytes: &[u8], source_hint: Option<&str>) -> String {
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
    let digest: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    digest
}

/// Bind apply to the exact content + options the user confirmed in preview (#506).
pub(crate) fn verify_import_preview(
    expected: &str,
    bytes: &[u8],
    source_hint: Option<&str>,
) -> Result<(), String> {
    if expected.trim().is_empty() {
        return Err("preview confirmation is required; run preview first".into());
    }
    if !import_fingerprint(bytes, source_hint).eq_ignore_ascii_case(expected.trim()) {
        return Err("file or import options changed since preview; run preview again".into());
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
    let (history_evicted_entries, history_evicted_audio) =
        apply_history_storage_plan(&app, &mut plan);
    Ok(ImportPreview {
        source: parsed.source,
        format: parsed.format,
        content_sha256: import_fingerprint(&bytes, source_hint.as_deref()),
        dictionary: plan.dictionary_counts,
        snippets: plan.snippet_counts,
        history: plan.history_counts,
        history_evicted_entries,
        history_evicted_audio,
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
    verify_import_preview(&expected_sha256, &bytes, source_hint.as_deref())?;
    let content = bytes_to_text(&bytes)?;
    let name = std::path::Path::new(&path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("import");
    let parsed = parse_import(name, &content, source_hint.as_deref())?;
    let settings = crate::settings::load(&app);
    let (ids, content_keys) = existing_history_sets(&app, &parsed);
    let mut plan = plan_import(&parsed, &settings, &ids, &content_keys);
    let _ = apply_history_storage_plan(&app, &mut plan);
    let mut result = ImportResult {
        source: parsed.source.clone(),
        format: parsed.format.clone(),
        dictionary_skipped: plan.dictionary_counts.duplicates,
        snippets_skipped: plan.snippet_counts.duplicates,
        history_skipped: plan.history_counts.duplicates,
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
        match crate::history::record_imported(&app, &source, &inputs) {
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
    fn preview_fingerprint_binds_content_and_options() {
        let bytes = b"{\"dictionary\":[\"a\"]}";
        let hash = import_fingerprint(bytes, Some("generic"));
        assert!(verify_import_preview(&hash, bytes, Some("generic")).is_ok());
        // Same path but content changed after preview -> rejected.
        assert!(
            verify_import_preview(&hash, b"{\"dictionary\":[\"b\"]}", Some("generic")).is_err()
        );
        // Option (source) changed after preview -> rejected.
        assert!(verify_import_preview(&hash, bytes, Some("wispr-flow")).is_err());
        // Missing confirmation -> rejected.
        assert!(verify_import_preview("", bytes, Some("generic")).is_err());
    }
}
