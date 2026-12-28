//! Deterministic spelling guard (#467).
//!
//! Only a closed list of unambiguous, all-lowercase Russian misspellings is
//! corrected. Context-dependent choices (`тся`/`ться`, `не`, `о`/`ё`, one or
//! two `н` in participles), generic morphology and names stay untouched, and
//! capitalized tokens are never changed so proper names survive. User
//! dictionary rules are applied after this layer and can protect any token.

/// Unambiguous lowercase spelling pairs: `(wrong, right)`.
///
/// The list deliberately stays closed and small: a generic Russian speller
/// would rewrite rare words and names that dictation commonly carries.
const FIXES: &[(&str, &str)] = &[
    ("безветреный", "безветренный"),
    ("божествено", "божественно"),
    ("божественый", "божественный"),
    ("будующем", "будущем"),
    ("ветренный", "ветреный"),
    ("деревяный", "деревянный"),
    ("драгоценый", "драгоценный"),
    ("длиный", "длинный"),
    ("естествено", "естественно"),
    ("естественый", "естественный"),
    ("жызнь", "жизнь"),
    ("здраствуй", "здравствуй"),
    ("здраствуйте", "здравствуйте"),
    ("искусствено", "искусственно"),
    ("искусственый", "искусственный"),
    ("истино", "истинно"),
    ("истиный", "истинный"),
    ("лесница", "лестница"),
    ("машына", "машина"),
    ("медлено", "медленно"),
    ("медленый", "медленный"),
    ("нечаяно", "нечаянно"),
    ("нечаяный", "нечаянный"),
    ("неожидано", "неожиданно"),
    ("неожиданый", "неожиданный"),
    ("обветреный", "обветренный"),
    ("оловяный", "оловянный"),
    ("ответствено", "ответственно"),
    ("ответственый", "ответственный"),
    ("пожалуста", "пожалуйста"),
    ("постояно", "постоянно"),
    ("постояный", "постоянный"),
    ("празник", "праздник"),
    ("празничный", "праздничный"),
    ("серце", "сердце"),
    ("священый", "священный"),
    ("сонце", "солнце"),
    ("стариный", "старинный"),
    ("стекляный", "стеклянный"),
    ("существено", "существенно"),
    ("существеный", "существенный"),
    ("торжествено", "торжественно"),
    ("торжественый", "торжественный"),
    ("учавствовать", "участвовать"),
    ("ценый", "ценный"),
    ("чуства", "чувства"),
    ("чуство", "чувство"),
];

fn is_russian_lowercase(word: &str) -> bool {
    !word.is_empty() && word.chars().all(|c| ('а'..='я').contains(&c) || c == 'ё')
}

fn fix_for(word: &str) -> Option<&'static str> {
    FIXES
        .iter()
        .find(|(wrong, _)| *wrong == word)
        .map(|(_, right)| *right)
}

fn adjacent_internal(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '/' | '@' | '#') || c == char::from(92)
}

/// Correct unambiguous lowercase Russian misspellings while preserving
/// punctuation, URLs, emails, code-like tokens, capitalization and words in
/// `protected` (custom dictionary terms and aliases).
pub fn correct_lowercase_skipping(text: &str, protected: &[String]) -> String {
    if text.is_empty() {
        return String::new();
    }
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < chars.len() {
        let (start, ch) = chars[i];
        if !ch.is_alphabetic() {
            out.push(ch);
            i += 1;
            continue;
        }
        let mut j = i;
        while j < chars.len() && chars[j].1.is_alphabetic() {
            j += 1;
        }
        let end = if j < chars.len() {
            chars[j].0
        } else {
            text.len()
        };
        let word = &text[start..end];
        let prev = if i > 0 { Some(chars[i - 1].1) } else { None };
        let next = chars.get(j).map(|(_, c)| *c);
        let next_next = chars.get(j + 1).map(|(_, c)| *c);
        let prev_embedded = prev.is_some_and(|c| adjacent_internal(c) || c == '.');
        let next_embedded = next.is_some_and(adjacent_internal)
            || (next == Some('.') && next_next.is_some_and(|c| c.is_alphanumeric()));
        let embedded = prev_embedded || next_embedded;
        if !embedded && is_russian_lowercase(word) {
            if let Some(fixed) = fix_for(word) {
                let is_protected = protected.iter().any(|term| term.to_lowercase() == word);
                if is_protected {
                    out.push_str(word);
                } else {
                    out.push_str(fixed);
                }
            } else {
                out.push_str(word);
            }
        } else {
            out.push_str(word);
        }
        i = j;
    }
    out
}

