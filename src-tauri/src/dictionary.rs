//! Deterministic dictionary application (#355).
//!
//! Rules are matched only at whole-token boundaries for spacing scripts;
//! punctuation, internal symbols (`C++`, `Node.js`), hyphenated and multi-word
//! terms are preserved. Languages without spaces (CJK/Thai) match exact
//! substrings because they have no delimiter boundary. The longest rule wins
//! at a position; duplicates are collapsed case-insensitively; replacements
//! are reported as `DictionaryEdit` records for History/API consumers.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Separator between a canonical term and its `soundsLike` aliases inside
/// `custom_words` (for example `Docker <~ докер | доккер`).
pub const SOUNDSLIKE_SEP: &str = "<~";

/// Storage limit for one custom_words entry (term plus up to 16 aliases).
pub const MAX_ENTRY_CHARS: usize = 1024;
pub const MAX_TERM_CHARS: usize = 80;
pub const MAX_ALIAS_CHARS: usize = 48;
pub const MAX_SOUNDS_LIKE: usize = 16;
pub const MAX_REPLACEMENT_HEARD_CHARS: usize = 120;
pub const MAX_REPLACEMENT_WRITE_CHARS: usize = 80;

/// One parsed `custom_words` entry (#358).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParsedEntry {
    /// Canonical term with optional mishearing variants.
    Term {
        term: String,
        sounds_like: Vec<String>,
    },
    /// Phrase replacement; an empty `write` deletes the heard phrase.
    Replacement { heard: String, write: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DictionaryEdit {
    /// Preferred replacement term from the user's dictionary.
    pub term: String,
    /// Character offsets in the returned text (`end` exclusive).
    pub start: usize,
    pub end: usize,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Default)]
pub struct DictionaryApplication {
    pub text: String,
    pub edits: Vec<DictionaryEdit>,
}

#[derive(Clone)]
struct Rule {
    term: String,
    pattern: Vec<char>,
    order: usize,
    fuzzy: bool,
}

/// Everyday words a `soundsLike` alias must never overwrite unless the user
/// wrote an explicit `heard => write` replacement (#358). Keeps ordinary
/// speech safe when an ASR mishears a common word like a rare term.
const GUARD_WORDS: &[&str] = &[
    "мир",
    "дом",
    "кот",
    "код",
    "ток",
    "тест",
    "дата",
    "файл",
    "слово",
    "дело",
    "время",
    "день",
    "год",
    "человек",
    "работа",
    "город",
    "друг",
    "окно",
    "стол",
    "стул",
    "книга",
    "письмо",
    "число",
    "имя",
    "путь",
    "шаг",
    "раз",
    "два",
    "три",
    "глаз",
    "рука",
    "нога",
    "вода",
    "огонь",
    "земля",
    "небо",
    "ночь",
    "утро",
    "вечер",
    "доктор",
    "врач",
    "учитель",
    "мастер",
    "урок",
    "the",
    "and",
    "for",
    "not",
    "you",
    "are",
    "this",
    "that",
    "with",
    "from",
    "have",
    "will",
    "word",
    "data",
    "file",
    "test",
    "code",
    "time",
    "day",
    "work",
    "home",
    "car",
    "cat",
    "dog",
    "box",
    "set",
    "get",
    "put",
    "key",
    "end",
    "new",
    "old",
    "one",
    "two",
    "run",
    "app",
    "use",
    "make",
    "take",
    "give",
    "come",
    "look",
    "name",
    "line",
    "text",
    "page",
    "note",
    "list",
    "call",
    "move",
    "play",
    "case",
    "part",
    "hand",
    "high",
    "long",
    "good",
    "year",
    "week",
    "room",
    "book",
    "door",
    "road",
    "tree",
    "blue",
    "red",
    "sun",
    "map",
    "plan",
    "form",
    "item",
    "user",
    "type",
    "size",
    "rate",
    "open",
    "read",
    "send",
    "show",
    "edit",
    "save",
    "load",
    "link",
    "site",
    "bank",
    "card",
    "mail",
    "news",
    "post",
    "chat",
    "team",
    "task",
    "cost",
    "tax",
    "law",
    "art",
    "job",
];

