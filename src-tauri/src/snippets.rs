//! Spoken snippets (#28): replace a spoken trigger phrase with saved text.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Snippet {
    #[serde(default)]
    pub trigger: String,
    #[serde(default)]
    pub replacement: String,
}

/// Replace every whole-word, case-insensitive occurrence. Longer triggers go
/// first so overlapping phrases resolve deterministically.
pub fn apply(text: &str, snippets: &[Snippet]) -> String {
    let mut list: Vec<&Snippet> = snippets
        .iter()
        .filter(|s| !s.trigger.trim().is_empty() && !s.replacement.is_empty())
        .collect();
    list.sort_by_key(|s| std::cmp::Reverse(s.trigger.chars().count()));
    let mut out = text.to_string();
    for s in list {
        out = replace_phrase(&out, s.trigger.trim(), &s.replacement);
    }
    out
}

fn find_case_insensitive(hay: &str, needle: &str) -> Option<(usize, usize)> {
    let needle_chars: Vec<char> = needle.to_lowercase().chars().collect();
    if needle_chars.is_empty() {
        return None;
    }
    for (start, _) in hay.char_indices() {
        let mut hay_chars = hay[start..].chars();
        let mut matched = true;
        for expected in &needle_chars {
            match hay_chars.next() {
                Some(actual) if actual.to_lowercase().eq(std::iter::once(*expected)) => {}
                _ => {
                    matched = false;
                    break;
                }
            }
        }
        if matched {
            let consumed: usize = hay[start..]
                .chars()
                .take(needle_chars.len())
                .map(char::len_utf8)
                .sum();
            return Some((start, start + consumed));
        }
    }
    None
}

fn replace_phrase(hay: &str, needle: &str, with: &str) -> String {
    let mut out = String::new();
    let mut i = 0;
    while let Some((start, end)) = find_case_insensitive(&hay[i..], needle) {
        let start = i + start;
        let end = i + end;
        let before_ok = hay[..start]
            .chars()
            .next_back()
            .map(|c| !c.is_alphanumeric())
            .unwrap_or(true);
        let after_ok = hay[end..]
            .chars()
            .next()
            .map(|c| !c.is_alphanumeric())
            .unwrap_or(true);
        if before_ok && after_ok {
            out.push_str(&hay[i..start]);
            out.push_str(with);
            i = end;
        } else {
            out.push_str(&hay[i..end]);
            i = end;
        }
    }
    out.push_str(&hay[i..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_whole_words_case_insensitively() {
        let snippets = vec![Snippet {
            trigger: "my address".into(),
            replacement: "Baker Street 221B".into(),
        }];
        assert_eq!(
            apply("Send it to My Address, please.", &snippets),
            "Send it to Baker Street 221B, please."
        );
    }

    #[test]
    fn does_not_replace_partial_words() {
        let snippets = vec![Snippet {
            trigger: "cat".into(),
            replacement: "dog".into(),
        }];
        assert_eq!(apply("concatenate cat", &snippets), "concatenate dog");
    }

    #[test]
    fn handles_unicode_case_expansion_without_panicking() {
        let snippets = vec![Snippet {
            trigger: "i".into(),
            replacement: "we".into(),
        }];
        // U+0130 lowercases to two code points; byte indices must stay valid.
        let out = apply("İstanbul i", &snippets);
        assert!(out.ends_with("we"));
    }
}
