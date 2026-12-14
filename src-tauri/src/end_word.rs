//! Voice end-word detection for live streaming previews (#348).
//!
//! Only the tail of the stable committed prefix is inspected. The terminator
//! is left in the transcript; matching is case-insensitive and ignores
//! surrounding punctuation and quotes. CJK terminators match without a word
//! boundary when attached to preceding CJK text.

use std::collections::BTreeMap;

/// Minimum number of trailing whitespace-separated tokens inspected. Longer
/// configured terms widen the window dynamically so they can still match.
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

fn is_edge_punctuation(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '.' | ','
                | '!'
                | '?'
                | ';'
                | ':'
                | '…'
                | '。'
                | '、'
                | '，'
                | '！'
                | '？'
                | '；'
                | '：'
                | '"'
                | '\''
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '«'
                | '»'
                | '“'
                | '”'
                | '‘'
                | '’'
                | '„'
                | '‟'
                | '「'
                | '」'
                | '『'
                | '』'
                | '（'
                | '）'
        )
}

fn normalize(text: &str) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        let word = word.trim_matches(is_edge_punctuation);
        if word.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&word.to_lowercase());
    }
    out
}

fn tail_window(normalized: &str, max_tokens: usize) -> String {
    let words: Vec<&str> = normalized.split_whitespace().collect();
    let start = words.len().saturating_sub(max_tokens.max(1));
    words[start..].join(" ")
}

fn is_cjk_term(term: &str) -> bool {
    term.chars().any(is_cjk) && term.chars().all(|ch| is_cjk(ch) || ch.is_whitespace())
}

fn suffix_matches(candidate: &str, term: &str) -> bool {
    if term.is_empty() || !candidate.ends_with(term) {
        return false;
    }
    let prefix_len = candidate.len().saturating_sub(term.len());
    if prefix_len == 0 {
        return true;
    }
    let prev = candidate[..prefix_len].chars().next_back();
    if prev.is_none_or(|ch| !ch.is_alphanumeric()) {
        return true;
    }
    // CJK text is not space-delimited, so an all-CJK terminator may start
    // directly after another CJK character. Mixed-script terms still need
    // a real boundary.
    is_cjk_term(term) && prev.is_some_and(is_cjk)
}

/// Returns the matched terminator in the tail of `text`, if any.
/// When `language` is known only that language's list is consulted (with a
/// base-subtag fallback such as `zh-hans` -> `zh`); when it is unknown or
/// `auto`, all configured lists are checked.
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
    let check = |words: &[String]| -> Option<String> {
        let terms: Vec<String> = words
            .iter()
            .map(|term| normalize(term))
            .filter(|term| !term.is_empty())
            .collect();
        if terms.is_empty() {
            return None;
        }
        let max_tokens = terms
            .iter()
            .map(|term| term.split_whitespace().count())
            .max()
            .unwrap_or(TAIL_TOKENS)
            .max(TAIL_TOKENS);
        let candidate = tail_window(&normalized, max_tokens);
        terms
            .into_iter()
            .find(|term| suffix_matches(&candidate, term))
    };
    if let Some(language) = language {
        let language = language.trim().to_ascii_lowercase().replace('_', "-");
        if !language.is_empty() && language != "auto" {
            let base = language.split_once('-').map(|(base, _)| base);
            let words = end_words
                .get(&language)
                .or_else(|| base.and_then(|base| end_words.get(base)));
            return words.and_then(|words| check(words));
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
        map.insert(
            "zh".into(),
            vec!["完毕".into(), "以上".into(), "完了".into()],
        );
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
            detect("\"over.\"", &map, Some("en")),
            Some("over".to_string())
        );
        assert_eq!(
            detect("это готово", &map, Some("ru")),
            Some("готово".to_string())
        );
        assert_eq!(
            detect("«готово!»", &map, Some("ru")),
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
            detect("已经完毕。", &map, Some("zh")),
            Some("完毕".to_string())
        );
        assert_eq!(detect("完了！", &map, Some("zh")), Some("完了".to_string()));
        assert_eq!(
            detect("就这样以上", &map, Some("zh")),
            Some("以上".to_string())
        );
        assert_eq!(detect("完毕以后再说", &map, Some("zh")), None);
    }

    #[test]
    fn mixed_script_and_non_cjk_boundaries_stay_strict() {
        let map = words();
        assert_eq!(detect("abc完毕", &map, Some("zh")), None);
        assert_eq!(detect("x完毕", &map, Some("zh")), None);
        let mut mixed = BTreeMap::new();
        mixed.insert("en".into(), vec!["done完毕".into()]);
        assert_eq!(detect("已经done完毕", &mixed, Some("en")), None);
        assert_eq!(
            detect("ok!done完毕", &mixed, Some("en")),
            Some("done完毕".to_string())
        );
    }

    #[test]
    fn language_subtag_falls_back_to_base_language() {
        let map = words();
        assert_eq!(
            detect("已经完毕。", &map, Some("zh-Hans")),
            Some("完毕".to_string())
        );
        assert_eq!(
            detect("this is over", &map, Some("en-US")),
            Some("over".to_string())
        );
        assert_eq!(detect("this is over", &map, Some("ru-RU")), None);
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
    fn tail_window_is_bounded_but_widens_for_long_terms() {
        let mut map = BTreeMap::new();
        map.insert(
            "en".into(),
            vec!["one two three four five six".into(), "over".into()],
        );
        let long_phrase = "one two three four five six";
        assert_eq!(
            detect(long_phrase, &map, Some("en")),
            Some(long_phrase.to_string())
        );
        assert_eq!(
            detect("one two three four five six seven", &map, Some("en")),
            None
        );
        let with_tail = "alpha beta gamma delta epsilon zeta over";
        assert_eq!(
            detect(with_tail, &map, Some("en")),
            Some("over".to_string())
        );
        assert_eq!(TAIL_TOKENS, 5);
    }
}