/// Correct unambiguous lowercase Russian misspellings.
#[cfg_attr(not(test), allow(dead_code))]
pub fn correct_lowercase(text: &str) -> String {
    correct_lowercase_skipping(text, &[])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixes_unambiguous_one_n_pairs() {
        assert_eq!(correct_lowercase("медленый"), "медленный");
        assert_eq!(correct_lowercase("медлено"), "медленно");
        assert_eq!(correct_lowercase("деревяный"), "деревянный");
        assert_eq!(correct_lowercase("стекляный"), "стеклянный");
        assert_eq!(correct_lowercase("ветренный"), "ветреный");
        assert_eq!(correct_lowercase("безветреный"), "безветренный");
        assert_eq!(
            correct_lowercase("Это медленый ответ, проверь серце."),
            "Это медленный ответ, проверь сердце."
        );
    }

    #[test]
    fn list_entries_are_idempotent_and_have_no_conflicting_keys() {
        for (wrong, right) in FIXES {
            assert_eq!(correct_lowercase(wrong), *right, "{wrong}");
            assert_eq!(correct_lowercase(right), *right, "{right}");
        }
    }

    #[test]
    fn protects_names_capitalized_terms_and_compound_tokens() {
        for text in [
            "Медленый",
            "МЕДЛЕНЫЙ",
            "Анна",
            "Филиппов",
            "Иван Медленый",
            "user@медленый.ru",
            "https://example.com/медленый",
            "медленый.py",
            "медленый-то",
            "медленый2",
            "крашеный",
            "жареный",
            "ветер",
            "медленный",
        ] {
            assert_eq!(correct_lowercase(text), text, "{text}");
        }
    }

    #[test]
    fn skips_protected_custom_dictionary_tokens() {
        let protected = vec!["медленый".to_string(), "серце".to_string()];
        assert_eq!(
            correct_lowercase_skipping("медленый и серце, но медлено", &protected),
            "медленый и серце, но медленно"
        );
    }

    #[test]
    fn corpus_clean_texts_stay_unchanged() {
        use std::fs;
        use std::path::Path;

        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let mut checked = 0usize;
        let mut changed: Vec<(String, String, String)> = Vec::new();
        for file in [
            "decoder_cases.json",
            "live_decoder_cases.json",
            "quote_decoder_cases.json",
            "onnx_cases.json",
        ] {
            let raw = fs::read_to_string(dir.join(file)).expect("fixture readable");
            let value: serde_json::Value = serde_json::from_str(&raw).expect("fixture JSON");
            let items = value.as_array().expect("fixture array");
            for item in items {
                for key in ["expected", "clean"] {
                    let Some(text) = item.get(key).and_then(|v| v.as_str()) else {
                        continue;
                    };
                    checked += 1;
                    let fixed = correct_lowercase(text);
                    if fixed != text {
                        changed.push((file.to_string(), text.to_string(), fixed));
                    }
                }
            }
        }
        assert!(checked >= 800, "corpus too small: {checked}");
        assert!(
            changed.is_empty(),
            "spelling layer changed correct corpus text: {} examples: {:?}",
            changed.len(),
            changed
                .iter()
                .take(5)
                .map(|(file, before, after)| (file, before, after))
                .collect::<Vec<_>>()
        );
    }
}
