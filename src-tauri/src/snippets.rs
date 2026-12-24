//! Spoken snippets (#28): replace a spoken trigger phrase with saved text.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Snippet {
    #[serde(default)]
    pub trigger: String,
    #[serde(default)]
    pub replacement: String,
}

/// Values substituted into `{{clipboard}}`, `{{date}}`, `{{first_name}}`
/// and `{{email}}` in a replacement (#321). Unset values expand to empty.
#[derive(Default, Clone, Copy)]
pub struct Variables<'a> {
    pub clipboard: Option<&'a str>,
    pub date: &'a str,
    pub first_name: &'a str,
    pub email: &'a str,
}

fn expand(replacement: &str, vars: &Variables<'_>) -> String {
    // One pass over the template: values inserted for a variable are never
    // scanned again, so clipboard text containing "{{email}}" stays literal.
    let mut out = String::with_capacity(replacement.len());
    let mut rest = replacement;
    loop {
        let Some(start) = rest.find("{{") else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let (value, used) = if tail.starts_with("{{clipboard}}") {
            (vars.clipboard.unwrap_or(""), "{{clipboard}}".len())
        } else if tail.starts_with("{{date}}") {
            (vars.date, "{{date}}".len())
        } else if tail.starts_with("{{first_name}}") {
            (vars.first_name, "{{first_name}}".len())
        } else if tail.starts_with("{{email}}") {
            (vars.email, "{{email}}".len())
        } else {
            out.push_str("{{");
            rest = &tail[2..];
            continue;
        };
        out.push_str(value);
        rest = &tail[used..];
    }
    out
}

/// Replace every whole-word, case-insensitive occurrence. Longer triggers go
/// first so overlapping phrases resolve deterministically. This wrapper is
/// for tests and tools that do not need the variables.
#[cfg_attr(not(test), allow(dead_code))]
pub fn apply(text: &str, snippets: &[Snippet]) -> String {
    apply_with(text, snippets, &Variables::default())
}

pub fn apply_with(text: &str, snippets: &[Snippet], vars: &Variables<'_>) -> String {
    let mut list: Vec<&Snippet> = snippets
        .iter()
        .filter(|s| !s.trigger.trim().is_empty() && !s.replacement.is_empty())
        .collect();
    list.sort_by_key(|s| std::cmp::Reverse(s.trigger.chars().count()));
    let mut out = text.to_string();
    for s in list {
        let replacement = expand(&s.replacement, vars);
        out = replace_phrase(&out, s.trigger.trim(), &replacement);
    }
    out
}

pub(crate) fn find_case_insensitive(hay: &str, needle: &str) -> Option<(usize, usize)> {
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

pub(crate) fn replace_phrase(hay: &str, needle: &str, with: &str) -> String {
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

#[cfg(test)]
mod variable_tests {
    use super::*;

    #[test]
    fn snippet_variables_expand() {
        let snippets = vec![Snippet {
            trigger: "my card".into(),
            replacement: "{{first_name}} {{date}} {{email}}".into(),
        }];
        let vars = Variables {
            clipboard: Some("clip"),
            date: "2026-12-14",
            first_name: "Vadim",
            email: "v@example.com",
        };
        assert_eq!(
            apply_with("my card", &snippets, &vars),
            "Vadim 2026-12-14 v@example.com"
        );
    }

    #[test]
    fn clipboard_variable_is_optional() {
        let snippets = vec![Snippet {
            trigger: "paste".into(),
            replacement: "[{{clipboard}}]".into(),
        }];
        assert_eq!(apply("paste", &snippets), "[]");
    }

    #[test]
    fn inserted_values_are_not_expanded_again() {
        let snippets = vec![Snippet {
            trigger: "card".into(),
            replacement: "{{clipboard}}".into(),
        }];
        let vars = Variables {
            clipboard: Some("{{email}}"),
            date: "2026-12-14",
            first_name: "Vadim",
            email: "v@example.com",
        };
        assert_eq!(apply_with("card", &snippets, &vars), "{{email}}");
    }

    #[test]
    fn unknown_tokens_stay() {
        let snippets = vec![Snippet {
            trigger: "x".into(),
            replacement: "{{unknown}}".into(),
        }];
        assert_eq!(apply("x", &snippets), "{{unknown}}");
    }
}
