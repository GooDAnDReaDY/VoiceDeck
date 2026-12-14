//! Cleanup-skip policy (#323): short dictations on models that already
//! produce punctuation and capitalization skip the extra LLM polish call.
//! The decision is pure and covered by a table test; unknown model metadata
//! is treated as "does not punctuate" so cleanup still runs.

pub(crate) const DEFAULT_MAX_CHARS: usize = 80;

/// Returns the skip reason when all three conditions hold:
/// the rule is enabled, the active model declares punctuation and
/// capitalization, and the trimmed text is shorter than `max_chars`.
pub(crate) fn skip_reason(
    text: &str,
    capabilities: Option<(bool, bool)>,
    enabled: bool,
    max_chars: usize,
) -> Option<&'static str> {
    if !enabled {
        return None;
    }
    let (punctuation, capitalization) = capabilities?;
    if !punctuation || !capitalization {
        return None;
    }
    let chars = text.trim().chars().count();
    if chars == 0 || chars >= max_chars {
        return None;
    }
    Some("capability_short_text")
}

/// Heuristic warning when skipped text does not look punctuated or cased
/// despite the catalog claiming the model does both. It never re-runs the
/// model; the warning is stored with the history entry for diagnosis.
pub(crate) fn quality_warning(text: &str) -> Option<&'static str> {
    let trimmed = text.trim();
    if trimmed.chars().count() < 12 {
        return None;
    }
    let has_punctuation = trimmed.chars().any(is_punctuation);
    if !has_punctuation {
        return Some("missing-punctuation");
    }
    if missing_capitalization(trimmed) {
        return Some("missing-capitalization");
    }
    None
}

fn is_punctuation(c: char) -> bool {
    matches!(
        c,
        '.' | '!'
            | '?'
            | ','
            | ';'
            | ':'
            | '…'
            | '—'
            | '–'
            | '。'
            | '、'
            | '，'
            | '！'
            | '？'
            | '；'
            | '：'
            | '،'
            | '؛'
            | '؟'
            | '٫'
            | '٬'
    )
}

fn missing_capitalization(text: &str) -> bool {
    let Some((start, first)) = text.char_indices().find(|(_, c)| c.is_alphabetic()) else {
        return false;
    };
    if !first.is_lowercase() {
        return false;
    }
    // Preserve intentional mixed-case names such as iPhone/eBay.
    let word: Vec<char> = text[start..]
        .chars()
        .take_while(|c| c.is_alphabetic() || matches!(c, '\'' | '-'))
        .collect();
    !word.iter().skip(1).any(|c| c.is_uppercase())
}

#[cfg(test)]
mod tests {
    use super::{quality_warning, skip_reason};

    #[test]
    fn skip_requires_capability_length_and_enabled_rule() {
        let caps = Some((true, true));
        assert_eq!(
            skip_reason("привет, мир.", caps, true, 80),
            Some("capability_short_text")
        );
        assert_eq!(skip_reason("коротко", Some((false, true)), true, 80), None);
        assert_eq!(skip_reason("коротко", Some((true, false)), true, 80), None);
        assert_eq!(skip_reason("коротко", None, true, 80), None);
        assert_eq!(skip_reason("коротко", caps, false, 80), None);
        assert_eq!(skip_reason("   ", caps, true, 80), None);
    }

    #[test]
    fn threshold_is_strictly_shorter_than_the_limit() {
        let caps = Some((true, true));
        let at_limit = "a".repeat(80);
        let below = "a".repeat(79);
        assert_eq!(skip_reason(&at_limit, caps, true, 80), None);
        assert_eq!(
            skip_reason(&below, caps, true, 80),
            Some("capability_short_text")
        );
        assert_eq!(skip_reason("short", caps, true, 0), None);
    }

    #[test]
    fn quality_warning_detects_missing_punctuation_or_case() {
        assert_eq!(
            quality_warning("привет мир как дела"),
            Some("missing-punctuation")
        );
        assert_eq!(
            quality_warning("привет, мир как дела."),
            Some("missing-capitalization")
        );
        assert_eq!(
            quality_warning("\"привет, мир как дела.\""),
            Some("missing-capitalization")
        );
        assert_eq!(quality_warning("Привет, мир."), None);
        assert_eq!(quality_warning("iPhone работает отлично."), None);
        assert_eq!(quality_warning("Коротко"), None);
    }

    #[test]
    fn quality_warning_recognizes_unicode_punctuation() {
        assert_eq!(quality_warning("你好，世界。今天天气很好。"), None);
        assert_eq!(quality_warning("مرحبا، كيف حالك اليوم؟"), None);
        assert_eq!(
            quality_warning("你好世界今天天气很好啊真的很好"),
            Some("missing-punctuation")
        );
    }
}
