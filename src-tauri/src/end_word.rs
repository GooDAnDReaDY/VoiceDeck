//! Voice end-word detection for live streaming previews (#348).
//!
//! Only the tail of the stable committed prefix is inspected. The terminator
//! is left in the transcript; matching is case-insensitive and ignores
//! trailing punctuation. CJK terminators match without a word boundary.

use std::collections::BTreeMap;

/// Number of trailing whitespace-separated tokens inspected.
pub(crate) const TAIL_TOKENS: usize = 5;

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x30ff
            | 0x3400..=0x4dbf
            | 0x4e00..=0x9fff
            | 0xac00..=0xd7af
            | 0xf900..=0xfaff
    )
}

fn normalize(text: &str) -> String {
    let trimmed = text
        .trim()
        .trim_end_matches(|c: char| {
            c.is_whitespace() || matches!(c, '.' | ',' | '!' | '?' | ';' | ':' | '…')
        })
        .to_lowercase();
    let mut out = String::new();
    for word in trimmed.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(
            word.trim_matches(|c: char| {
                matches!(c, '"' | '\'' | '(' | ')' | '[' | ']' | '«' | '»')
            }),
        );
    }
    out
}

fn tail_window(normalized: &str) -> String {
    let words: Vec<&str> = normalized.split_whitespace().collect();
    let start = words.len().saturating_sub(TAIL_TOKENS);
    words[start..].join(" ")
}

fn suffix_matches(candidate: &str, term: &str) -> bool {
    if term.is_empty() || !candidate.ends_with(term) {
        return false;
    }
    let prefix_len = candidate.len().saturating_sub(term.len());
    if prefix_len == 0 {
        return true;
    }
    if term.chars().any(is_cjk) {
        return true;
    }
    candidate[..prefix_len]
        .chars()
        .next_back()
        .map(|ch| !ch.is_alphanumeric())
        .unwrap_or(true)
}

/// Returns the matched terminator in the tail of `text`, if any.
/// When `language` is known only that language's list is consulted; when it
/// is unknown or `auto`, all configured lists are checked.
pub(crate) fn detect(
    text: &str,
    end_words: &BTreeMap<String, Vec<String>>,
    language: Option<&str>,
) -> Option<String> {
    if end_words.is_empty() {
        return None;
    }
    let normalized = normalize(text);
    if normalized.is_empty() {
        return None;
    }
    let candidate = tail_window(&normalized);
    let check = |words: &[String]| -> Option<String> {
        for term in words {
            let term = normalize(term);
            if suffix_matches(&candidate, &term) {
                return Some(term);
            }
        }
        None
    };
    if let Some(language) = language {
        let language = language.trim().to_ascii_lowercase();
        if !language.is_empty() && language != "auto" {
            return end_words.get(&language).and_then(|words| check(words));
        }
    }
    for words in end_words.values() {
        if let Some(found) = check(words) {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{detect, TAIL_TOKENS};
    use std::collections::BTreeMap;

    fn words() -> BTreeMap<String, Vec<String>> {
        let mut map = BTreeMap::new();
        map.insert("en".into(), vec!["over".into()]);
        map.insert("ru".into(), vec!["готово".into()]);
        map.insert("zh".into(), vec!["完毕".into(), "以上".into()]);
        map
    }

    #[test]
    fn matches_only_at_the_tail() {
        let map = words();
        assert_eq!(
            detect("готово, over", &map, Some("en")),
            Some("over".to_string())
        );
        assert_eq!(detect("let's go over the plan", &map, Some("en")), None);
        assert_eq!(detect("Over.", &map, Some("en")), Some("over".to_string()));
        assert_eq!(
            detect("это готово", &map, Some("ru")),
            Some("готово".to_string())
        );
    }

    #[test]
    fn cjk_terminators_match_without_spaces() {
        let map = words();
        assert_eq!(
            detect("已经完毕", &map, Some("zh")),
            Some("完毕".to_string())
        );
        assert_eq!(
            detect("就这样以上", &map, Some("zh")),
            Some("以上".to_string())
        );
        assert_eq!(detect("完毕以后再说", &map, Some("zh")), None);
    }

    #[test]
    fn empty_list_and_known_language_scope() {
        let empty = BTreeMap::new();
        assert_eq!(detect("over", &empty, Some("en")), None);
        let map = words();
        assert_eq!(detect("this is over", &map, Some("ru")), None);
        assert_eq!(detect("this is over", &map, None), Some("over".to_string()));
    }

    #[test]
    fn tail_window_is_bounded() {
        let mut map = BTreeMap::new();
        map.insert(
            "en".into(),
            vec!["one two three four five six".into(), "over".into()],
        );
        let long_phrase = "one two three four five six";
        assert_eq!(detect(long_phrase, &map, Some("en")), None);
        let with_tail = "alpha beta gamma delta epsilon zeta over";
        assert_eq!(
            detect(with_tail, &map, Some("en")),
            Some("over".to_string())
        );
        assert_eq!(TAIL_TOKENS, 5);
    }
}
