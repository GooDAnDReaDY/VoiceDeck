//! Deterministic text normalization that does not depend on the ML model.
//!
//! The cleanup model can preserve digits/protected spans but should not be
//! trusted to format Russian phone numbers. This pass only rewrites a clear
//! 11-digit phone-like run (`+7...`, `7...`, `8...`) into `+7 XXX XXX-XX-XX`
//! and leaves every other byte untouched.

fn is_phone_boundary_before(prev: Option<char>) -> bool {
    match prev {
        None => true,
        Some(ch) => {
            !(ch.is_alphanumeric() || matches!(ch, '/' | '\\' | '_' | '@' | '.' | '-' | '+'))
        }
    }
}

fn is_phone_separator(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '-' | '(' | ')')
}

/// Format Russian phone-like digit runs as `+7 XXX XXX-XX-XX`.
///
/// Runs with anything other than exactly 11 digits (or with a leading digit
/// other than `7`/`8`) are kept verbatim. The function is idempotent.
pub fn normalize_phones(text: &str) -> String {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = String::with_capacity(text.len());
    let mut copied_until = 0usize;
    let mut i = 0usize;
    while i < chars.len() {
        let (start_byte, ch) = chars[i];
        let prev = if i == 0 { None } else { Some(chars[i - 1].1) };
        let starts_with_plus =
            ch == '+' && chars.get(i + 1).is_some_and(|(_, n)| n.is_ascii_digit());
        let starts_with_digit = ch.is_ascii_digit();
        if !(starts_with_plus || starts_with_digit) || !is_phone_boundary_before(prev) {
            i += 1;
            continue;
        }
        // Consume a contiguous phone-like run. Stop before trailing spaces or
        // punctuation so the original sentence layout is preserved.
        let mut j = i;
        let mut digits = String::new();
        let mut last_significant = i;
        if starts_with_plus {
            j += 1;
            last_significant = j;
        }
        while j < chars.len() {
            let (_, c) = chars[j];
            if c.is_ascii_digit() {
                digits.push(c);
                j += 1;
                last_significant = j;
            } else if is_phone_separator(c) {
                j += 1;
            } else {
                break;
            }
        }
        let run_end = last_significant;
        let run_end_byte = if run_end < chars.len() {
            chars[run_end].0
        } else {
            text.len()
        };
        let next = chars.get(run_end).map(|(_, c)| *c);
        let leading_digit = digits.chars().next();
        let next_is_boundary = match next {
            None => true,
            Some(c) => !c.is_alphanumeric(),
        };
        let valid = digits.len() == 11
            && matches!(leading_digit, Some('7') | Some('8'))
            && next_is_boundary;
        if valid {
            let local = &digits[1..];
            out.push_str(&text[copied_until..start_byte]);
            out.push_str(&format!(
                "+7 {} {}-{}-{}",
                &local[0..3],
                &local[3..6],
                &local[6..8],
                &local[8..10]
            ));
            copied_until = run_end_byte;
            i = run_end;
        } else {
            // Skip the whole run even when invalid (e.g. a 12-digit id) so its
            // tail can never be mistaken for a shorter phone number.
            i = if run_end > i { run_end } else { i + 1 };
        }
    }
    out.push_str(&text[copied_until..]);
    out
}

