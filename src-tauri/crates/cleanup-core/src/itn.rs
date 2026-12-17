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

#[cfg(test)]
mod tests {
    use super::normalize_phones;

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
}
