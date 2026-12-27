//! Opt-in local project context for dictation (#389).
//!
//! The user lists project folders; a bounded scan extracts file names,
//! identifiers and the current git branch into memory. Spoken Russian names
//! are matched phonetically against those tokens so "энджин менеджер" becomes
//! `engine_manager.rs` (or `@src/engine_manager.rs` in IDE tools). Nothing is
//! read from secret files or binary/ignored paths, no network is used, and
//! the feature is off unless explicitly enabled in settings.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::settings::Settings;

const MAX_FILES: usize = 4000;
const MAX_FILE_BYTES: u64 = 128 * 1024;
const MAX_TOTAL_BYTES: u64 = 16 * 1024 * 1024;
const MAX_SCAN_TIME: Duration = Duration::from_millis(1500);
const MAX_SYMBOLS: usize = 4000;
const MAX_CANDIDATES: usize = 12000;
const MAX_ROOT_NAME_REPLACEMENT: usize = 80;

const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".venv",
    "venv",
    "__pycache__",
    "vendor",
    ".idea",
    ".next",
    ".cache",
    "out",
    "coverage",
    ".tox",
];

const SECRET_PREFIXES: &[&str] = &[
    ".env",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
    "credentials",
    "secrets",
    ".npmrc",
    ".pypirc",
    ".netrc",
];

const SECRET_EXTENSIONS: &[&str] = &[
    "pem", "key", "p12", "pfx", "keystore", "jks", "kdbx", "sqlite", "db", "sqlite3",
];

const BINARY_EXTENSIONS: &[&str] = &[
    "png",
    "jpg",
    "jpeg",
    "gif",
    "webp",
    "ico",
    "bmp",
    "tiff",
    "pdf",
    "zip",
    "gz",
    "tar",
    "7z",
    "rar",
    "exe",
    "dll",
    "so",
    "dylib",
    "bin",
    "gguf",
    "onnx",
    "safetensors",
    "mp3",
    "wav",
    "mp4",
    "mov",
    "mkv",
    "webm",
    "ogg",
    "flac",
    "m4a",
    "woff",
    "woff2",
    "ttf",
    "otf",
    "class",
    "jar",
    "pyc",
    "wasm",
    "o",
    "a",
    "lib",
    "pdb",
    "lock",
];

const IDENT_KEYWORDS: &[&str] = &[
    "fn",
    "struct",
    "enum",
    "trait",
    "type",
    "const",
    "static",
    "class",
    "interface",
    "def",
    "function",
    "let",
    "var",
    "export",
    "func",
    "record",
    "object",
    "protocol",
    "module",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Candidate {
    keys: Vec<String>,
    value: String,
    /// 0 = file, 1 = symbol
    kind: u8,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ContextIndex {
    pub root: PathBuf,
    pub files: usize,
    pub symbols: usize,
    pub branch: Option<String>,
    pub skipped_secrets: usize,
    candidates: HashMap<usize, Vec<Candidate>>,
    branch_candidates: Vec<Candidate>,
}

impl ContextIndex {
    fn add(&mut self, tokens: &[String], value: String, kind: u8) {
        let count: usize = self.candidates.values().map(Vec::len).sum();
        if tokens.is_empty() || count >= MAX_CANDIDATES {
            return;
        }
        let keys: Vec<String> = tokens
            .iter()
            .map(|token| phonetic_key(token))
            .filter(|key| !key.is_empty())
            .collect();
        if keys.len() != tokens.len() {
            return;
        }
        self.candidates
            .entry(tokens.len())
            .or_default()
            .push(Candidate { keys, value, kind });
    }
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct ContextStatus {
    pub enabled: bool,
    pub roots: Vec<String>,
    pub active_root: Option<String>,
    pub branch: Option<String>,
    pub files: usize,
    pub symbols: usize,
    pub skipped_secrets: usize,
    pub error: Option<String>,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

struct Cache {
    indexes: HashMap<(PathBuf, bool, bool), (Instant, ContextIndex)>,
}

// ---------------------------------------------------------------------------
// Settings helpers
// ---------------------------------------------------------------------------

fn normalized_roots(settings: &Settings) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut roots = Vec::new();
    for raw in settings.context_roots.clone().unwrap_or_default() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let path = PathBuf::from(trimmed);
        let key = path.to_string_lossy().to_lowercase();
        if path.is_dir() && seen.insert(key) {
            roots.push(path);
            if roots.len() >= 8 {
                break;
            }
        }
    }
    roots
}

fn enabled(settings: &Settings) -> bool {
    settings.context_enabled.unwrap_or(false)
}

// ---------------------------------------------------------------------------
// Scanning
// ---------------------------------------------------------------------------

fn is_secret_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    if SECRET_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
    {
        return true;
    }
    if lower.contains("secret") || lower.contains("credential") || lower.contains(".password") {
        return true;
    }
    let ext = Path::new(&lower)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("");
    SECRET_EXTENSIONS.contains(&ext)
}

fn is_binary_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    let ext = Path::new(&lower)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("");
    BINARY_EXTENSIONS.contains(&ext)
}