/// Format explicitly dictated technical symbols inside ASCII identifiers.
///
/// Only conversions between two ASCII alphanumeric tokens are applied, so
/// normal Russian phrases such as "моя точка зрения" stay untouched. The
/// function is idempotent.
pub fn normalize_technical_symbols(text: &str) -> String {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut tokens: Vec<(usize, usize, String)> = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        let (start, ch) = chars[index];
        if ch.is_alphanumeric() {
            let mut end_index = index;
            let mut word = String::new();
            while end_index < chars.len() && chars[end_index].1.is_alphanumeric() {
                word.push(chars[end_index].1);
                end_index += 1;
            }
            let end = if end_index < chars.len() {
                chars[end_index].0
            } else {
                text.len()
            };
            tokens.push((start, end, word.to_lowercase()));
            index = end_index;
        } else {
            index += 1;
        }
    }
    let is_ascii_token = |token: &(usize, usize, String)| -> bool {
        !token.2.is_empty() && token.2.chars().all(|ch| ch.is_ascii_alphanumeric())
    };
    let gap_is_whitespace = |from: usize, to: usize| -> bool {
        text.get(from..to)
            .is_some_and(|gap| gap.chars().all(char::is_whitespace))
    };
    let mut replacements: Vec<(usize, usize, &'static str)> = Vec::new();
    let mut token_index = 0usize;
    while token_index < tokens.len() {
        let lower = tokens[token_index].2.as_str();
        if token_index > 0
            && lower == "нижнее"
            && token_index + 2 < tokens.len()
            && matches!(
                tokens[token_index + 1].2.as_str(),
                "подчёркивание" | "подчеркивание"
            )
        {
            let prev = &tokens[token_index - 1];
            let next = &tokens[token_index + 2];
            if is_ascii_token(prev)
                && is_ascii_token(next)
                && gap_is_whitespace(prev.1, tokens[token_index].0)
                && gap_is_whitespace(tokens[token_index].1, tokens[token_index + 1].0)
                && gap_is_whitespace(tokens[token_index + 1].1, next.0)
            {
                replacements.push((prev.1, next.0, "_"));
                // "int 8" in an explicitly dictated identifier is one token:
                // "cleanup нижнее подчёркивание int 8" -> "cleanup_int8".
                if let Some(after) = tokens.get(token_index + 3) {
                    if is_ascii_token(after)
                        && gap_is_whitespace(next.1, after.0)
                        && !next.2.is_empty()
                        && next.2.chars().all(|ch| ch.is_ascii_alphabetic())
                        && !after.2.is_empty()
                        && after.2.chars().all(|ch| ch.is_ascii_digit())
                    {
                        replacements.push((next.1, after.0, ""));
                    }
                }
                token_index += 3;
                continue;
            }
        }
        let symbol = match lower {
            "дефис" => Some("-"),
            "точка" => Some("."),
            _ => None,
        };
        if let Some(symbol) = symbol {
            if token_index > 0 && token_index + 1 < tokens.len() {
                let prev = &tokens[token_index - 1];
                let next = &tokens[token_index + 1];
                if is_ascii_token(prev)
                    && is_ascii_token(next)
                    && gap_is_whitespace(prev.1, tokens[token_index].0)
                    && gap_is_whitespace(tokens[token_index].1, next.0)
                {
                    replacements.push((prev.1, next.0, symbol));
                }
            }
        }
        token_index += 1;
    }
    let mut out = String::with_capacity(text.len());
    let mut copied_until = 0usize;
    for (start, end, replacement) in replacements {
        if start < copied_until {
            continue;
        }
        out.push_str(&text[copied_until..start]);
        out.push_str(replacement);
        copied_until = end;
    }
    out.push_str(&text[copied_until..]);
    out
}