/// Whether `word` is a protected everyday word for `soundsLike` replacement.
pub fn is_guard_word(word: &str) -> bool {
    let normalized = word.trim().to_lowercase().replace('ё', "е");
    GUARD_WORDS.contains(&normalized.as_str())
}

/// Parse one custom_words entry (#358).
///
/// * `Term <~ alias | alias` — canonical term with `soundsLike` variants.
/// * `heard => write` — explicit replacement; empty `write` deletes.
/// * `Term` — plain preferred term (legacy).
pub fn parse_entry(entry: &str) -> Option<ParsedEntry> {
    let entry = entry.trim();
    if entry.is_empty() {
        return None;
    }
    if let Some((source, target)) = entry.split_once("=>") {
        let heard = source.trim();
        let write = target.trim();
        if heard.is_empty() || heard.contains("=>") || write.contains("=>") {
            return None;
        }
        return Some(ParsedEntry::Replacement {
            heard: heard.to_string(),
            write: write.to_string(),
        });
    }
    if let Some((term, aliases)) = entry.split_once(SOUNDSLIKE_SEP) {
        let term = term.trim();
        if term.is_empty() {
            return None;
        }
        let mut sounds_like: Vec<String> = Vec::new();
        for alias in aliases.split('|') {
            let alias = alias.trim();
            if alias.is_empty() || alias.chars().count() > MAX_ALIAS_CHARS {
                continue;
            }
            if !sounds_like
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(alias))
            {
                sounds_like.push(alias.to_string());
            }
            if sounds_like.len() >= MAX_SOUNDS_LIKE {
                break;
            }
        }
        if sounds_like.is_empty() {
            return None;
        }
        return Some(ParsedEntry::Term {
            term: term.to_string(),
            sounds_like,
        });
    }
    Some(ParsedEntry::Term {
        term: entry.to_string(),
        sounds_like: Vec::new(),
    })
}

/// Encode a canonical term and its aliases into one custom_words entry.
pub fn format_term_entry(term: &str, sounds_like: &[String]) -> String {
    if sounds_like.is_empty() {
        term.to_string()
    } else {
        format!("{term} {SOUNDSLIKE_SEP} {}", sounds_like.join(" | "))
    }
}

/// Encode a replacement (empty `write` keeps the trailing `=>` deletion form).
pub fn format_replacement_entry(heard: &str, write: &str) -> String {
    if write.is_empty() {
        format!("{heard} =>")
    } else {
        format!("{heard} => {write}")
    }
}

/// Terms sent to the ASR model for decode-time biasing (#358).
///
/// Strength is controlled by the caller:
/// * `off` — nothing is sent;
/// * `normal` — canonical terms that are not everyday guard words, capped at
///   64 terms;
/// * `strong` — all canonical terms including guard words, capped at 128.
///
/// Replacement rules stay deterministic post-processing only.
pub fn decode_terms(words: &[String], strength: &str) -> Vec<String> {
    let strength = match strength {
        "off" => return Vec::new(),
        "strong" => "strong",
        _ => "normal",
    };
    let limit = if strength == "strong" { 128 } else { 64 };
    let mut out: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for entry in words {
        let Some(ParsedEntry::Term { term, .. }) = parse_entry(entry) else {
            continue;
        };
        if strength == "normal" && (is_guard_word(&term) || term.chars().count() < 2) {
            continue;
        }
        if seen.insert(term.to_lowercase()) {
            out.push(term);
        }
        if out.len() >= limit {
            break;
        }
    }
    out
}

/// Plain vocabulary terms forwarded to the ASR model (normal strength).
pub fn asr_vocabulary(words: &[String]) -> Vec<String> {
    decode_terms(words, "normal")
}

/// Drop vocabulary for models whose GGUF does not advertise the vocabulary
/// feature (for example GigaAM has no prompt/biasing slot in transcribe.cpp).
pub fn vocabulary_for_model(supports_vocabulary: bool, terms: Vec<String>) -> Vec<String> {
    if supports_vocabulary {
        terms
    } else {
        Vec::new()
    }
}