fn is_skipped_dir(name: &str) -> bool {
    SKIP_DIRS.contains(&name.to_lowercase().as_str())
}

/// Simple glob matcher for `.gitignore` lines (`*`, `?`, and `**` treated as
/// `*` across path separators).
fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let mut memo = HashMap::new();
    fn run(
        pattern: &[char],
        text: &[char],
        pi: usize,
        ti: usize,
        memo: &mut HashMap<(usize, usize), bool>,
    ) -> bool {
        if let Some(hit) = memo.get(&(pi, ti)) {
            return *hit;
        }
        let result = if pi == pattern.len() {
            ti == text.len()
        } else if pattern[pi] == '*' {
            let double = pi + 1 < pattern.len() && pattern[pi + 1] == '*';
            let next = pi + if double { 2 } else { 1 };
            let mut matched = run(pattern, text, next, ti, memo);
            if !matched && ti < text.len() {
                matched = run(pattern, text, pi, ti + 1, memo);
            }
            matched
        } else if ti < text.len() && (pattern[pi] == '?' || pattern[pi] == text[ti]) {
            run(pattern, text, pi + 1, ti + 1, memo)
        } else {
            false
        };
        memo.insert((pi, ti), result);
        result
    }
    run(&pattern, &text, 0, 0, &mut memo)
}

#[derive(Default, Clone)]
struct IgnoreRules {
    /// Directory (relative to the root) whose `.gitignore` produced the rules.
    base_rel: String,
    patterns: Vec<String>,
}

impl IgnoreRules {
    fn load(dir: &Path, base_rel: &str) -> Self {
        let mut patterns = Vec::new();
        if let Ok(content) = std::fs::read_to_string(dir.join(".gitignore")) {
            for line in content.lines().take(2000) {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
                    continue;
                }
                let line = line.trim_start_matches('/').trim_end_matches('/');
                if !line.is_empty() && line.len() <= 120 {
                    patterns.push(line.to_string());
                }
            }
        }
        Self {
            base_rel: base_rel.to_string(),
            patterns,
        }
    }

    fn ignored(&self, rel: &str, name: &str) -> bool {
        let local = if self.base_rel.is_empty() {
            rel
        } else {
            match rel.strip_prefix(&format!("{}/", self.base_rel)) {
                Some(stripped) => stripped,
                None => return false,
            }
        };
        self.patterns.iter().any(|pattern| {
            if pattern.contains('/') {
                glob_match(pattern, local)
            } else {
                glob_match(pattern, name)
            }
        })
    }
}

fn split_identifier_tokens(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut previous_lower_or_digit = false;
    for ch in input.chars() {
        if !ch.is_ascii_alphanumeric() {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            previous_lower_or_digit = false;
            continue;
        }
        if ch.is_ascii_uppercase() && previous_lower_or_digit && !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
        current.push(ch.to_ascii_lowercase());
        previous_lower_or_digit = ch.is_ascii_lowercase() || ch.is_ascii_digit();
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens.retain(|token| token.len() >= 2 && token.len() <= 40);
    tokens.truncate(8);
    tokens
}

fn extract_identifiers(content: &str, out: &mut Vec<String>) {
    for line in content.lines().take(6000) {
        let mut trimmed = line.trim();
        // Strip common declaration prefixes so `pub fn`, `export function`
        // and `async def` are recognized like their bare forms.
        for _ in 0..3 {
            let stripped = [
                "pub(crate) ",
                "pub(super) ",
                "pub ",
                "export ",
                "default ",
                "async ",
                "public ",
                "private ",
                "protected ",
                "static ",
            ]
            .iter()
            .find_map(|prefix| trimmed.strip_prefix(prefix));
            match stripped {
                Some(rest) => trimmed = rest.trim_start(),
                None => break,
            }
        }
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with('#') {
            continue;
        }
        for keyword in IDENT_KEYWORDS {
            let Some(rest) = trimmed.strip_prefix(keyword) else {
                continue;
            };
            if !rest.starts_with([' ', '\t']) {
                continue;
            }
            let ident: String = rest
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if ident.len() >= 3
                && ident.len() <= 64
                && ident
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic())
                && !IDENT_KEYWORDS.contains(&ident.as_str())
            {
                out.push(ident);
            }
            break;
        }
    }
}

