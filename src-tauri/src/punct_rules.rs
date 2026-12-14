//! User-editable punctuation rules (#301): JSON files in the app data dir
//! map spoken words to punctuation. Files are re-read when their mtime
//! changes, so edits apply on the next dictation without a rebuild.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use tauri::Manager;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PunctRule {
    pub from: String,
    pub to: String,
}

#[derive(Serialize, Deserialize)]
struct RuleFile {
    #[serde(default)]
    #[allow(dead_code)]
    language: String,
    #[serde(default)]
    rules: Vec<PunctRule>,
}

const MAX_FILE_BYTES: u64 = 64 * 1024;
const MAX_RULES: usize = 200;

const DEFAULT_RU: &str = r#"{
  "language": "ru",
  "rules": [
    {"from": "запятая", "to": ","},
    {"from": "точка", "to": "."},
    {"from": "двоеточие", "to": ":"},
    {"from": "тире", "to": "—"},
    {"from": "вопрос", "to": "?"},
    {"from": "восклицание", "to": "!"}
  ]
}"#;

const DEFAULT_EN: &str = r#"{
  "language": "en",
  "rules": [
    {"from": "comma", "to": ","},
    {"from": "period", "to": "."},
    {"from": "colon", "to": ":"},
    {"from": "hyphen", "to": "-"},
    {"from": "question mark", "to": "?"},
    {"from": "exclamation mark", "to": "!"}
  ]
}"#;

pub fn rules_dir(app: &tauri::AppHandle) -> Option<PathBuf> {
    let dir = app.path().app_data_dir().ok()?.join("punctuation");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir)
}

/// Create the default files once, so the folder is never empty.
pub fn ensure_defaults(app: &tauri::AppHandle) {
    let Some(dir) = rules_dir(app) else {
        return;
    };
    for (name, body) in [("ru.json", DEFAULT_RU), ("en.json", DEFAULT_EN)] {
        let path = dir.join(name);
        if !path.exists() {
            let _ = std::fs::write(&path, body);
        }
    }
}

fn parse_file(path: &Path) -> Vec<PunctRule> {
    let Ok(meta) = std::fs::metadata(path) else {
        return Vec::new();
    };
    if meta.len() == 0 || meta.len() > MAX_FILE_BYTES {
        return Vec::new();
    }
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    parse_rules(&raw)
}

/// Parse and validate one rule file; bad entries are dropped, not fatal.
fn parse_rules(raw: &str) -> Vec<PunctRule> {
    let Ok(file) = serde_json::from_str::<RuleFile>(raw) else {
        return Vec::new();
    };
    file.rules
        .into_iter()
        .filter(|rule| {
            let from = rule.from.trim();
            !from.is_empty()
                && from.chars().count() <= 64
                && rule.to.chars().count() <= 32
                && (!rule.to.trim().is_empty() || rule.to.contains('\n'))
        })
        .take(MAX_RULES)
        .collect()
}

fn file_stamp(path: &Path) -> Option<(u64, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()?
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()?
        .as_millis() as u64;
    Some((mtime, meta.len()))
}

type CacheEntry = (PathBuf, (u64, u64), Vec<PunctRule>);

static CACHE: Mutex<Vec<CacheEntry>> = Mutex::new(Vec::new());

/// Every JSON file in the punctuation folder, merged. A changed file is
/// re-read on the next call (hot reload), so the folder is the source of
/// truth; the in-code defaults remain as a fallback for voice commands.
pub fn load(app: &tauri::AppHandle) -> Vec<PunctRule> {
    let Some(dir) = rules_dir(app) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut next_cache = Vec::new();
    let mut cached = CACHE.lock().ok();
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    // read_dir order is filesystem-dependent; a stable order keeps the
    // per-file cap from dropping a different file on each run.
    paths.sort();
    for path in paths {
        let stamp = file_stamp(&path).unwrap_or((0, 0));
        let hit = cached.as_ref().and_then(|cache| {
            cache
                .iter()
                .find(|(p, s, _)| p == &path && s == &stamp)
                .map(|(_, _, rules)| rules.clone())
        });
        let rules = hit.unwrap_or_else(|| parse_file(&path));
        next_cache.push((path, stamp, rules.clone()));
        out.extend(rules);
    }
    if out.len() > MAX_RULES {
        log::warn!(
            "punctuation: {} rules across files; keeping the first {MAX_RULES}",
            out.len()
        );
    }
    out.truncate(MAX_RULES);
    if let Some(cache) = cached.as_mut() {
        **cache = next_cache;
    }
    out
}

#[tauri::command]
pub fn get_punctuation_rules(app: tauri::AppHandle) -> Vec<PunctRule> {
    ensure_defaults(&app);
    load(&app)
}

#[tauri::command]
pub fn open_punctuation_folder(app: tauri::AppHandle) {
    let Some(dir) = rules_dir(&app) else {
        return;
    };
    ensure_defaults(&app);
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer").arg(dir).spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
    }
    #[cfg(all(not(windows), not(target_os = "linux")))]
    {
        let _ = dir;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_rules_are_parsed() {
        let rules = parse_rules(
            r#"{"language":"ru","rules":[{"from":"запятая","to":","},{"from":"new line","to":"\n"}]}"#,
        );
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].from, "запятая");
        assert_eq!(
            rules[1].to,
            "
"
        );
    }

    #[test]
    fn broken_and_empty_files_yield_nothing() {
        assert!(parse_rules("not json").is_empty());
        assert!(parse_rules("{\"rules\": []}").is_empty());
    }

    #[test]
    fn invalid_entries_are_dropped() {
        let rules = parse_rules(
            r#"{"rules":[{"from":"","to":"."},{"from":"ok","to":"!"},{"from":"toolong","to":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}]}"#,
        );
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].from, "ok");
    }

    #[test]
    fn rule_count_is_capped() {
        let items: Vec<String> = (0..(MAX_RULES + 50))
            .map(|i| format!(r#"{{"from":"word{i}","to":"."}}"#))
            .collect();
        let raw = format!(r#"{{"rules":[{}]}}"#, items.join(","));
        assert_eq!(parse_rules(&raw).len(), MAX_RULES);
    }
}