/// Parse one custom_words entry as a `(source, target)` pair for legacy
/// history/merge code. Terms and `soundsLike` entries map to `(term, term)`;
/// `heard => write` keeps an empty `write` for deletion rules.
pub fn parse_rule_entry(entry: &str) -> Option<(String, String)> {
    match parse_entry(entry)? {
        ParsedEntry::Replacement { heard, write } => Some((heard, write)),
        ParsedEntry::Term { term, .. } => Some((term.clone(), term)),
    }
}

fn lower_char(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn is_no_space_script(c: char) -> bool {
    matches!(
        c as u32,
        0x0E00..=0x0E7F // Thai
            | 0x0E80..=0x0EFF // Lao
            | 0x1000..=0x109F // Myanmar
            | 0x1780..=0x17FF // Khmer
            | 0x3040..=0x30FF // Hiragana/Katakana
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0xAC00..=0xD7AF // Hangul
    )
}

/// A word character for boundary checks. CJK/Thai characters are treated as
/// boundary-friendly because those scripts do not separate words with spaces.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() && !is_no_space_script(c)
}

fn is_latin(s: &str) -> bool {
    s.chars()
        .all(|c| c.is_ascii_alphabetic() || c.is_ascii_digit() || c == '-' || c == '_' || c == '.')
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

fn push_rule(rules: &mut Vec<Rule>, pattern: &str, term: &str, fuzzy: bool, order: usize) {
    let pattern: Vec<char> = pattern.chars().map(lower_char).collect();
    if pattern.is_empty() || rules.iter().any(|existing| existing.pattern == pattern) {
        return;
    }
    rules.push(Rule {
        term: term.to_string(),
        pattern,
        order,
        fuzzy,
    });
}

fn build_rules(words: &[String]) -> Vec<Rule> {
    let mut rules: Vec<Rule> = Vec::new();
    for (order, word) in words.iter().enumerate() {
        let Some(parsed) = parse_entry(word) else {
            continue;
        };
        match parsed {
            ParsedEntry::Replacement { heard, write } => {
                push_rule(&mut rules, &heard, &write, false, order);
            }
            ParsedEntry::Term { term, sounds_like } => {
                let fuzzy = !term.contains(char::is_whitespace)
                    && is_latin(&term.to_lowercase())
                    && term.chars().count() >= 6;
                push_rule(&mut rules, &term, &term, fuzzy, order);
                let term_lower = term.to_lowercase();
                for alias in sounds_like {
                    if is_guard_word(&alias) && alias.to_lowercase() != term_lower {
                        continue;
                    }
                    if alias.chars().count() < 2 {
                        continue;
                    }
                    push_rule(&mut rules, &alias, &term, false, order);
                }
            }
        }
    }
    rules.sort_by(|a, b| {
        b.pattern
            .len()
            .cmp(&a.pattern.len())
            .then(a.order.cmp(&b.order))
    });
    rules
}

fn boundary_ok(chars: &[char], start: usize, end: usize) -> bool {
    let before_ok = start == 0 || !is_word_char(chars[start - 1]);
    let after_ok = end >= chars.len() || !is_word_char(chars[end]);
    before_ok && after_ok
}

fn matches_at(chars: &[char], start: usize, rule: &Rule) -> bool {
    let end = start + rule.pattern.len();
    if end > chars.len() {
        return false;
    }
    if chars[start..end]
        .iter()
        .zip(rule.pattern.iter())
        .any(|(text, expected)| lower_char(*text) != *expected)
    {
        return false;
    }
    boundary_ok(chars, start, end)
}

#[derive(Clone, Debug)]
struct DiffToken {
    text: String,
    start: usize,
    end: usize,
}

fn tokenize_for_diff(text: &str) -> Vec<DiffToken> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        let (start, ch) = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch.is_alphanumeric() || ch == '_' {
            let mut j = i;
            let mut end = start + ch.len_utf8();
            while j < chars.len() {
                let (_, current) = chars[j];
                if current.is_alphanumeric() || current == '_' {
                    end = chars[j].0 + current.len_utf8();
                    j += 1;
                    continue;
                }
                if matches!(current, '.' | '-' | '+' | '#' | '\'' | '’')
                    && chars
                        .get(j + 1)
                        .is_some_and(|(_, next)| next.is_alphanumeric())
                {
                    end = chars[j].0 + current.len_utf8();
                    j += 1;
                    continue;
                }
                break;
            }
            tokens.push(DiffToken {
                text: text[start..end].to_string(),
                start,
                end,
            });
            i = j;
        } else {
            let end = start + ch.len_utf8();
            tokens.push(DiffToken {
                text: text[start..end].to_string(),
                start,
                end,
            });
            i += 1;
        }
    }
    tokens
}