/// The branch a `HEAD` file describes: a symbolic ref to
/// `refs/heads/<branch>`, or the short hash of a detached checkout. Anything
/// else (an empty or unrelated file) yields nothing.
fn branch_from_head(head: &str) -> Option<String> {
    let head = head.trim();
    if let Some(reference) = head.strip_prefix("ref: refs/heads/") {
        let branch = reference.trim();
        return (!branch.is_empty() && branch.len() <= 100).then(|| branch.to_string());
    }
    let hash = head.split_whitespace().next().unwrap_or("");
    let is_hash = hash.len() == 40 && hash.chars().all(|ch| ch.is_ascii_hexdigit());
    is_hash.then(|| hash[..12].to_string())
}

/// Where the `HEAD` of a repository root lives: `.git/HEAD` in a normal
/// checkout; a linked worktree keeps a `.git` *file* pointing at the real
/// git directory with `gitdir: <path>` (#446).
fn head_path(root: &Path) -> Option<PathBuf> {
    let dot_git = root.join(".git");
    let head = dot_git.join("HEAD");
    if head.is_file() {
        return Some(head);
    }
    let content = std::fs::read_to_string(&dot_git).ok()?;
    let gitdir = content.trim().strip_prefix("gitdir:")?.trim();
    if gitdir.is_empty() {
        return None;
    }
    let gitdir = Path::new(gitdir);
    let base = if gitdir.is_absolute() {
        gitdir.to_path_buf()
    } else {
        root.join(gitdir)
    };
    Some(base.join("HEAD"))
}

fn read_branch(root: &Path) -> Option<String> {
    branch_from_head(&std::fs::read_to_string(head_path(root)?).ok()?)
}

/// Scan one root with hard limits (files, per-file/total bytes, wall time).
/// Secret files, binary files, skipped dirs and `.gitignore` matches are
/// never read.
pub(crate) fn scan_root(root: &Path, ide_app: bool, at_prefix: bool) -> ContextIndex {
    let mut index = ContextIndex {
        root: root.to_path_buf(),
        ..ContextIndex::default()
    };
    index.branch = read_branch(root);
    let started = Instant::now();
    let mut stack = vec![(
        root.to_path_buf(),
        String::new(),
        vec![IgnoreRules::load(root, "")],
    )];
    let mut total_bytes = 0u64;
    let mut symbol_set: HashSet<String> = HashSet::new();
    let mut symbols: Vec<String> = Vec::new();
    while let Some((dir, rel_dir, mut ignores)) = stack.pop() {
        if index.files >= MAX_FILES || started.elapsed() > MAX_SCAN_TIME {
            break;
        }
        if !rel_dir.is_empty() {
            let own = IgnoreRules::load(&dir, &rel_dir);
            if !own.patterns.is_empty() {
                ignores.push(own);
            }
        }
        let ignored = |rel: &str, name: &str| ignores.iter().any(|rule| rule.ignored(rel, name));
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut sorted: Vec<_> = entries.flatten().collect();
        sorted.sort_by_key(|entry| entry.file_name());
        for entry in sorted {
            if index.files >= MAX_FILES || started.elapsed() > MAX_SCAN_TIME {
                break;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') && name != ".gitignore" && name != ".editorconfig" {
                if name != ".git" && is_secret_name(&name) {
                    index.skipped_secrets += 1;
                }
                continue;
            }
            let rel = if rel_dir.is_empty() {
                name.clone()
            } else {
                format!("{rel_dir}/{name}")
            };
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                if is_skipped_dir(&name) || ignored(&rel, &name) {
                    continue;
                }
                stack.push((entry.path(), rel, ignores.clone()));
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            if is_secret_name(&name) {
                index.skipped_secrets += 1;
                continue;
            }
            if is_binary_name(&name) || ignored(&rel, &name) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.len() == 0 || meta.len() > MAX_FILE_BYTES {
                continue;
            }
            if total_bytes + meta.len() > MAX_TOTAL_BYTES {
                break;
            }
            let file_name = name;
            let stem = Path::new(&file_name)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or(&file_name);
            let tokens = split_identifier_tokens(stem);
            if !tokens.is_empty() {
                let value = if ide_app && at_prefix {
                    format!("@{rel}")
                } else {
                    file_name.clone()
                };
                index.add(&tokens, value.clone(), 0);
                // Also accept the extension as a spoken token ("точка рс"
                // becomes ".rs" before matching).
                if let Some(ext) = Path::new(&file_name).extension().and_then(|e| e.to_str()) {
                    if ext.len() <= 5 && ext.chars().all(|c| c.is_ascii_alphanumeric()) {
                        let mut with_ext = tokens.clone();
                        with_ext.push(ext.to_lowercase());
                        index.add(&with_ext, value, 0);
                    }
                }
            }
            index.files += 1;
            let Ok(content) = std::fs::read_to_string(entry.path()) else {
                continue;
            };
            total_bytes += content.len() as u64;
            let mut file_symbols = Vec::new();
            extract_identifiers(&content, &mut file_symbols);
            for ident in file_symbols {
                if symbol_set.insert(ident.to_lowercase()) {
                    let ident_tokens = split_identifier_tokens(&ident);
                    if !ident_tokens.is_empty() && ident.len() <= MAX_ROOT_NAME_REPLACEMENT {
                        index.add(&ident_tokens, ident.clone(), 1);
                    }
                    if symbols.len() < MAX_SYMBOLS {
                        symbols.push(ident);
                    }
                }
            }
        }
    }
    index.symbols = symbols.len();
    if let Some(branch) = index.branch.clone() {
        let tokens = split_identifier_tokens(&branch);
        if !tokens.is_empty() {
            let keys: Vec<String> = tokens.iter().map(|token| phonetic_key(token)).collect();
            index.branch_candidates.push(Candidate {
                keys,
                value: branch,
                kind: 2,
            });
        }
    }
    index
}

