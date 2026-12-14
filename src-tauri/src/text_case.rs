//! Case-insensitive matching that keeps original byte offsets.
//!
//! `str::to_lowercase()` can change the byte length of a string (for example
//! `İ` expands to `i` + combining dot), so indices taken from a lowercased
//! copy must never be used to slice the original text. These helpers compare
//! character-by-character and return boundaries in the original string.

/// First case-insensitive occurrence of `needle` in `hay` at or after `from`.
pub(crate) fn find_ci(hay: &str, needle: &str, from: usize) -> Option<(usize, usize)> {
    let needle_chars: Vec<char> = needle.chars().collect();
    if needle_chars.is_empty() {
        return None;
    }
    let chars: Vec<(usize, char)> = hay
        .char_indices()
        .filter(|(index, _)| *index >= from)
        .collect();
    for start in 0..chars.len() {
        let mut cursor = start;
        let mut matched = true;
        for needle_char in &needle_chars {
            let Some((_, hay_char)) = chars.get(cursor) else {
                matched = false;
                break;
            };
            if !hay_char.to_lowercase().eq(needle_char.to_lowercase()) {
                matched = false;
                break;
            }
            cursor += 1;
        }
        if matched {
            let end = chars[cursor - 1].0 + chars[cursor - 1].1.len_utf8();
            return Some((chars[start].0, end));
        }
    }
    None
}

/// Last case-insensitive occurrence of `needle` in `hay`.
pub(crate) fn rfind_ci(hay: &str, needle: &str) -> Option<(usize, usize)> {
    let mut result = None;
    let mut from = 0usize;
    while let Some((start, end)) = find_ci(hay, needle, from) {
        result = Some((start, end));
        if end >= hay.len() {
            break;
        }
        from = end;
    }
    result
}

/// First whole-word case-insensitive occurrence of `needle`.
pub(crate) fn find_word_ci(hay: &str, needle: &str, from: usize) -> Option<(usize, usize)> {
    let needle_chars: Vec<char> = needle.chars().collect();
    if needle_chars.is_empty() {
        return None;
    }
    let chars: Vec<(usize, char)> = hay.char_indices().collect();
    for start in 0..chars.len() {
        if chars[start].0 < from {
            continue;
        }
        if start > 0 && chars[start - 1].1.is_alphanumeric() {
            continue;
        }
        let mut cursor = start;
        let mut matched = true;
        for needle_char in &needle_chars {
            let Some((_, hay_char)) = chars.get(cursor) else {
                matched = false;
                break;
            };
            if !hay_char.to_lowercase().eq(needle_char.to_lowercase()) {
                matched = false;
                break;
            }
            cursor += 1;
        }
        if !matched {
            continue;
        }
        if chars
            .get(cursor)
            .map(|(_, ch)| ch.is_alphanumeric())
            .unwrap_or(false)
        {
            continue;
        }
        let end = chars[cursor - 1].0 + chars[cursor - 1].1.len_utf8();
        return Some((chars[start].0, end));
    }
    None
}

/// Strip a case-insensitive prefix, returning the rest of the original string.
pub(crate) fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let mut iter = text.char_indices();
    for prefix_char in prefix.chars() {
        let (_, text_char) = iter.next()?;
        if !text_char.to_lowercase().eq(prefix_char.to_lowercase()) {
            return None;
        }
    }
    let end = iter.next().map(|(index, _)| index).unwrap_or(text.len());
    Some(&text[end..])
}

#[cfg(test)]
mod tests {
    use super::{find_ci, find_word_ci, rfind_ci, strip_prefix_ci};

    #[test]
    fn matches_map_back_to_original_offsets() {
        let text = "İİ посчитай 2+2";
        let (start, end) = find_word_ci(text, "посчитай", 0).expect("match");
        assert_eq!(&text[start..end], "посчитай");
    }

    #[test]
    fn word_boundaries_and_unicode_prefixes_are_safe() {
        let text = "İİ пересчитай и посчитай";
        let (start, end) = find_word_ci(text, "посчитай", 0).expect("match");
        assert_eq!(&text[start..end], "посчитай");
        assert!(find_word_ci(text, "считай", 0).is_none());
    }

    #[test]
    fn prefix_and_reverse_search_keep_boundaries() {
        let text = "İİ Ассистент: Привет";
        let rest = strip_prefix_ci("Ассистент: Привет", "ассистент").expect("prefix");
        assert_eq!(rest, ": Привет");
        let (start, end) = rfind_ci(text, "ассистент:").expect("marker");
        assert_eq!(&text[start..end], "Ассистент:");
        assert!(find_ci(text, "привет", 0).is_some());
    }
}
