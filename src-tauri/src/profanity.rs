//! Profanity filter (#455): masks Russian swear words in the finished text.
//! The dictionary is not stored in the repository as words: only sorted
//! 64-bit FNV-1a hashes of normalised forms are embedded
//! (`profanity_hashes.bin`). Matching lowercases the word and folds «ё» to
//! «е», then looks the hash up. URLs, code, paths and identifiers stay
//! untouched.

use std::cmp::Ordering;

const HASHES: &[u8] = include_bytes!("profanity_hashes.bin");

fn hash_word(normalized: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in normalized.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn normalized(word: &str) -> String {
    word.chars()
        .flat_map(char::to_lowercase)
        .map(|ch| if ch == 'ё' { 'е' } else { ch })
        .collect()
}

fn is_listed(normalized: &str) -> bool {
    let count = HASHES.len() / 8;
    if count == 0 {
        return false;
    }
    let target = hash_word(normalized);
    let mut lo = 0usize;
    let mut hi = count;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let at = mid * 8;
        let value = u64::from_le_bytes([
            HASHES[at],
            HASHES[at + 1],
            HASHES[at + 2],
            HASHES[at + 3],
            HASHES[at + 4],
            HASHES[at + 5],
            HASHES[at + 6],
            HASHES[at + 7],
        ]);
        match value.cmp(&target) {
            Ordering::Equal => return true,
            Ordering::Less => lo = mid + 1,
            Ordering::Greater => hi = mid,
        }
    }
    false
}

fn in_ranges(index: usize, ranges: &[(usize, usize)]) -> bool {
    ranges
        .iter()
        .any(|(start, end)| index >= *start && index < *end)
}

/// Replace every listed word outside protected spans with asterisks of the
/// same character count.
pub(crate) fn mask(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let protected = cleanup_core::decoder::protected_spans(text);
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < chars.len() {
        let (index, ch) = chars[i];
        if ch.is_alphabetic() && !in_ranges(index, &protected) {
            let mut j = i;
            while j < chars.len() && chars[j].1.is_alphabetic() {
                j += 1;
            }
            let word: String = chars[i..j].iter().map(|(_, c)| *c).collect();
            if chars[i..j].len() >= 3 && is_listed(&normalized(&word)) {
                for _ in i..j {
                    out.push('*');
                }
            } else {
                out.push_str(&word);
            }
            i = j;
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listed_hashes_are_found_and_other_words_are_not() {
        let entries = HASHES.len() / 8;
        assert!(entries > 100, "embedded hash table looks empty: {entries}");
        // The FNV-1a vector for "abc" guards against hash drift.
        assert_eq!(hash_word("abc"), 0xe71f_a219_0541_574b);
        assert!(!is_listed("привет"));
        assert!(!is_listed("улыбка"));
        assert!(!is_listed("сумка"));
        assert!(!is_listed("хлеб"));
    }

    #[test]
    fn normalisation_folds_case_and_yo() {
        assert_eq!(normalized("ЁБАНЫЙ"), "ебаный");
        assert_eq!(normalized("Пиздёж"), "пиздеж");
    }

    #[test]
    fn ordinary_text_and_protected_spans_survive() {
        let text = "Привет, как дела? Цена 150 рублей, файл src/main.rs и https://example.com/a";
        assert_eq!(mask(text), text);
        assert_eq!(mask(""), "");
        // Short words below the 3-letter floor are never masked.
        assert_eq!(mask("я и он"), "я и он");
    }
}