// ---------------------------------------------------------------------------
// Phonetics and matching
// ---------------------------------------------------------------------------

pub(crate) fn transliterate(input: &str) -> String {
    let chars: Vec<char> = input.to_lowercase().chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        let next = chars.get(i + 1).copied();
        match ch {
            'а' => out.push('a'),
            'б' => out.push('b'),
            'в' => out.push('v'),
            'г' => out.push('g'),
            'д' => {
                if next == Some('ж') {
                    out.push('j');
                    i += 1;
                } else {
                    out.push('d');
                }
            }
            'е' | 'ё' | 'э' => out.push('e'),
            'ж' => out.push('j'),
            'з' => out.push('z'),
            'и' | 'й' | 'ы' => out.push('i'),
            'к' => out.push('k'),
            'л' => out.push('l'),
            'м' => out.push('m'),
            'н' => out.push('n'),
            'о' => out.push('o'),
            'п' => out.push('p'),
            'р' => out.push('r'),
            'с' => out.push('s'),
            'т' => out.push('t'),
            'у' => out.push('u'),
            'ф' => out.push('f'),
            'х' => out.push('h'),
            'ц' => out.push('c'),
            'ч' => out.push_str("ch"),
            'ш' | 'щ' => out.push_str("sh"),
            'ъ' | 'ь' => {}
            'ю' => out.push('u'),
            'я' => out.push('a'),
            _ => out.push(ch),
        }
        i += 1;
    }
    out
}

/// Transliterate and fold common English/Russian sound spellings so both
/// sides of a match live in one phonetic space.
pub(crate) fn phonetic_key(raw: &str) -> String {
    let mut value: String = transliterate(raw)
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect();
    for (from, to) in [
        ("ck", "k"),
        ("ph", "f"),
        ("qu", "kv"),
        ("x", "ks"),
        ("th", "t"),
        ("w", "v"),
        ("y", "i"),
        ("ai", "i"),
    ] {
        value = value.replace(from, to);
    }
    let chars: Vec<char> = value.chars().collect();
    let mut folded = String::with_capacity(chars.len());
    for (i, &ch) in chars.iter().enumerate() {
        if ch == 'g' && matches!(chars.get(i + 1), Some('e' | 'i' | 'y')) {
            folded.push('j');
        } else {
            folded.push(ch);
        }
    }
    // Silent final `e` (engine/file) is not pronounced in Russian borrowings.
    if folded.chars().count() > 3 && folded.ends_with('e') {
        folded.pop();
    }
    let mut collapsed = String::new();
    for ch in folded.chars() {
        if !collapsed.ends_with(ch) {
            collapsed.push(ch);
        }
    }
    collapsed
}

fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() {
        return b.len();
    }
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0usize; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        current[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            current[j + 1] = (previous[j + 1] + 1)
                .min(current[j] + 1)
                .min(previous[j] + cost);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
}

fn token_similarity(a: &str, b: &str) -> f32 {
    let max = a.chars().count().max(b.chars().count());
    if max == 0 {
        return 1.0;
    }
    1.0 - (edit_distance(a, b) as f32 / max as f32)
}

fn phrase_keys(tokens: &[&str]) -> Vec<String> {
    tokens.iter().map(|token| phonetic_key(token)).collect()
}