/// Turn a manual History edit into phrase-replacement rules (`было => стало`).
///
/// Token-level LCS isolates each changed span, so multiple corrections in one
/// entry produce separate rules and unchanged sentence punctuation stays out
/// of the patterns.
pub fn derive_correction_rules(old: &str, new: &str) -> Vec<String> {
    const MAX_TOKENS: usize = 1200;
    const MAX_RULES: usize = 12;
    let old_tokens = tokenize_for_diff(old);
    let new_tokens = tokenize_for_diff(new);
    if old_tokens.is_empty()
        || new_tokens.is_empty()
        || old_tokens.len() > MAX_TOKENS
        || new_tokens.len() > MAX_TOKENS
    {
        return Vec::new();
    }
    let n = old_tokens.len();
    let m = new_tokens.len();
    let width = m + 1;
    let mut dp = vec![0u32; (n + 1) * width];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i * width + j] = if old_tokens[i].text == new_tokens[j].text {
                dp[(i + 1) * width + j + 1] + 1
            } else {
                dp[(i + 1) * width + j].max(dp[i * width + j + 1])
            };
        }
    }
    let mut rules: Vec<String> = Vec::new();
    let mut push_gap = |old_start: usize, old_end: usize, new_start: usize, new_end: usize| {
        if old_start >= old_end || new_start >= new_end || rules.len() >= MAX_RULES {
            return;
        }
        let from = old[old_tokens[old_start].start..old_tokens[old_end - 1].end].trim();
        let to = new[new_tokens[new_start].start..new_tokens[new_end - 1].end].trim();
        if from.is_empty()
            || to.is_empty()
            || from == to
            || from.chars().count() > 120
            || to.chars().count() > 80
            || from.contains('\n')
            || to.contains('\n')
            || !from.chars().any(char::is_alphanumeric)
        {
            return;
        }
        // Must fit sync's custom_words entry cap (SYNC_MAX_WORD_LEN = 64).
        let rule = format!("{from} => {to}");
        if rule.chars().count() > 64 {
            return;
        }
        if !rules.iter().any(|existing| {
            parse_rule_entry(existing)
                .is_some_and(|(source, _)| source.to_lowercase() == from.to_lowercase())
        }) {
            rules.push(rule);
        }
    };
    let mut i = 0usize;
    let mut j = 0usize;
    let mut old_gap_start = 0usize;
    let mut new_gap_start = 0usize;
    while i < n && j < m {
        if old_tokens[i].text == new_tokens[j].text {
            if old_gap_start < i || new_gap_start < j {
                push_gap(old_gap_start, i, new_gap_start, j);
            }
            i += 1;
            j += 1;
            old_gap_start = i;
            new_gap_start = j;
        } else if dp[(i + 1) * width + j] >= dp[i * width + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    if old_gap_start < n || new_gap_start < m {
        push_gap(old_gap_start, n, new_gap_start, m);
    }
    rules
}

/// Apply dictionary rules to finished text and return the edits that changed it.
pub fn apply(text: &str, custom_words: &[String], threshold: f32) -> DictionaryApplication {
    let threshold = threshold.clamp(0.05, 0.5);
    let rules = build_rules(custom_words);
    if rules.is_empty() || text.is_empty() {
        return DictionaryApplication {
            text: text.to_string(),
            edits: Vec::new(),
        };
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut out_chars = 0usize;
    let mut edits: Vec<DictionaryEdit> = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        // Exact / multi-word / punctuation / CJK rules first, longest first.
        let mut matched: Option<(usize, &Rule)> = None;
        for rule in &rules {
            if matches_at(&chars, i, rule) {
                matched = Some((rule.pattern.len(), rule));
                break;
            }
        }
        if let Some((len, rule)) = matched {
            let before: String = chars[i..i + len].iter().collect();
            if rule.term.is_empty() {
                // Deletion rule (`heard =>`): remove the phrase and collapse
                // one adjacent space so "убери мусор отсюда" stays readable.
                edits.push(DictionaryEdit {
                    term: String::new(),
                    start: out_chars,
                    end: out_chars,
                    before,
                    after: String::new(),
                });
                let mut next_i = i + len;
                if (out.is_empty() || out.ends_with(' ')) && chars.get(next_i) == Some(&' ') {
                    next_i += 1;
                }
                i = next_i;
                continue;
            }
            if before != rule.term {
                edits.push(DictionaryEdit {
                    term: rule.term.clone(),
                    start: out_chars,
                    end: out_chars + rule.term.chars().count(),
                    before,
                    after: rule.term.clone(),
                });
            }
            out.push_str(&rule.term);
            out_chars += rule.term.chars().count();
            i += len;
            continue;
        }
        // Fuzzy correction applies only to a complete Latin word (>= 6 chars),
        // preserving leading/trailing punctuation and never touching Cyrillic.
        let at_token_start = i == 0 || !is_word_char(chars[i - 1]);
        if at_token_start {
            let mut token_end = i;
            while token_end < chars.len() && !chars[token_end].is_whitespace() {
                token_end += 1;
            }
            let token: String = chars[i..token_end].iter().collect();
            let lead_len = token.chars().take_while(|c| !c.is_alphanumeric()).count();
            let trail_len = token
                .chars()
                .rev()
                .take_while(|c| !c.is_alphanumeric())
                .count();
            let token_chars: Vec<char> = token.chars().collect();
            let core_end = token_chars.len().saturating_sub(trail_len);
            if let Some(core_chars) = token_chars.get(lead_len..core_end) {
                let core: String = core_chars.iter().collect();
                let core_lower = core.to_lowercase();
                if core_lower.chars().count() >= 6 && is_latin(&core_lower) {
                    let mut replacement: Option<&Rule> = None;
                    for rule in &rules {
                        if !rule.fuzzy {
                            continue;
                        }
                        let term_lower = rule.term.to_lowercase();
                        if core_lower.chars().next() != term_lower.chars().next() {
                            continue;
                        }
                        let dist = levenshtein(&core_lower, &term_lower);
                        let span =
                            core_lower.chars().count().max(term_lower.chars().count()) as f32;
                        if dist > 0 && dist as f32 / span.max(1.0) <= threshold {
                            replacement = Some(rule);
                            break;
                        }
                    }
                    if let Some(rule) = replacement {
                        let lead: String = token_chars[..lead_len].iter().collect();
                        let trail: String = token_chars[core_end..].iter().collect();
                        let before = core.clone();
                        let after = rule.term.clone();
                        let replacement_text = format!("{lead}{after}{trail}");
                        let start = out_chars;
                        let after_chars = replacement_text.chars().count();
                        if before != after {
                            edits.push(DictionaryEdit {
                                term: rule.term.clone(),
                                start,
                                end: start + after_chars,
                                before: token.clone(),
                                after: replacement_text.clone(),
                            });
                        }
                        out.push_str(&replacement_text);
                        out_chars += after_chars;
                        i = token_end;
                        continue;
                    }
                }
            }
        }
        out.push(chars[i]);
        out_chars += 1;
        i += 1;
    }
    DictionaryApplication { text: out, edits }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn whole_token_replacement_preserves_punctuation_and_quotes() {
        let w = words(&["VoiceDeck"]);
        let a = apply("run \"voicedeck\", then voicedeck.", &w, 0.18);
        assert_eq!(a.text, "run \"VoiceDeck\", then VoiceDeck.");
        assert_eq!(a.edits.len(), 2);
        assert_eq!(a.edits[0].before, "voicedeck");
        assert_eq!(a.edits[0].after, "VoiceDeck");
    }

    #[test]
    fn substring_and_partial_tokens_are_not_replaced() {
        let w = words(&["Deck"]);
        let a = apply("deckhouse on the deck.", &w, 0.18);
        assert_eq!(a.text, "deckhouse on the Deck.");
        assert_eq!(a.edits.len(), 1);
    }

    #[test]
    fn hyphenated_and_symbol_terms_match_whole() {
        let w = words(&["C++", "Node.js", "visual-studio-code"]);
        let a = apply("use c++ and node.js, then visual-studio-code.", &w, 0.18);
        assert_eq!(a.text, "use C++ and Node.js, then visual-studio-code.");
        assert_eq!(a.edits.len(), 2);
        // A symbol term does not eat a following word.
        let b = apply("c++builder", &w, 0.18);
        assert_eq!(b.text, "c++builder");
        assert!(b.edits.is_empty());
    }

    #[test]
    fn multi_word_rules_and_longest_match_win() {
        let w = words(&["Visual Studio", "Visual Studio Code"]);
        let a = apply("open visual studio code now", &w, 0.18);
        assert_eq!(a.text, "open Visual Studio Code now");
        let b = apply("open visual studio now", &w, 0.18);
        assert_eq!(b.text, "open Visual Studio now");
    }

    #[test]
    fn fuzzy_latin_only_and_idempotent() {
        let w = words(&["Voicedeck"]);
        assert_eq!(apply("voicedek", &w, 0.18).text, "Voicedeck");
        assert_eq!(apply("voicedek", &w, 0.05).text, "voicedek");
        let ru = words(&["Айфон"]);
        assert_eq!(apply("айфан", &ru, 0.5).text, "айфан");
        let once = apply("voicedek", &w, 0.18);
        let twice = apply(&once.text, &w, 0.18);
        assert_eq!(twice.text, "Voicedeck");
        assert!(twice.edits.is_empty());
    }

    #[test]
    fn fuzzy_word_after_punctuation_without_space_is_corrected() {
        let w = words(&["Voicedeck"]);
        assert_eq!(apply("привет—voicedek", &w, 0.18).text, "привет—Voicedeck");
    }

    #[test]
    fn cjk_term_matches_without_spaces() {
        let w = words(&["语音台"]);
        let rules = build_rules(&w);
        let chars: Vec<char> = "打开语音台设置".chars().collect();
        assert!(matches_at(&chars, 2, &rules[0]));
        let a = apply("打开语音台设置", &w, 0.18);
        assert_eq!(a.text, "打开语音台设置");
        assert!(a.edits.is_empty());
    }

    #[test]
    fn explicit_pair_rules_replace_phrases_case_insensitively() {
        let w = words(&[
            "Config YAML => config.yaml",
            "cleanup int 8 => cleanup_int8.onnx",
            "мят 5 5 5 => Мята 55",
        ]);
        let a = apply(
            "Проверь файл config yaml и открой cleanup int 8, пароль мят 5 5 5.",
            &w,
            0.18,
        );
        assert_eq!(
            a.text,
            "Проверь файл config.yaml и открой cleanup_int8.onnx, пароль Мята 55."
        );
        assert_eq!(a.edits.len(), 3);
        let twice = apply(&a.text, &w, 0.18);
        assert_eq!(twice.text, a.text);
        assert!(twice.edits.is_empty());
    }

    #[test]
    fn explicit_pair_needs_word_boundaries() {
        let w = words(&["Config YAML => config.yaml"]);
        assert_eq!(
            apply("SuperConfig YAML и Config YAML.", &w, 0.18).text,
            "SuperConfig YAML и config.yaml."
        );
    }

    #[test]
    fn derive_correction_rules_isolates_changes_and_punctuation() {
        let old = "Проверь файл Config YAML и отправь отчёт.";
        let new = "Проверь файл config.yaml и отправь отчёт.";
        assert_eq!(
            derive_correction_rules(old, new),
            vec!["Config YAML => config.yaml".to_string()]
        );
        let old = "Открой файл Cleanup int 8 и проверь ветку Cleanup Runtime.";
        let new = "Открой файл cleanup_int8.onnx и проверь ветку cleanup-runtime.";
        assert_eq!(
            derive_correction_rules(old, new),
            vec![
                "Cleanup int 8 => cleanup_int8.onnx".to_string(),
                "Cleanup Runtime => cleanup-runtime".to_string(),
            ]
        );
        let old = "Запиши, что пароль от Wi-Fi мят 5 5 5, телефон офиса.";
        let new = "Запиши, что пароль от Wi-Fi Мята 55, телефон офиса.";
        assert_eq!(
            derive_correction_rules(old, new),
            vec!["мят 5 5 5 => Мята 55".to_string()]
        );
    }

    #[test]
    fn derive_correction_rules_skips_unchanged_or_unusable_edits() {
        assert!(derive_correction_rules("текст", "текст").is_empty());
        assert!(derive_correction_rules("", "текст").is_empty());
        assert!(derive_correction_rules("текст.", "текст").is_empty());
    }

    #[test]
    fn asr_vocabulary_excludes_replacement_pairs() {
        let all = words(&["Voicedeck", "Config YAML => config.yaml", "  ", "Node.js"]);
        assert_eq!(asr_vocabulary(&all), words(&["Voicedeck", "Node.js"]));
    }

    #[test]
    fn sounds_like_replaces_aliases_with_boundaries_and_morphology() {
        let w = words(&["Docker <~ докер | доккер"]);
        let a = apply("Открой докер, проверь доккер и докеры.", &w, 0.18);
        assert_eq!(a.text, "Открой Docker, проверь Docker и докеры.");
        assert_eq!(a.edits.len(), 2);
        let twice = apply(&a.text, &w, 0.18);
        assert_eq!(twice.text, a.text);
        assert!(twice.edits.is_empty());
    }

    #[test]
    fn sounds_like_cjk_matches_without_spaces_and_keeps_punctuation() {
        let w = words(&["语音台 <~ 语音泰"]);
        let a = apply("打开语音泰设置", &w, 0.18);
        assert_eq!(a.text, "打开语音台设置");
    }

    #[test]
    fn sounds_like_guard_keeps_common_words_but_explicit_replacement_wins() {
        let w = words(&["Docker <~ доктор"]);
        let a = apply("Вызови доктор сегодня", &w, 0.18);
        assert_eq!(a.text, "Вызови доктор сегодня");
        assert!(a.edits.is_empty());

        let explicit = words(&["доктор => Доктор"]);
        assert_eq!(
            apply("Вызови доктор сегодня", &explicit, 0.18).text,
            "Вызови Доктор сегодня"
        );
    }

    #[test]
    fn empty_replacement_deletes_phrase_and_collapses_space() {
        let w = words(&["мусор =>"]);
        let a = apply("убери мусор отсюда", &w, 0.18);
        assert_eq!(a.text, "убери отсюда");
        assert_eq!(a.edits.len(), 1);
        assert_eq!(a.edits[0].after, "");
        let twice = apply(&a.text, &w, 0.18);
        assert_eq!(twice.text, a.text);
        assert!(twice.edits.is_empty());
    }

    #[test]
    fn parse_entry_handles_terms_aliases_replacements_and_bad_input() {
        assert_eq!(
            parse_entry("Docker <~ докер | доккер"),
            Some(ParsedEntry::Term {
                term: "Docker".into(),
                sounds_like: vec!["докер".into(), "доккер".into()],
            })
        );
        assert_eq!(
            parse_entry("мусор =>"),
            Some(ParsedEntry::Replacement {
                heard: "мусор".into(),
                write: String::new(),
            })
        );
        assert_eq!(
            parse_entry("Docker <~ |"),
            None,
            "empty soundsLike list is unusable"
        );
        assert_eq!(parse_entry("  => x"), None);
        assert_eq!(parse_entry(""), None);
    }

    #[test]
    fn decode_terms_respects_strength_guard_and_replacement_exclusion() {
        let all = words(&[
            "Voicedeck <~ войсдек",
            "Мир",
            "код",
            "Config YAML => config.yaml",
            "A",
        ]);
        assert!(decode_terms(&all, "off").is_empty());
        assert_eq!(decode_terms(&all, "normal"), words(&["Voicedeck"]));
        assert_eq!(
            decode_terms(&all, "strong"),
            words(&["Voicedeck", "Мир", "код", "A"])
        );
        assert_eq!(
            vocabulary_for_model(false, decode_terms(&all, "strong")),
            Vec::<String>::new()
        );
        assert_eq!(
            vocabulary_for_model(true, decode_terms(&all, "normal")),
            words(&["Voicedeck"])
        );
    }
}
