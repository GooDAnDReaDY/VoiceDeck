//! Deterministic dictionary application (#355).
//!
//! Rules are matched only at whole-token boundaries for spacing scripts;
//! punctuation, internal symbols (`C++`, `Node.js`), hyphenated and multi-word
//! terms are preserved. Languages without spaces (CJK/Thai) match exact
//! substrings because they have no delimiter boundary. The longest rule wins
//! at a position; duplicates are collapsed case-insensitively; replacements
//! are reported as `DictionaryEdit` records for History/API consumers.

use serde::{Deserialize, Serialize};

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
    lower: Vec<char>,
    order: usize,
    fuzzy: bool,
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

fn build_rules(words: &[String]) -> Vec<Rule> {
    let mut rules: Vec<Rule> = Vec::new();
    for (order, word) in words.iter().enumerate() {
        let term = word.trim().to_string();
        if term.is_empty() {
            continue;
        }
        let lower = term.chars().map(lower_char).collect::<Vec<char>>();
        if rules.iter().any(|existing| existing.lower == lower) {
            continue;
        }
        let fuzzy = !term.chars().any(char::is_whitespace)
            && is_latin(&term.to_lowercase())
            && term.chars().count() >= 6;
        rules.push(Rule {
            term,
            lower,
            order,
            fuzzy,
        });
    }
    rules.sort_by(|a, b| {
        b.lower
            .len()
            .cmp(&a.lower.len())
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
    let end = start + rule.lower.len();
    if end > chars.len() {
        return false;
    }
    if chars[start..end]
        .iter()
        .zip(rule.lower.iter())
        .any(|(text, expected)| lower_char(*text) != *expected)
    {
        return false;
    }
    boundary_ok(chars, start, end)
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
                matched = Some((rule.lower.len(), rule));
                break;
            }
        }
        if let Some((len, rule)) = matched {
            let before: String = chars[i..i + len].iter().collect();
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
}