/// Lowercased phonetic distance for a candidate; lower is better.
fn candidate_score(candidate: &Candidate, keys: &[String]) -> Option<f32> {
    if candidate.keys.len() != keys.len() {
        return None;
    }
    let total_len: usize = keys.iter().map(|key| key.chars().count()).sum();
    let threshold = if keys.len() == 1 { 0.18 } else { 0.3 };
    if total_len < 4 {
        return None;
    }
    let mut cost = 0.0f32;
    let mut matched_len = 0usize;
    for (candidate_key, key) in candidate.keys.iter().zip(keys.iter()) {
        let similarity = token_similarity(candidate_key, key);
        if 1.0 - similarity > threshold {
            return None;
        }
        if candidate_key.chars().count() < 3 && key != candidate_key {
            return None;
        }
        cost += 1.0 - similarity;
        matched_len += candidate_key.chars().count();
    }
    // A single short word must match almost exactly; require some substance.
    if keys.len() == 1 && (matched_len < 4 || total_len < 4) {
        return None;
    }
    Some(cost)
}

fn is_ide_exe(target_exe: &str) -> bool {
    let name = crate::app_modes::app_display_name(target_exe);
    matches!(
        name.as_str(),
        "cursor" | "claude" | "codex" | "windsurf" | "code"
    )
}

fn is_cyrillic_word(word: &str) -> bool {
    word.chars().all(|ch| ch.is_alphabetic())
        && word
            .chars()
            .any(|ch| ('\u{0400}'..='\u{04FF}').contains(&ch))
}

#[derive(Debug, Clone)]
struct Word {
    text: String,
    start: usize,
    end: usize,
}

fn words_with_spans(text: &str) -> Vec<Word> {
    let mut words = Vec::new();
    let mut start: Option<usize> = None;
    for (index, ch) in text.char_indices() {
        if ch.is_alphabetic() || ch.is_ascii_digit() {
            if start.is_none() {
                start = Some(index);
            }
        } else if let Some(begin) = start.take() {
            words.push(Word {
                text: text[begin..index].to_string(),
                start: begin,
                end: index,
            });
        }
    }
    if let Some(begin) = start {
        words.push(Word {
            text: text[begin..].to_string(),
            start: begin,
            end: text.len(),
        });
    }
    words
}

fn is_branch_prefix(word: &str) -> bool {
    matches!(
        word.to_lowercase().as_str(),
        "ветка" | "ветки" | "ветку" | "branch"
    )
}

/// Words that announce a file, symbol or module by a single name ("открой
/// тест", "файл датасет", "run test"). Anywhere else a lone everyday word
/// is ordinary speech: "прогони тест" and "поставь дату" must keep their
/// words (#438). Phrases of two or more words need no trigger.
const IDENT_TRIGGERS: &[&str] = &[
    "открой",
    "открыть",
    "запусти",
    "запустить",
    "покажи",
    "показать",
    "найди",
    "найти",
    "файл",
    "функци",
    "класс",
    "команд",
    "скрипт",
    "модул",
    "метод",
    "open",
    "run",
    "show",
    "file",
    "function",
    "class",
    "command",
    "script",
    "module",
];

fn is_ident_trigger(word: &str) -> bool {
    let word = word.to_lowercase();
    IDENT_TRIGGERS
        .iter()
        .any(|trigger| word.starts_with(trigger))
}

