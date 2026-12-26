//! Optional sentence shaping (#394): final period, one sentence per line, and
//! capitalising the first letter of every sentence.
//!
//! All three toggles are off by default, idempotent, and never touch URLs,
//! code spans, paths, numbers or quoted content. Applied after voice commands
//! and before hooks, history and insertion.

use crate::settings::Settings;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShapeOptions {
    pub final_period: bool,
    pub sentence_newline: bool,
    pub auto_capitalize: bool,
}

impl ShapeOptions {
    pub fn from_settings(s: &Settings) -> Self {
        Self {
            final_period: s.final_period.unwrap_or(false),
            sentence_newline: s.sentence_newline.unwrap_or(false),
            auto_capitalize: s.auto_capitalize.unwrap_or(false),
        }
    }

    pub fn any(&self) -> bool {
        self.final_period || self.sentence_newline || self.auto_capitalize
    }
}

fn is_terminal(ch: char) -> bool {
    matches!(ch, '.' | '!' | '?' | '…')
}

fn is_closing_quote(ch: char) -> bool {
    matches!(ch, '»' | '”' | '"' | ')' | ']' | '}' | '›')
}

fn is_opening_quote(ch: char) -> bool {
    matches!(ch, '«' | '„' | '“' | '"' | '(' | '[' | '{' | '›')
}

/// Spans inside paired quotes are left untouched.
fn quote_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut open: Vec<(char, usize)> = Vec::new();
    for (index, ch) in text.char_indices() {
        match ch {
            '«' | '„' | '“' => open.push((ch, index)),
            '»' | '”' => {
                if let Some((_, start)) = open.pop() {
                    spans.push((start, index + ch.len_utf8()));
                }
            }
            '"' => {
                if open.last().is_some_and(|(quote, _)| *quote == '"') {
                    if let Some((_, start)) = open.pop() {
                        spans.push((start, index + 1));
                    }
                } else {
                    open.push(('"', index));
                }
            }
            _ => {}
        }
    }
    spans
}

type Spans = Vec<(usize, usize)>;