/// Canonicalize common Russian/ASR spellings of Wi-Fi.
///
/// Handles single-token (`вайфай`, `вай-фай`, `wi-fi`, `wifi`) and spaced
/// (`вай фай`, `wi fi`) variants while leaving identifiers/URLs untouched.
pub fn normalize_wifi_terms(text: &str) -> String {
    fn eq_case_insensitive(left: char, right: char) -> bool {
        let mut left = left.to_lowercase();
        let mut right = right.to_lowercase();
        loop {
            match (left.next(), right.next()) {
                (None, None) => return true,
                (Some(a), Some(b)) if a == b => continue,
                _ => return false,
            }
        }
    }

    fn match_literal_ci(text: &str, start: usize, pattern: &str) -> Option<usize> {
        let mut end = start;
        let mut chars = text[start..].char_indices();
        for needle in pattern.chars() {
            let (offset, ch) = chars.next()?;
            if !eq_case_insensitive(ch, needle) {
                return None;
            }
            end = start + offset + ch.len_utf8();
        }
        Some(end)
    }

    fn boundary_before(text: &str, start: usize) -> bool {
        let Some(prev) = text[..start].chars().next_back() else {
            return true;
        };
        !(prev.is_alphanumeric() || matches!(prev, '_' | '/' | '\\' | '@' | '.' | '-' | ':'))
    }

    fn boundary_after(text: &str, end: usize) -> bool {
        let rest = &text[end..];
        let Some(next) = rest.chars().next() else {
            return true;
        };
        if next.is_alphanumeric() || matches!(next, '_' | '/' | '\\' | '@' | '-') {
            return false;
        }
        if next == '.' {
            return !rest[1..]
                .chars()
                .next()
                .is_some_and(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '/' | '\\' | '@'));
        }
        if next == ':' {
            return !rest[1..]
                .chars()
                .next()
                .is_some_and(|ch| matches!(ch, '/' | '\\'));
        }
        true
    }

    const VARIANTS: &[&str] = &["вай фай", "вай-фай", "вайфай", "wi fi", "wi-fi", "wifi"];
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = String::with_capacity(text.len());
    let mut copied_until = 0usize;
    let mut i = 0usize;
    while i < chars.len() {
        let (start, _) = chars[i];
        if !boundary_before(text, start) {
            i += 1;
            continue;
        }
        let mut matched: Option<usize> = None;
        for variant in VARIANTS {
            if let Some(end) = match_literal_ci(text, start, variant) {
                if boundary_after(text, end) {
                    matched = Some(end);
                    break;
                }
            }
        }
        if let Some(end) = matched {
            out.push_str(&text[copied_until..start]);
            out.push_str("Wi-Fi");
            copied_until = end;
            while i < chars.len() && chars[i].0 < end {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    out.push_str(&text[copied_until..]);
    out
}

/// Apply all deterministic ITN passes in pipeline order.
pub fn normalize(text: &str) -> String {
    normalize_phones(&normalize_technical_symbols(&normalize_wifi_terms(text)))
}

#[cfg(test)]
mod tests {
    use super::{normalize, normalize_phones, normalize_technical_symbols, normalize_wifi_terms};

    #[test]
    fn formats_spaced_plus_seven_phone() {
        let input = "Запиши номер: +7 4 9 5 1 2 3 4 5 6 7.";
        assert_eq!(normalize_phones(input), "Запиши номер: +7 495 123-45-67.");
    }

    #[test]
    fn formats_leading_eight_and_parentheses() {
        assert_eq!(
            normalize_phones("Позвони 8 (999) 123-45-67 сегодня"),
            "Позвони +7 999 123-45-67 сегодня"
        );
    }

    #[test]
    fn leaves_other_numbers_urls_and_versions_untouched() {
        for text in [
            "Версия 0.2.8 и дата 2026-12-17.",
            "Заказ 123456789012 без изменений.",
            "https://example.com/84951234567",
            "Обычный текст без номера.",
        ] {
            assert_eq!(normalize_phones(text), text);
        }
    }

    #[test]
    fn is_idempotent_on_formatted_phone() {
        let once = normalize_phones("+7 4 9 5 1 2 3 4 5 6 7");
        assert_eq!(once, "+7 495 123-45-67");
        assert_eq!(normalize_phones(&once), once);
    }

    #[test]
    fn formats_explicit_technical_identifiers() {
        assert_eq!(
            normalize_technical_symbols("cleanup нижнее подчёркивание int 8 точка onnx"),
            "cleanup_int8.onnx"
        );
        assert_eq!(
            normalize_technical_symbols("cleanup нижнее подчеркивание int8"),
            "cleanup_int8"
        );
        assert_eq!(normalize_technical_symbols("front дефис end"), "front-end");
        assert_eq!(normalize_technical_symbols("a дефис b дефис c"), "a-b-c");
        assert_eq!(
            normalize_technical_symbols("Cleanup Нижнее Подчёркивание Int"),
            "Cleanup_Int"
        );
    }

    #[test]
    fn leaves_ordinary_russian_phrases_untouched() {
        for text in [
            "моя точка зрения важна",
            "поставь нижнее подчёркивание здесь",
            "это дефис а не тире",
            "версия точка",
            "обычный текст без символов.",
            "нижнее подчёркивание int 8",
            "нижнее подчеркивание cleanup",
        ] {
            assert_eq!(normalize_technical_symbols(text), text);
        }
        assert_eq!(normalize_technical_symbols("a точка b"), "a.b");
    }

    #[test]
    fn technical_symbol_itn_is_idempotent() {
        let once = normalize("cleanup нижнее подчёркивание int 8 точка onnx");
        assert_eq!(once, "cleanup_int8.onnx");
        assert_eq!(normalize(&once), once);
    }

    #[test]
    fn normalizes_wifi_spellings() {
        for (input, expected) in [
            (
                "Запиши, что пароль от вайфай Роза 7 7.",
                "Запиши, что пароль от Wi-Fi Роза 7 7.",
            ),
            ("пароль от вай-фай", "пароль от Wi-Fi"),
            ("пароль от вай фай", "пароль от Wi-Fi"),
            ("wi fi и Wi-Fi", "Wi-Fi и Wi-Fi"),
            ("wifi роутер", "Wi-Fi роутер"),
            ("WIFI, пароль", "Wi-Fi, пароль"),
        ] {
            assert_eq!(normalize_wifi_terms(input), expected, "{input}");
            let once = normalize_wifi_terms(input);
            assert_eq!(normalize_wifi_terms(&once), once, "not idempotent: {input}");
        }
        assert_eq!(
            normalize("Запиши, что пароль от вайфай Роза 7 7."),
            "Запиши, что пароль от Wi-Fi Роза 7 7."
        );
    }

    #[test]
    fn wifi_normalization_skips_identifiers() {
        for text in [
            "https://example.com/вайфай",
            "wifi_config",
            "wifi.example.com",
            "wi-fi-settings",
            "superвайфай",
        ] {
            assert_eq!(normalize_wifi_terms(text), text, "{text}");
        }
    }
}