fn replace_spans(text: &str, matches: &[(usize, usize, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    for (start, end, value) in matches {
        if *start < cursor {
            continue;
        }
        out.push_str(&text[cursor..*start]);
        out.push_str(value);
        cursor = *end;
    }
    out.push_str(&text[cursor..]);
    out
}

/// Apply project-context replacements to `text`. Pure function over an index
/// so the matching rule is testable without scanning the file system.
pub(crate) fn apply_index(
    text: &str,
    index: &ContextIndex,
    at_prefix: bool,
    ide_app: bool,
) -> String {
    if index.candidates.is_empty() {
        return text.to_string();
    }
    let protected = cleanup_core::decoder::protected_spans(text);
    let words = words_with_spans(text);
    let mut matches: Vec<(usize, usize, String)> = Vec::new();
    let mut i = 0usize;
    while i < words.len() {
        // Branch replacement: "<ветка|branch> <tokens of branch>".
        if is_branch_prefix(&words[i].text) && i + 1 < words.len() {
            let mut best: Option<(usize, f32, String)> = None;
            for len in (1..=3).rev() {
                if i + 1 + len > words.len() {
                    continue;
                }
                let slice = &words[i + 1..i + 1 + len];
                let contiguous = slice
                    .windows(2)
                    .all(|pair| words_between_is_space(text, pair[0].end, pair[1].start));
                if !contiguous {
                    continue;
                }
                let refs: Vec<&str> = slice.iter().map(|word| word.text.as_str()).collect();
                let keys = phrase_keys(&refs);
                for candidate in &index.branch_candidates {
                    if let Some(score) = candidate_score(candidate, &keys) {
                        if best.as_ref().map(|(_, s, _)| score < *s).unwrap_or(true) {
                            best = Some((len, score, candidate.value.clone()));
                        }
                    }
                }
            }
            if let Some((len, _, value)) = best {
                let start = words[i].start;
                let end = words[i + len].end;
                if !overlaps(&protected, start, end) {
                    matches.push((start, end, value));
                    i += len + 1;
                    continue;
                }
            }
        }
        // Identifier/file phrase: longest contiguous Cyrillic n-gram first.
        if is_cyrillic_word(&words[i].text) {
            let mut best: Option<(usize, f32, u8, String)> = None;
            for len in (1..=4).rev() {
                if i + len > words.len() {
                    continue;
                }
                // A single word is replaced only right after a trigger
                // word; on its own it is ordinary speech (#438).
                if len == 1
                    && (i == 0
                        || !is_ident_trigger(&words[i - 1].text)
                        || !words_between_is_space(text, words[i - 1].end, words[i].start))
                {
                    continue;
                }
                let slice = &words[i..i + len];
                if !slice.iter().all(|word| is_cyrillic_word(&word.text)) {
                    continue;
                }
                let contiguous = slice
                    .windows(2)
                    .all(|pair| words_between_is_space(text, pair[0].end, pair[1].start));
                if !contiguous {
                    continue;
                }
                let refs: Vec<&str> = slice.iter().map(|word| word.text.as_str()).collect();
                let keys = phrase_keys(&refs);
                for candidate in index.candidates.get(&len).into_iter().flatten() {
                    if let Some(score) = candidate_score(candidate, &keys) {
                        let better = match &best {
                            None => true,
                            Some((_, current, current_kind, _)) => {
                                score < *current
                                    || (score == *current && candidate.kind > *current_kind)
                            }
                        };
                        if better {
                            best = Some((len, score, candidate.kind, candidate.value.clone()));
                        }
                    }
                }
            }
            if let Some((len, _, _, value)) = best {
                // `apply_index` receives the already-prefixed candidate values
                // when the IDE @-prefix is active; nothing else to adjust here.
                let _ = (at_prefix, ide_app);
                let start = words[i].start;
                let end = words[i + len - 1].end;
                if !overlaps(&protected, start, end) {
                    matches.push((start, end, value));
                    i += len;
                    continue;
                }
            }
        }
        i += 1;
    }
    replace_spans(text, &matches)
}

fn words_between_is_space(text: &str, from: usize, to: usize) -> bool {
    text[from..to].chars().all(|ch| ch == ' ')
}

fn overlaps(ranges: &[(usize, usize)], start: usize, end: usize) -> bool {
    ranges
        .iter()
        .any(|(range_start, range_end)| start < *range_end && end > *range_start)
}

// ---------------------------------------------------------------------------
// Public entry points
// ---------------------------------------------------------------------------

pub(crate) fn select_active_root(roots: &[PathBuf], title: &str) -> Option<PathBuf> {
    match roots.len() {
        0 => None,
        1 => Some(roots[0].clone()),
        _ => {
            let lower = title.to_lowercase();
            let mut best: Option<(usize, &PathBuf)> = None;
            for root in roots {
                let name = root
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                if !name.is_empty() && lower.contains(&name) {
                    let len = name.len();
                    if best
                        .as_ref()
                        .map(|(current, _)| len > *current)
                        .unwrap_or(true)
                    {
                        best = Some((len, root));
                    }
                }
            }
            best.map(|(_, root)| root.clone())
                .or_else(|| Some(roots[0].clone()))
        }
    }
}

fn index_for_root(root: &Path, ide_app: bool, at_prefix: bool) -> ContextIndex {
    let key = (root.to_path_buf(), ide_app, at_prefix);
    if let Ok(mut guard) = CACHE.lock() {
        let cache = guard.get_or_insert_with(|| Cache {
            indexes: HashMap::new(),
        });
        if let Some((built_at, index)) = cache.indexes.get(&key) {
            if built_at.elapsed() < Duration::from_secs(120) {
                return index.clone();
            }
        }
        let index = scan_root(root, ide_app, at_prefix);
        cache.indexes.insert(key, (Instant::now(), index.clone()));
        return index;
    }
    scan_root(root, ide_app, at_prefix)
}

/// Current status for the Studio card.
pub(crate) fn status(app: &tauri::AppHandle) -> ContextStatus {
    let settings = crate::settings::load(app);
    let mut result = ContextStatus {
        enabled: enabled(&settings),
        roots: normalized_roots(&settings)
            .iter()
            .map(|root| root.to_string_lossy().to_string())
            .collect(),
        ..ContextStatus::default()
    };
    if !result.enabled || result.roots.is_empty() {
        return result;
    }
    let roots = normalized_roots(&settings);
    let title = crate::app_modes::foreground_app().1;
    match select_active_root(&roots, &title) {
        Some(root) => {
            let at_prefix = settings.context_at_prefix.unwrap_or(true);
            let exe = crate::app_modes::target_exe(0);
            let index = index_for_root(&root, is_ide_exe(&exe), at_prefix);
            result.active_root = Some(index.root.to_string_lossy().to_string());
            result.branch = index.branch.clone();
            result.files = index.files;
            result.symbols = index.symbols;
            result.skipped_secrets = index.skipped_secrets;
        }
        None => result.error = Some("no existing project root".into()),
    }
    result
}

/// Replace spoken project names in a dictation transcript. Does nothing when
/// the feature is off, the target app is private, or no root is available.
pub(crate) fn apply(text: &str, settings: &Settings, target_exe: &str) -> String {
    if !enabled(settings) || text.trim().is_empty() {
        return text.to_string();
    }
    if crate::app_modes::is_private_app(settings, target_exe) {
        return text.to_string();
    }
    let roots = normalized_roots(settings);
    if roots.is_empty() {
        return text.to_string();
    }
    let title = crate::app_modes::foreground_app().1;
    let Some(root) = select_active_root(&roots, &title) else {
        return text.to_string();
    };
    let at_prefix = settings.context_at_prefix.unwrap_or(true);
    let ide = is_ide_exe(target_exe);
    let index = index_for_root(&root, ide, at_prefix);
    apply_index(text, &index, at_prefix, ide)
}

#[tauri::command]
pub async fn get_context_status(app: tauri::AppHandle) -> ContextStatus {
    // Scanning can read thousands of small files; keep it off the UI thread.
    tauri::async_runtime::spawn_blocking(move || status(&app))
        .await
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "vd-context-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).expect("root");
        dir
    }

    fn sample_index() -> ContextIndex {
        let mut index = ContextIndex::default();
        index.add(
            &["engine".to_string(), "manager".to_string()],
            "engine_manager.rs".into(),
            0,
        );
        index.add(
            &["strip".to_string(), "fillers".to_string()],
            "strip_fillers".into(),
            1,
        );
        index.add(&["dockerfile".to_string()], "Dockerfile".into(), 0);
        index.branch = Some("feature/batch-next".into());
        index.branch_candidates.push(Candidate {
            keys: vec![
                phonetic_key("feature"),
                phonetic_key("batch"),
                phonetic_key("next"),
            ],
            value: "feature/batch-next".into(),
            kind: 2,
        });
        index
    }

    #[test]
    fn transliteration_maps_spoken_russian_to_identifier_sounds() {
        assert_eq!(phonetic_key("энджин"), phonetic_key("engine"));
        assert_eq!(phonetic_key("стрип филлерс"), "stripfilers");
        assert_eq!(phonetic_key("филлерс"), phonetic_key("fillers"));
        assert!(token_similarity(&phonetic_key("менеджер"), &phonetic_key("manager")) > 0.6);
    }

    #[test]
    fn spoken_phrases_become_files_and_symbols() {
        let index = sample_index();
        assert_eq!(
            apply_index("открой энджин менеджер", &index, false, false),
            "открой engine_manager.rs"
        );
        assert_eq!(
            apply_index("позови стрип филлерс", &index, false, false),
            "позови strip_fillers"
        );
        assert_eq!(
            apply_index("запусти докерфайл", &index, false, false),
            "запусти Dockerfile"
        );
    }

    #[test]
    fn at_prefix_changes_file_values_for_ide_apps() {
        let mut index = ContextIndex::default();
        index.add(
            &["engine".to_string(), "manager".to_string()],
            "@src/engine_manager.rs".into(),
            0,
        );
        assert_eq!(
            apply_index("открой энджин менеджер", &index, true, true),
            "открой @src/engine_manager.rs"
        );
    }

    #[test]
    fn ordinary_prose_stays_untouched() {
        let index = sample_index();
        let text = "привет, как дела? сегодня хорошая погода и менеджер обещал позвонить";
        assert_eq!(apply_index(text, &index, false, false), text);
    }

    #[test]
    fn a_lone_name_is_replaced_only_after_a_trigger_word() {
        let mut index = sample_index();
        index.add(&["test".to_string()], "test.py".into(), 0);
        index.add(&["data".to_string()], "data.py".into(), 0);
        // Ordinary speech keeps its words, whatever it talks about (#438).
        for text in [
            "прогони тест",
            "тест упал",
            "поставь дату",
            "дата завтра",
            "напиши тест",
            "тест",
        ] {
            assert_eq!(apply_index(text, &index, false, false), text);
        }
        // The same words right after a trigger name the file.
        assert_eq!(
            apply_index("открой тест", &index, false, false),
            "открой test.py"
        );
        assert_eq!(
            apply_index("запусти тест", &index, false, false),
            "запусти test.py"
        );
        assert_eq!(
            apply_index("покажи дата", &index, false, false),
            "покажи data.py"
        );
        // A trigger further back does not count.
        assert_eq!(
            apply_index("открой старый тест", &index, false, false),
            "открой старый тест"
        );
        // Two-word phrases still work without any trigger.
        assert_eq!(
            apply_index("стрип филлерс", &index, false, false),
            "strip_fillers"
        );
    }

    #[test]
    fn branch_is_replaced_only_after_its_trigger_word() {
        let index = sample_index();
        assert_eq!(
            apply_index("покажи ветка feature батч некст", &index, false, false),
            "покажи feature/batch-next"
        );
        assert_eq!(
            apply_index("feature батч некст", &index, false, false),
            "feature батч некст"
        );
    }

    #[test]
    fn scan_skips_secrets_ignored_and_binary_files() {
        let root = temp_root("scan");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(
            root.join(".git/HEAD"),
            "ref: refs/heads/feature/batch-next\n",
        )
        .unwrap();
        std::fs::write(
            root.join("src/engine_manager.rs"),
            "pub fn strip_fillers() {}\n",
        )
        .unwrap();
        std::fs::write(root.join(".env"), "SECRET=1\n").unwrap();
        std::fs::write(root.join("id_rsa"), "key\n").unwrap();
        std::fs::write(root.join("secrets.txt"), "hidden\n").unwrap();
        std::fs::write(root.join("node_modules/pkg/index.js"), "class Hidden {}\n").unwrap();
        std::fs::write(root.join("ignored.rs"), "fn ignored() {}\n").unwrap();
        std::fs::write(root.join(".gitignore"), "ignored.rs\n").unwrap();
        std::fs::write(root.join("image.png"), "not really a png").unwrap();
        let index = scan_root(&root, false, false);
        assert_eq!(index.branch.as_deref(), Some("feature/batch-next"));
        assert_eq!(
            index.files, 2,
            "only engine_manager.rs and .gitignore count"
        );
        assert!(
            index.skipped_secrets >= 3,
            "secret files counted as skipped"
        );
        let text = apply_index("открой энджин менеджер", &index, false, false);
        assert_eq!(text, "открой engine_manager.rs");
        assert_eq!(
            apply_index("стрип филлерс", &index, false, false),
            "strip_fillers"
        );
        assert_eq!(
            apply_index("скрытый класс", &index, false, false),
            "скрытый класс"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn active_root_follows_the_window_title() {
        let roots = vec![PathBuf::from("/work/alpha"), PathBuf::from("/work/beta")];
        assert_eq!(
            select_active_root(&roots, "main.rs - beta - Visual Studio Code"),
            Some(PathBuf::from("/work/beta"))
        );
        assert_eq!(
            select_active_root(&roots, "Terminal"),
            Some(PathBuf::from("/work/alpha"))
        );
        assert_eq!(
            select_active_root(&roots[..1], "anything"),
            Some(PathBuf::from("/work/alpha"))
        );
    }

    #[test]
    fn ide_targets_get_the_at_prefix() {
        assert!(is_ide_exe(
            r"C:\Users\me\AppData\Local\Programs\Cursor\Cursor.exe"
        ));
        assert!(is_ide_exe("/usr/bin/code"));
        assert!(!is_ide_exe(r"C:\Windows\System32\notepad.exe"));
    }

    #[test]
    fn branch_is_read_from_a_linked_worktree() {
        // A linked worktree has a `.git` file instead of a directory (#446).
        let root = temp_root("worktree");
        let real = temp_root("worktree-git");
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("HEAD"), "ref: refs/heads/feature/batch-next\n").unwrap();
        std::fs::write(root.join(".git"), format!("gitdir: {}\n", real.display())).unwrap();
        assert_eq!(read_branch(&root).as_deref(), Some("feature/batch-next"));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&real);

        // A bare hash is a detached checkout; a pointer line is not a branch.
        let hash = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(branch_from_head(hash), Some(hash[..12].to_string()));
        assert_eq!(
            branch_from_head("ref: refs/heads/main"),
            Some("main".into())
        );
        assert_eq!(branch_from_head("gitdir: /repo/.git/worktrees/x"), None);
        assert_eq!(branch_from_head(""), None);
    }
}