/// Returns the spans that shaping must leave alone (URLs, code, paths,
/// numbers and quoted text) plus the subset of non-quote protected spans
/// (used to keep a final period off an address or a code span).
fn protected_with_content(text: &str) -> (Spans, Spans) {
    let content = cleanup_core::decoder::protected_spans(text);
    let mut ranges = content.clone();
    ranges.extend(quote_spans(text));
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in ranges {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    (merged, content)
}

fn in_ranges(index: usize, ranges: &[(usize, usize)]) -> bool {
    ranges
        .iter()
        .any(|(start, end)| index >= *start && index < *end)
}

/// Abbreviations and initials whose dot does not end a sentence.
fn is_abbreviation(text: &str, dot_index: usize) -> bool {
    let before = &text[..dot_index];
    let token: String = before
        .chars()
        .rev()
        .take_while(|ch| ch.is_alphanumeric() || *ch == '.')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let lower = token.to_lowercase();
    if matches!(
        lower.as_str(),
        "т.е"
            | "т.д"
            | "т.п"
            | "т.к"
            | "e.g"
            | "i.e"
            | "etc"
            | "vs"
            | "mr"
            | "mrs"
            | "ms"
            | "dr"
            | "prof"
            | "st"
            | "ул"
            | "г"
            | "д"
            | "п"
            | "к"
            | "им"
    ) {
        return true;
    }
    // A single letter before the dot is an initial ("А. С. Пушкин").
    let letters: Vec<char> = token.chars().filter(|ch| ch.is_alphabetic()).collect();
    letters.len() == 1 && token.len() == 1
}

fn ends_with_terminal(text: &str) -> bool {
    let mut saw_any = false;
    for ch in text.chars().rev() {
        if ch.is_whitespace() {
            continue;
        }
        saw_any = true;
        if is_terminal(ch) {
            return true;
        }
        if is_closing_quote(ch) {
            continue;
        }
        return false;
    }
    // Empty text counts as "nothing to close".
    !saw_any
}

pub fn apply(text: &str, opts: &ShapeOptions) -> String {
    if text.is_empty() || !opts.any() {
        return text.to_string();
    }
    let trimmed = text.trim_end();
    let trailing = &text[trimmed.len()..];
    if trimmed.is_empty() {
        return text.to_string();
    }
    let (protected, content_protected) = protected_with_content(trimmed);
    let chars: Vec<(usize, char)> = trimmed.char_indices().collect();
    let n = chars.len();
    let mut out = String::with_capacity(text.len() + 8);
    let mut capitalize_next = opts.auto_capitalize;
    let mut i = 0;
    while i < n {
        let (index, ch) = chars[i];
        if capitalize_next {
            if ch.is_alphabetic() {
                if !in_ranges(index, &protected) && ch.is_lowercase() {
                    out.extend(ch.to_uppercase());
                } else {
                    out.push(ch);
                }
                capitalize_next = false;
                i += 1;
                continue;
            }
            if !(ch.is_whitespace() || is_opening_quote(ch)) {
                capitalize_next = false;
            }
            out.push(ch);
            i += 1;
            continue;
        }
        if is_terminal(ch) && !in_ranges(index, &protected) {
            let mut j = i;
            while j + 1 < n && is_terminal(chars[j + 1].1) {
                j += 1;
            }
            for (_, extra) in &chars[i..=j] {
                out.push(*extra);
            }
            let run_end = chars[j].0 + chars[j].1.len_utf8();
            let single_dot = j == i && chars[j].1 == '.';
            let abbreviation = single_dot && is_abbreviation(trimmed, index);
            i = j + 1;
            if abbreviation || in_ranges(run_end, &protected) {
                continue;
            }
            let ws_start = i;
            let mut k = i;
            while k < n && chars[k].1.is_whitespace() {
                k += 1;
            }
            if k > ws_start && k < n {
                let run: String = chars[ws_start..k].iter().map(|(_, c)| *c).collect();
                if opts.sentence_newline {
                    if run.contains('\n') {
                        out.push_str(&run);
                    } else {
                        out.push('\n');
                    }
                } else {
                    out.push_str(&run);
                }
                if opts.auto_capitalize {
                    capitalize_next = true;
                }
                i = k;
            }
            continue;
        }
        out.push(ch);
        i += 1;
    }
    if opts.final_period && !ends_with_terminal(&out) {
        // Never glue a period onto a URL, path, code span or number: the
        // user may copy it as an address. A closing quote is not a content
        // span, so a quoted sentence still receives its period outside.
        let ends_in_content = out
            .char_indices()
            .next_back()
            .is_some_and(|(index, _)| in_ranges(index, &content_protected));
        if !ends_in_content {
            out.push('.');
        }
    }
    out.push_str(trailing);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> ShapeOptions {
        ShapeOptions {
            final_period: true,
            sentence_newline: true,
            auto_capitalize: true,
        }
    }

    #[test]
    fn final_period_is_added_once_for_ru_and_en() {
        let opts = ShapeOptions {
            final_period: true,
            ..Default::default()
        };
        assert_eq!(apply("привет мир", &opts), "привет мир.");
        assert_eq!(apply("hello world", &opts), "hello world.");
        assert_eq!(apply("привет!", &opts), "привет!");
        assert_eq!(apply("hello?", &opts), "hello?");
        assert_eq!(apply("подожди…", &opts), "подожди…");
        assert_eq!(apply("конец.", &opts), "конец.");
        assert_eq!(apply("", &opts), "");
        assert_eq!(apply("   ", &opts), "   ");
        assert_eq!(apply("он сказал «привет»", &opts), "он сказал «привет».");
        assert_eq!(apply("он сказал «привет!»", &opts), "он сказал «привет!»");
        assert_eq!(apply("привет ", &opts), "привет. ");
        // A final URL or inline code keeps its token intact.
        assert_eq!(
            apply("смотри https://example.com/a?b=1", &opts),
            "смотри https://example.com/a?b=1"
        );
        assert_eq!(
            apply("запусти `cargo build`", &opts),
            "запусти `cargo build`"
        );
        // Idempotent.
        let once = apply("привет мир", &opts);
        assert_eq!(apply(&once, &opts), once);
    }

    #[test]
    fn sentence_newline_keeps_abbreviations_and_urls() {
        let opts = ShapeOptions {
            sentence_newline: true,
            ..Default::default()
        };
        assert_eq!(
            apply("Привет. Как дела? Хорошо", &opts),
            "Привет.\nКак дела?\nХорошо"
        );
        assert_eq!(apply("Привет?! Как дела", &opts), "Привет?!\nКак дела");
        assert_eq!(
            apply("т.е. это пример. и ещё один", &opts),
            "т.е. это пример.\nи ещё один"
        );
        assert_eq!(
            apply("e.g. this example. and another", &opts),
            "e.g. this example.\nand another"
        );
        assert_eq!(
            apply("Открой https://example.com/a?b=1 сегодня", &opts),
            "Открой https://example.com/a?b=1 сегодня"
        );
        // Inside quotes is untouched; the period after the closing quote is
        // a real sentence end.
        assert_eq!(
            apply("Он сказал: «Привет. Пока». Ладно", &opts),
            "Он сказал: «Привет. Пока».
Ладно"
        );
        assert_eq!(apply("Подожди… потом", &opts), "Подожди…\nпотом");
        // Idempotent.
        let once = apply("Привет. Как дела?", &opts);
        assert_eq!(apply(&once, &opts), once);
    }

    #[test]
    fn auto_capitalize_only_raises_first_letters() {
        let opts = ShapeOptions {
            auto_capitalize: true,
            ..Default::default()
        };
        assert_eq!(
            apply("привет. как дела? хорошо", &opts),
            "Привет. Как дела? Хорошо"
        );
        assert_eq!(
            apply("hello. api and iPhones work", &opts),
            "Hello. Api and iPhones work"
        );
        assert_eq!(apply("API остаётся. okay", &opts), "API остаётся. Okay");
        assert_eq!(apply("он сказал. «привет»", &opts), "Он сказал. «привет»");
        // Idempotent.
        let once = apply("привет. как дела", &opts);
        assert_eq!(apply(&once, &opts), once);
    }

    #[test]
    fn all_together_and_off_by_default() {
        assert_eq!(
            apply("привет. как дела", &ShapeOptions::default()),
            "привет. как дела"
        );
        assert_eq!(apply("привет. как дела", &all()), "Привет.\nКак дела.");
    }
}
