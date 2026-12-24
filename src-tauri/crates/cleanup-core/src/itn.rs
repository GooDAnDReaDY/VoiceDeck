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
    matches!(
        ch,
        ' ' | '\t' | '-' | '(' | ')' | '\u{00a0}' | '\u{202f}' | '\u{2011}'
    )
}

/// Join a phone-like digit list dictated with commas ("8, 4, 9, 5, 2, 3, 1,
/// 20, 02") into one space-separated run so [`normalize_phones`] can format
/// it. Only the phone shape matches: a lone leading `7`/`8`, at least four
/// groups of at most three digits and exactly eleven digits in total; the run
/// must end before a letter. Everything else is kept verbatim. Idempotent.
fn join_comma_phone_lists(text: &str) -> String {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = String::with_capacity(text.len());
    let mut copied_until = 0usize;
    let mut i = 0usize;
    while i < chars.len() {
        let (start_byte, ch) = chars[i];
        let prev = if i == 0 { None } else { Some(chars[i - 1].1) };
        if !matches!(ch, '7' | '8') || !is_phone_boundary_before(prev) {
            i += 1;
            continue;
        }
        // The leading group must be the lone 7/8, the way people read a
        // number aloud ("восемь, четыре, девять, ...").
        if chars
            .get(i + 1)
            .is_some_and(|(_, next)| next.is_ascii_digit())
        {
            i += 1;
            continue;
        }
        let mut groups: Vec<String> = vec![ch.to_string()];
        let mut total = 1usize;
        let mut j = i + 1;
        loop {
            let mut k = j;
            while matches!(chars.get(k), Some((_, ' ' | '\t'))) {
                k += 1;
            }
            if !matches!(chars.get(k), Some((_, ','))) {
                break;
            }
            k += 1;
            while matches!(chars.get(k), Some((_, ' ' | '\t'))) {
                k += 1;
            }
            let digits_start = k;
            while matches!(chars.get(k), Some((_, c)) if c.is_ascii_digit()) {
                k += 1;
            }
            if k == digits_start {
                break;
            }
            let group: String = chars[digits_start..k].iter().map(|(_, c)| *c).collect();
            if group.len() > 3 {
                break;
            }
            total += group.len();
            groups.push(group);
            j = k;
            if total > 11 {
                break;
            }
        }
        // A word after the list turns it into an enumeration ("8, 4, 9, ...,
        // 02 штуки"), so look past spaces for the first significant char.
        let mut k = j;
        while matches!(chars.get(k), Some((_, ' ' | '\t'))) {
            k += 1;
        }
        let next = chars.get(k).map(|(_, c)| *c);
        let boundary_after = next.is_none_or(|c| !c.is_alphanumeric());
        if groups.len() >= 4 && total == 11 && boundary_after {
            out.push_str(&text[copied_until..start_byte]);
            out.push_str(&groups.join(" "));
            copied_until = if j < chars.len() {
                chars[j].0
            } else {
                text.len()
            };
            i = j;
        } else {
            i += 1;
        }
    }
    out.push_str(&text[copied_until..]);
    out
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
        let starts_with_plus = ch == '+' && {
            let mut lookahead = i + 1;
            while lookahead < chars.len() && is_phone_separator(chars[lookahead].1) {
                lookahead += 1;
            }
            chars
                .get(lookahead)
                .is_some_and(|(_, next)| next.is_ascii_digit())
        };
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

struct WordToken {
    start: usize,
    end: usize,
    lower: String,
}

fn word_tokens(text: &str) -> Vec<WordToken> {
    let mut tokens = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((start, first)) = chars.next() {
        if !(first.is_alphanumeric() || first == '-') {
            continue;
        }
        let mut end = start + first.len_utf8();
        let mut word = String::new();
        word.push(first);
        while let Some(&(next_index, next)) = chars.peek() {
            if next.is_alphanumeric() || next == '-' {
                word.push(next);
                end = next_index + next.len_utf8();
                chars.next();
            } else {
                break;
            }
        }
        if word.chars().any(char::is_alphanumeric) {
            tokens.push(WordToken {
                start,
                end,
                lower: word.to_lowercase(),
            });
        }
    }
    tokens
}

fn gap_is_whitespace(text: &str, from: usize, to: usize) -> bool {
    text.get(from..to)
        .is_some_and(|gap| !gap.is_empty() && gap.chars().all(char::is_whitespace))
}

fn apply_replacements(text: &str, mut replacements: Vec<(usize, usize, String)>) -> String {
    if replacements.is_empty() {
        return text.to_string();
    }
    replacements.sort_by_key(|item| item.0);
    let mut out = String::with_capacity(text.len());
    let mut copied_until = 0usize;
    for (start, end, replacement) in replacements {
        if start < copied_until || start > end || end > text.len() {
            continue;
        }
        out.push_str(&text[copied_until..start]);
        out.push_str(&replacement);
        copied_until = end;
    }
    out.push_str(&text[copied_until..]);
    out
}

fn day_ordinal_value(word: &str) -> Option<u32> {
    match word {
        "первое" | "первого" => Some(1),
        "второе" | "второго" => Some(2),
        "третье" | "третьего" => Some(3),
        "четвёртое" | "четвёртого" | "четвертое" | "четвертого" => {
            Some(4)
        }
        "пятое" | "пятого" => Some(5),
        "шестое" | "шестого" => Some(6),
        "седьмое" | "седьмого" => Some(7),
        "восьмое" | "восьмого" => Some(8),
        "девятое" | "девятого" => Some(9),
        "десятое" | "десятого" => Some(10),
        "одиннадцатое" | "одиннадцатого" => Some(11),
        "двенадцатое" | "двенадцатого" => Some(12),
        "тринадцатое" | "тринадцатого" => Some(13),
        "четырнадцатое" | "четырнадцатого" => Some(14),
        "пятнадцатое" | "пятнадцатого" => Some(15),
        "шестнадцатое" | "шестнадцатого" => Some(16),
        "семнадцатое" | "семнадцатого" => Some(17),
        "восемнадцатое" | "восемнадцатого" => Some(18),
        "девятнадцатое" | "девятнадцатого" => Some(19),
        "двадцатое" | "двадцатого" => Some(20),
        "тридцатое" | "тридцатого" => Some(30),
        _ => None,
    }
}

fn unit_ordinal_value(word: &str) -> Option<u32> {
    match word {
        "первое" | "первого" => Some(1),
        "второе" | "второго" => Some(2),
        "третье" | "третьего" => Some(3),
        "четвёртое" | "четвёртого" | "четвертое" | "четвертого" => {
            Some(4)
        }
        "пятое" | "пятого" => Some(5),
        "шестое" | "шестого" => Some(6),
        "седьмое" | "седьмого" => Some(7),
        "восьмое" | "восьмого" => Some(8),
        "девятое" | "девятого" => Some(9),
        _ => None,
    }
}

fn month_genitive(word: &str) -> Option<&'static str> {
    match word {
        "января" => Some("января"),
        "февраля" => Some("февраля"),
        "марта" => Some("марта"),
        "апреля" => Some("апреля"),
        "мая" => Some("мая"),
        "июня" => Some("июня"),
        "июля" => Some("июля"),
        "августа" => Some("августа"),
        "сентября" => Some("сентября"),
        "октября" => Some("октября"),
        "ноября" => Some("ноября"),
        "декабря" => Some("декабря"),
        _ => None,
    }
}

/// Convert spoken Russian calendar dates such as `пятнадцатое марта` into
/// Tens value of a dictated range connector: "тире-двадцать" or "двадцать".
fn range_tens(word: &str) -> Option<u32> {
    let rest = word.strip_prefix("тире").unwrap_or(word);
    let rest = rest.strip_prefix('-').unwrap_or(rest);
    match rest {
        "двадцать" => Some(20),
        "тридцать" => Some(30),
        _ => None,
    }
}

/// `15 марта`. Only a day ordinal directly followed (separated by whitespace)
/// by a genitive month name is rewritten, so ordinary ordinal phrases stay
/// untouched. A dictated range ("девятнадцатого тире-двадцать первого января")
/// becomes "19–21 января".
pub fn normalize_dates(text: &str) -> String {
    let tokens = word_tokens(text);
    let mut replacements = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        let word = tokens[i].lower.as_str();
        if let Some(day1) = day_ordinal_value(word) {
            let mut unit_index = i + 1;
            let mut tens = None;
            if unit_index < tokens.len() {
                let connector = tokens[unit_index].lower.as_str();
                if connector.starts_with("тире") {
                    let rest = connector.strip_prefix("тире").unwrap_or(connector);
                    let rest = rest.strip_prefix('-').unwrap_or(rest);
                    if rest.is_empty() {
                        // "тире двадцать первого": tens is the next token.
                        if unit_index + 1 < tokens.len() {
                            tens = range_tens(&tokens[unit_index + 1].lower);
                            unit_index += 2;
                        }
                    } else {
                        tens = range_tens(connector);
                        unit_index += 1;
                    }
                }
            }
            if let Some(tens) = tens {
                if unit_index < tokens.len()
                    && gap_is_whitespace(text, tokens[unit_index - 1].end, tokens[unit_index].start)
                {
                    if let Some(unit) = unit_ordinal_value(&tokens[unit_index].lower) {
                        let day2 = tens + unit;
                        let month_index = unit_index + 1;
                        if day2 <= 31
                            && month_index < tokens.len()
                            && gap_is_whitespace(
                                text,
                                tokens[unit_index].end,
                                tokens[month_index].start,
                            )
                        {
                            if let Some(month) = month_genitive(&tokens[month_index].lower) {
                                replacements.push((
                                    tokens[i].start,
                                    tokens[month_index].end,
                                    format!("{day1}–{day2} {month}"),
                                ));
                                i = month_index + 1;
                                continue;
                            }
                        }
                    }
                }
            }
        }
        if matches!(word, "двадцать" | "тридцать")
            && i + 1 < tokens.len()
            && gap_is_whitespace(text, tokens[i].end, tokens[i + 1].start)
        {
            if let Some(unit) = unit_ordinal_value(&tokens[i + 1].lower) {
                let day = if word == "двадцать" {
                    20 + unit
                } else if unit == 1 {
                    31
                } else {
                    0
                };
                if (21..=31).contains(&day)
                    && i + 2 < tokens.len()
                    && gap_is_whitespace(text, tokens[i + 1].end, tokens[i + 2].start)
                {
                    if let Some(month) = month_genitive(&tokens[i + 2].lower) {
                        replacements.push((
                            tokens[i].start,
                            tokens[i + 2].end,
                            format!("{day} {month}"),
                        ));
                        i += 3;
                        continue;
                    }
                }
                i += 2;
                continue;
            }
        }
        if let Some(day) = day_ordinal_value(word) {
            if i + 1 < tokens.len() && gap_is_whitespace(text, tokens[i].end, tokens[i + 1].start) {
                if let Some(month) = month_genitive(&tokens[i + 1].lower) {
                    replacements.push((
                        tokens[i].start,
                        tokens[i + 1].end,
                        format!("{day} {month}"),
                    ));
                    i += 2;
                    continue;
                }
            }
        }
        i += 1;
    }
    apply_replacements(text, replacements)
}

fn hour_word(word: &str) -> Option<u32> {
    match word {
        "час" | "один" => Some(1),
        "два" => Some(2),
        "три" => Some(3),
        "четыре" => Some(4),
        "пять" => Some(5),
        "шесть" => Some(6),
        "семь" => Some(7),
        "восемь" => Some(8),
        "девять" => Some(9),
        "десять" => Some(10),
        "одиннадцать" => Some(11),
        "двенадцать" => Some(12),
        "тринадцать" => Some(13),
        "четырнадцать" => Some(14),
        "пятнадцать" => Some(15),
        "шестнадцать" => Some(16),
        "семнадцать" => Some(17),
        "восемнадцать" => Some(18),
        "девятнадцать" => Some(19),
        "двадцать" => Some(20),
        _ => None,
    }
}

fn hour_unit_word(word: &str) -> Option<u32> {
    match word {
        "один" => Some(1),
        "два" => Some(2),
        "три" => Some(3),
        _ => None,
    }
}

fn minute_unit_word(word: &str) -> Option<u32> {
    match word {
        "один" | "одна" | "одну" => Some(1),
        "два" | "две" => Some(2),
        "три" => Some(3),
        "четыре" => Some(4),
        "пять" => Some(5),
        "шесть" => Some(6),
        "семь" => Some(7),
        "восемь" => Some(8),
        "девять" => Some(9),
        _ => None,
    }
}

fn minute_teen_word(word: &str) -> Option<u32> {
    match word {
        "десять" => Some(10),
        "одиннадцать" => Some(11),
        "двенадцать" => Some(12),
        "тринадцать" => Some(13),
        "четырнадцать" => Some(14),
        "пятнадцать" => Some(15),
        "шестнадцать" => Some(16),
        "семнадцать" => Some(17),
        "восемнадцать" => Some(18),
        "девятнадцать" => Some(19),
        _ => None,
    }
}

fn minute_tens_word(word: &str) -> Option<u32> {
    match word {
        "двадцать" => Some(20),
        "тридцать" => Some(30),
        "сорок" => Some(40),
        "пятьдесят" => Some(50),
        _ => None,
    }
}

fn is_clock_suffix(word: &str) -> bool {
    matches!(word, "час" | "часа" | "часов")
}

fn is_minute_suffix(word: &str) -> bool {
    matches!(word, "минут" | "минуты" | "минута")
}

fn parse_hour(tokens: &[WordToken], text: &str, index: usize) -> Option<(u32, usize)> {
    let token = tokens.get(index)?;
    if token.lower.chars().all(|ch| ch.is_ascii_digit()) {
        let hour: u32 = token.lower.parse().ok()?;
        return (hour <= 23).then_some((hour, 1));
    }
    if token.lower == "двадцать"
        && index + 1 < tokens.len()
        && gap_is_whitespace(text, token.end, tokens[index + 1].start)
    {
        if let Some(unit) = hour_unit_word(&tokens[index + 1].lower) {
            return Some((20 + unit, 2));
        }
    }
    hour_word(&token.lower).map(|hour| (hour, 1))
}

fn parse_minute(tokens: &[WordToken], text: &str, index: usize) -> Option<(u32, usize, bool)> {
    let token = tokens.get(index)?;
    if token.lower.chars().all(|ch| ch.is_ascii_digit()) {
        if token.lower.len() > 2 {
            return None;
        }
        let minute: u32 = token.lower.parse().ok()?;
        return (minute <= 59).then_some((minute, 1, false));
    }
    if token.lower == "ноль-ноль" {
        return Some((0, 1, true));
    }
    if token.lower == "ноль" {
        if index + 1 < tokens.len()
            && tokens[index + 1].lower == "ноль"
            && gap_is_whitespace(text, token.end, tokens[index + 1].start)
        {
            return Some((0, 2, true));
        }
        return Some((0, 1, true));
    }
    if let Some(tens) = minute_tens_word(&token.lower) {
        if index + 1 < tokens.len() && gap_is_whitespace(text, token.end, tokens[index + 1].start) {
            if let Some(unit) = minute_unit_word(&tokens[index + 1].lower) {
                return Some((tens + unit, 2, false));
            }
        }
        return Some((tens, 1, false));
    }
    if let Some(teen) = minute_teen_word(&token.lower) {
        return Some((teen, 1, false));
    }
    minute_unit_word(&token.lower).map(|minute| (minute, 1, false))
}

/// Convert explicit spoken Russian clock times after the preposition `в`:
/// `в три часа тридцать минут` -> `в 3:30`, `в двенадцать тридцать` ->
/// `в 12:30`, `в двенадцать ноль-ноль` -> `в 12:00`. A bare hour without
/// minutes stays untouched so duration phrases such as `в два часа` do not
/// change meaning.
pub fn normalize_times(text: &str) -> String {
    let tokens = word_tokens(text);
    let mut replacements = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        if tokens[i].lower != "в"
            || i + 1 >= tokens.len()
            || !gap_is_whitespace(text, tokens[i].end, tokens[i + 1].start)
        {
            i += 1;
            continue;
        }
        let Some((hour, hour_consumed)) = parse_hour(&tokens, text, i + 1) else {
            i += 1;
            continue;
        };
        let after_hour = i + 1 + hour_consumed;
        if after_hour >= tokens.len() {
            i += 1;
            continue;
        }
        let has_clock_suffix = is_clock_suffix(&tokens[after_hour].lower);
        let minute_index = if has_clock_suffix {
            if !gap_is_whitespace(text, tokens[after_hour - 1].end, tokens[after_hour].start)
                || after_hour + 1 >= tokens.len()
                || !gap_is_whitespace(text, tokens[after_hour].end, tokens[after_hour + 1].start)
            {
                i += 1;
                continue;
            }
            after_hour + 1
        } else {
            if !gap_is_whitespace(text, tokens[after_hour - 1].end, tokens[after_hour].start) {
                i += 1;
                continue;
            }
            after_hour
        };
        let Some((minute, minute_consumed, zero_word)) = parse_minute(&tokens, text, minute_index)
        else {
            i += 1;
            continue;
        };
        if minute > 59 {
            i += 1;
            continue;
        }
        let mut end_index = minute_index + minute_consumed;
        let mut has_minute_suffix = false;
        if end_index < tokens.len()
            && gap_is_whitespace(text, tokens[end_index - 1].end, tokens[end_index].start)
            && is_minute_suffix(&tokens[end_index].lower)
        {
            has_minute_suffix = true;
            end_index += 1;
        }
        if !has_clock_suffix && !has_minute_suffix && !zero_word && minute < 10 {
            i += 1;
            continue;
        }
        replacements.push((
            tokens[i + 1].start,
            tokens[end_index - 1].end,
            format!("{hour}:{minute:02}"),
        ));
        i = end_index;
    }
    apply_replacements(text, replacements)
}

/// Fix stable ASR confusions that belong to the cleanup layer, not the model.
///
/// Only word replacements with a narrow, provable context are applied so the
/// pass never rewrites normal speech: the spoken "элэм"/"эл эм" becomes the
/// abbreviation `LLM`, and "полюс" becomes "плюс" only in the recognised
/// "распознавание … полировка/обработка" wording. Idempotent.
pub fn normalize_recognized_terms(text: &str) -> String {
    let tokens = word_tokens(text);
    let mut replacements: Vec<(usize, usize, String)> = Vec::new();
    let mut index = 0usize;
    while index < tokens.len() {
        let lower = tokens[index].lower.as_str();
        if matches!(lower, "элэм" | "эл-эм") {
            replacements.push((tokens[index].start, tokens[index].end, "LLM".to_string()));
            index += 1;
            continue;
        }
        if lower == "эл"
            && index + 1 < tokens.len()
            && matches!(tokens[index + 1].lower.as_str(), "эм" | "эм.")
            && gap_is_whitespace(text, tokens[index].end, tokens[index + 1].start)
        {
            replacements.push((
                tokens[index].start,
                tokens[index + 1].end,
                "LLM".to_string(),
            ));
            index += 2;
            continue;
        }
        if matches!(lower, "сирм" | "срм" | "си-ар-эм" | "сиарэм") {
            // CRM is dictated as "си ар эм"; live speech comes back as
            // "СиРМ" or "СРМ", none of which are Russian words, so the
            // replacement is unambiguous.
            replacements.push((tokens[index].start, tokens[index].end, "CRM".to_string()));
            index += 1;
            continue;
        }
        if lower == "си"
            && index + 2 < tokens.len()
            && matches!(tokens[index + 1].lower.as_str(), "ар" | "ар.")
            && matches!(tokens[index + 2].lower.as_str(), "эм" | "эм.")
            && gap_is_whitespace(text, tokens[index].end, tokens[index + 1].start)
            && gap_is_whitespace(text, tokens[index + 1].end, tokens[index + 2].start)
        {
            replacements.push((
                tokens[index].start,
                tokens[index + 2].end,
                "CRM".to_string(),
            ));
            index += 3;
            continue;
        }
        if lower == "агрн" {
            // The stressed "о" of ОГРН is often heard as "а"; АГРН is not a
            // Russian word, so the replacement is unambiguous.
            replacements.push((tokens[index].start, tokens[index].end, "ОГРН".to_string()));
            index += 1;
            continue;
        }
        if matches!(lower, "один" | "1")
            && index + 1 < tokens.len()
            && matches!(tokens[index + 1].lower.as_str(), "эс" | "эс.")
            && gap_is_whitespace(text, tokens[index].end, tokens[index + 1].start)
        {
            // "1С" is dictated as "один эс"; the ASR writes the spelled-out
            // form instead of the product name ("один ЭС"). A comma between
            // the words ("один, эс") keeps them separate on purpose.
            replacements.push((tokens[index].start, tokens[index + 1].end, "1С".to_string()));
            index += 2;
            continue;
        }
        if matches!(lower, "войсдек" | "войсдик" | "войс-дек" | "войс-дик")
        {
            // The app name is dictated as "войсдек"; ASR sometimes writes
            // "войсдик". Both map to the canonical product spelling.
            replacements.push((
                tokens[index].start,
                tokens[index].end,
                "VoiceDeck".to_string(),
            ));
            index += 1;
            continue;
        }
        if lower == "полюс" {
            let next = tokens
                .get(index + 1)
                .map(|item| item.lower.as_str())
                .unwrap_or("");
            if next.starts_with("полировк") || next.starts_with("обработк") {
                replacements.push((tokens[index].start, tokens[index].end, "плюс".to_string()));
            }
        }
        index += 1;
    }
    let result = apply_replacements(text, replacements);
    strip_initial_only_that_comma(&result)
}

/// Drop a comma in the particle "только что" only at the start of a sentence.
///
/// Mid-sentence "только" is the focus particle before a subordinate clause
/// ("Жаль только, что встречу отменили") and the comma must stay. Restricting
/// the rewrite to a sentence boundary keeps the model's filler fix without
/// touching correct punctuation.
fn strip_initial_only_that_comma(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    while let Some(relative) = text[cursor..].find(", что") {
        let position = cursor + relative;
        let before = &text[..position];
        let sentence_initial = before
            .strip_suffix("только")
            .or_else(|| before.strip_suffix("Только"))
            .is_some_and(|prefix| {
                let trimmed = prefix.trim_end();
                trimmed.is_empty()
                    || trimmed
                        .chars()
                        .last()
                        .is_some_and(|ch| matches!(ch, '.' | '!' | '?' | '…'))
            });
        if sentence_initial {
            out.push_str(&text[cursor..position]);
            cursor = position + 1;
        } else {
            out.push_str(&text[cursor..position + 1]);
            cursor = position + 1;
        }
    }
    out.push_str(&text[cursor..]);
    out
}

/// Spoken measurement units that follow a digit ("5 килограммов" -> "5 кг").
const UNIT_FORMS: &[(&str, &str)] = &[
    ("процент", "%"),
    ("процента", "%"),
    ("процентов", "%"),
    ("килограмм", "кг"),
    ("килограмма", "кг"),
    ("килограммов", "кг"),
    ("грамм", "г"),
    ("грамма", "г"),
    ("граммов", "г"),
    ("километр", "км"),
    ("километра", "км"),
    ("километров", "км"),
    ("миллиметр", "мм"),
    ("миллиметра", "мм"),
    ("миллиметров", "мм"),
    ("сантиметр", "см"),
    ("сантиметра", "см"),
    ("сантиметров", "см"),
    ("метр", "м"),
    ("метра", "м"),
    ("метров", "м"),
    ("миллилитр", "мл"),
    ("миллилитра", "мл"),
    ("миллилитров", "мл"),
    ("литр", "л"),
    ("литра", "л"),
    ("литров", "л"),
];

/// Replace a spelled-out unit after a number with its short form.
pub fn normalize_units(text: &str) -> String {
    let tokens = word_tokens(text);
    let mut replacements = Vec::new();
    for pair in tokens.windows(2) {
        let (number, unit) = (&pair[0], &pair[1]);
        if number.lower.is_empty() || !number.lower.chars().all(|ch| ch.is_ascii_digit()) {
            continue;
        }
        if !gap_is_whitespace(text, number.end, unit.start) {
            continue;
        }
        if let Some((_, short)) = UNIT_FORMS.iter().find(|(form, _)| *form == unit.lower) {
            if *short == "%" {
                // A percent sign sticks to the number: "12%", not "12 %".
                replacements.push((number.end, unit.end, (*short).to_string()));
            } else {
                replacements.push((unit.start, unit.end, (*short).to_string()));
            }
        }
    }
    apply_replacements(text, replacements)
}

/// Apply all deterministic ITN passes in pipeline order.
/// Number words that can stand alone as a count.
const COUNT_WORDS: &[(&str, u32)] = &[
    ("ноль", 0),
    ("нуль", 0),
    ("один", 1),
    ("одна", 1),
    ("раз", 1),
    ("два", 2),
    ("две", 2),
    ("три", 3),
    ("четыре", 4),
    ("пять", 5),
    ("шесть", 6),
    ("семь", 7),
    ("восемь", 8),
    ("девять", 9),
    ("десять", 10),
];

/// Digit form of a count token: "пять" -> "5", "четыре-пять" -> "4-5".
fn count_value(token: &str) -> Option<String> {
    let start = token.find(|ch: char| ch.is_alphabetic())?;
    let end = token
        .char_indices()
        .rev()
        .find(|(_, ch)| ch.is_alphabetic())
        .map(|(at, ch)| at + ch.len_utf8())?;
    let word = &token[start..end];
    let mut parts: Vec<String> = Vec::new();
    for part in word.split('-') {
        let lower: String = part.chars().flat_map(char::to_lowercase).collect();
        let (_, value) = COUNT_WORDS.iter().find(|(known, _)| *known == lower)?;
        parts.push(value.to_string());
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("-"))
    }
}

/// A run of three or more bare number words is a count, not prose:
/// `два три четыре пять` -> `2 3 4 5`. A single number or a pair keeps its
/// words ("пять причин", "два три раза"); hyphenated pairs such as
/// "пять-четыре" break the run and stay untouched.
pub fn normalize_number_runs(text: &str) -> String {
    struct Token {
        start: usize,
        end: usize,
        value: Option<String>,
    }
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut tokens: Vec<Token> = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i].1.is_whitespace() {
            i += 1;
            continue;
        }
        let start = chars[i].0;
        let mut j = i;
        while j < chars.len() && !chars[j].1.is_whitespace() {
            j += 1;
        }
        let end = chars.get(j).map(|(at, _)| *at).unwrap_or(text.len());
        tokens.push(Token {
            start,
            end,
            value: count_value(&text[start..end]),
        });
        i = j;
    }
    let mut out = String::with_capacity(text.len());
    let mut copied = 0usize;
    let mut index = 0usize;
    while index < tokens.len() {
        if tokens[index].value.is_none() {
            index += 1;
            continue;
        }
        let mut end = index;
        while end < tokens.len() && tokens[end].value.is_some() {
            end += 1;
        }
        if end - index < 3 {
            index = end;
            continue;
        }
        for token in &tokens[index..end] {
            let piece = &text[token.start..token.end];
            let Some(first) = piece.find(|ch: char| ch.is_alphabetic()) else {
                continue;
            };
            let last = piece
                .char_indices()
                .rev()
                .find(|(_, ch)| ch.is_alphabetic())
                .map(|(at, ch)| at + ch.len_utf8())
                .unwrap_or(first);
            out.push_str(&text[copied..token.start]);
            out.push_str(&piece[..first]);
            out.push_str(token.value.as_deref().unwrap_or_default());
            out.push_str(&piece[last..]);
            copied = token.end;
        }
        index = end;
    }
    out.push_str(&text[copied..]);
    out
}

pub fn normalize(text: &str) -> String {
    normalize_number_runs(&normalize_recognized_terms(&normalize_units(
        &normalize_phones(&normalize_technical_symbols(&normalize_wifi_terms(
            &normalize_times(&normalize_dates(&join_comma_phone_lists(text))),
        ))),
    )))
}

/// Preserve an utterance-final question mark when the cleanup model rewrote it
/// to a period. ASR already punctuation-marks Russian questions; the small
/// cleanup model occasionally flips the final mark when it also removes a
/// leading filler in the same phrase.
pub fn preserve_terminal_question(raw: &str, cleaned: &str) -> String {
    let raw_trimmed = raw.trim_end();
    let raw_ends_with_question = raw_trimmed
        .char_indices()
        .rev()
        .find(|(_, ch)| !matches!(ch, '»' | '”' | '"' | '\''))
        .is_some_and(|(_, ch)| ch == '?');
    if !raw_ends_with_question {
        return cleaned.to_string();
    }
    let trimmed = cleaned.trim_end();
    let trailing = &cleaned[trimmed.len()..];
    for (index, ch) in trimmed.char_indices().rev() {
        if matches!(ch, '»' | '”' | '"' | '\'') {
            continue;
        }
        if ch == '.' {
            let mut out = trimmed.to_string();
            out.replace_range(index..index + 1, "?");
            out.push_str(trailing);
            return out;
        }
        break;
    }
    cleaned.to_string()
}

#[cfg(test)]
mod number_run_tests {
    use super::normalize_number_runs;

    #[test]
    fn a_count_of_three_or_more_becomes_digits() {
        assert_eq!(normalize_number_runs("два три четыре пять"), "2 3 4 5");
        assert_eq!(
            normalize_number_runs("Раз, два, три, четыре, пять."),
            "1, 2, 3, 4, 5."
        );
        assert_eq!(
            normalize_number_runs("итог: 5, 4, 3, 2, 1."),
            "итог: 5, 4, 3, 2, 1."
        );
    }

    #[test]
    fn a_single_number_or_a_pair_stays_words() {
        assert_eq!(normalize_number_runs("пять причин"), "пять причин");
        assert_eq!(normalize_number_runs("два три раза"), "два три раза");
        assert_eq!(normalize_number_runs("пять-четыре три"), "пять-четыре три");
    }

    #[test]
    fn a_hyphenated_pair_joins_the_run() {
        assert_eq!(
            normalize_number_runs("раз два три четыре-пять"),
            "1 2 3 4-5"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{
        normalize, normalize_dates, normalize_phones, normalize_recognized_terms,
        normalize_technical_symbols, normalize_times, normalize_units, normalize_wifi_terms,
        preserve_terminal_question,
    };

    #[test]
    fn spelled_units_after_a_number_become_short_forms() {
        assert_eq!(
            normalize_units("взяли 5 килограммов груза"),
            "взяли 5 кг груза"
        );
        assert_eq!(normalize_units("выросло на 12 процентов"), "выросло на 12%");
        assert_eq!(normalize_units("пробежал 10 километров"), "пробежал 10 км");
        // A unit without a number and an existing short form stay untouched.
        assert_eq!(
            normalize_units("килограммов было много"),
            "килограммов было много"
        );
        assert_eq!(normalize_units("ровно 5 кг"), "ровно 5 кг");
    }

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
    fn formats_a_phone_read_as_a_comma_separated_list() {
        // Real dictation: the ASR writes the digits as an enumeration.
        assert_eq!(
            normalize("Номер телефона: 8, 4, 9, 5, 2, 3, 1, 20, 02."),
            "Номер телефона: +7 495 231-20-02."
        );
        assert_eq!(
            normalize("8, 4, 9, 5, 2, 3, 1, 20, 02."),
            "+7 495 231-20-02."
        );
        let once = normalize("8, 4, 9, 5, 2, 3, 1, 20, 02.");
        assert_eq!(normalize(&once), once);
    }

    #[test]
    fn comma_lists_that_are_not_phones_are_untouched() {
        for text in [
            // Six digits: not a phone.
            "Цены: 8, 4, 9, 5, 2, 3.",
            // Eleven digits but the leading group is not a lone 7/8.
            "Коды: 89, 4, 9, 5, 2, 3, 1, 20.",
            // A letter follows the list: a genuine enumeration.
            "Купи 8, 4, 9, 5, 2, 3, 1, 20, 02 штуки.",
        ] {
            assert_eq!(normalize(text), text);
        }
    }

    #[test]
    fn fixes_recognized_llm_and_plus() {
        assert_eq!(
            normalize_recognized_terms("которая обработки элэм, которая превращает"),
            "которая обработки LLM, которая превращает"
        );
        assert_eq!(
            normalize_recognized_terms("которая обработки эл эм превращает"),
            "которая обработки LLM превращает"
        );
        assert_eq!(
            normalize_recognized_terms("распознавание полюс полировка плюс обработка"),
            "распознавание плюс полировка плюс обработка"
        );
        assert_eq!(
            normalize_recognized_terms("уровень полюс обработка"),
            "уровень плюс обработка"
        );
        assert_eq!(
            normalize_recognized_terms("Только, что общался с клиентом"),
            "Только что общался с клиентом"
        );
        assert_eq!(
            normalize_recognized_terms("только, что пришёл"),
            "только что пришёл"
        );
        assert_eq!(
            normalize_recognized_terms("Привет. Только, что пришёл."),
            "Привет. Только что пришёл."
        );
        assert_eq!(
            normalize_recognized_terms("Жаль только, что встречу отменили."),
            "Жаль только, что встречу отменили."
        );
        assert_eq!(
            normalize_recognized_terms("Я только, что пришёл."),
            "Я только, что пришёл."
        );
    }

    #[test]
    fn fixes_recognized_ogrn_and_product_name() {
        assert_eq!(
            normalize_recognized_terms("Проверь АГРН поставщика в карточке."),
            "Проверь ОГРН поставщика в карточке."
        );
        assert_eq!(
            normalize_recognized_terms("Сверь агрн с выпиской."),
            "Сверь ОГРН с выпиской."
        );
        assert_eq!(
            normalize_recognized_terms("Запусти войсдик и проверь логи."),
            "Запусти VoiceDeck и проверь логи."
        );
        assert_eq!(
            normalize_recognized_terms("Сравни настройки войсдек."),
            "Сравни настройки VoiceDeck."
        );
        let once = normalize_recognized_terms("Проверь АГРН и войсдик.");
        assert_eq!(normalize_recognized_terms(&once), once);
    }

    #[test]
    fn fixes_spelled_out_one_c() {
        assert_eq!(
            normalize_recognized_terms("Создай отчёт в один ЭС."),
            "Создай отчёт в 1С."
        );
        assert_eq!(
            normalize_recognized_terms("работаю с один эс и CRM"),
            "работаю с 1С и CRM"
        );
        assert_eq!(normalize_recognized_terms("в 1 эс"), "в 1С");
        assert_eq!(normalize_recognized_terms("уже в 1С"), "уже в 1С");
        assert_eq!(
            normalize_recognized_terms("перенеси один, эс отдельно"),
            "перенеси один, эс отдельно"
        );
        let once = normalize_recognized_terms("Сверь один эс и 1 эс.");
        assert_eq!(normalize_recognized_terms(&once), once);
    }

    #[test]
    fn fixes_spelled_out_crm() {
        assert_eq!(
            normalize_recognized_terms("оставляют СиРМ в Битриксе"),
            "оставляют CRM в Битриксе"
        );
        assert_eq!(
            normalize_recognized_terms("СРМ из Битрикса перенесли"),
            "CRM из Битрикса перенесли"
        );
        assert_eq!(
            normalize_recognized_terms("проверь си ар эм и си-ар-эм"),
            "проверь CRM и CRM"
        );
        assert_eq!(normalize_recognized_terms("уже в CRM"), "уже в CRM");
        assert_eq!(
            normalize_recognized_terms("си, ар, эм по отдельности"),
            "си, ар, эм по отдельности"
        );
        let once = normalize_recognized_terms("СиРМ и CRM в одном отчёте");
        assert_eq!(normalize_recognized_terms(&once), once);
    }

    #[test]
    fn leaves_non_term_words_untouched() {
        for text in [
            "агра и агроном приехали",
            "войс декларирует правила",
            "обычный текст без терминов.",
        ] {
            assert_eq!(normalize_recognized_terms(text), text);
        }
    }

    #[test]
    fn keeps_meaningful_polyus_and_normal_speech() {
        assert_eq!(
            normalize_recognized_terms("на северный полюс мы не поедем"),
            "на северный полюс мы не поедем"
        );
        assert_eq!(
            normalize_recognized_terms("электричка и эмодзи"),
            "электричка и эмодзи"
        );
        let once = normalize_recognized_terms("распознавание полюс полировка");
        assert_eq!(normalize_recognized_terms(&once), once);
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

    #[test]
    fn formats_spoken_calendar_dates() {
        for (input, expected) in [
            ("встреча пятнадцатого марта", "встреча 15 марта"),
            ("Пятнадцатое Марта", "15 марта"),
            ("первое января", "1 января"),
            ("двадцать третье февраля", "23 февраля"),
            ("тридцать первого декабря", "31 декабря"),
            ("двадцать девятое февраля", "29 февраля"),
        ] {
            assert_eq!(normalize_dates(input), expected, "{input}");
            let once = normalize_dates(input);
            assert_eq!(normalize_dates(&once), once, "not idempotent: {input}");
        }
    }

    #[test]
    fn formats_spoken_date_ranges() {
        for (input, expected) in [
            (
                "вернемся девятнадцатого тире-двадцать первого января",
                "вернемся 19–21 января",
            ),
            (
                "девятнадцатого тире двадцать первого января",
                "19–21 января",
            ),
            (
                "с тридцатого тире-тридцать первого декабря",
                "с 30–31 декабря",
            ),
        ] {
            assert_eq!(normalize_dates(input), expected, "{input}");
            let once = normalize_dates(input);
            assert_eq!(normalize_dates(&once), once, "not idempotent: {input}");
        }
    }

    #[test]
    fn dates_do_not_rewrite_ordinary_ordinals() {
        for text in [
            "первое время",
            "третье задание",
            "пятнадцатого числа",
            "двадцать третье задание",
            "тридцать второе марта",
            "марта",
        ] {
            assert_eq!(normalize_dates(text), text, "{text}");
        }
    }

    #[test]
    fn formats_spoken_clock_times() {
        for (input, expected) in [
            ("В двенадцать тридцать начнём", "В 12:30 начнём"),
            ("встреча в три часа тридцать минут", "встреча в 3:30"),
            ("в двенадцать ноль-ноль", "в 12:00"),
            ("в двадцать три тридцать", "в 23:30"),
            ("в двадцать три тридцать минут", "в 23:30"),
            ("в 12 часов 30 минут", "в 12:30"),
            ("в час тридцать", "в 1:30"),
            ("в двенадцать пять минут", "в 12:05"),
        ] {
            assert_eq!(normalize_times(input), expected, "{input}");
            let once = normalize_times(input);
            assert_eq!(normalize_times(&once), once, "not idempotent: {input}");
        }
    }

    #[test]
    fn times_do_not_rewrite_durations_or_ambiguous_hours() {
        for text in [
            "в двадцать три",
            "В два часа я приду домой.",
            "Он вернётся в два часа.",
            "заняло два часа тридцать минут",
            "в тридцать минут",
            "в двенадцать пять",
            "в 12:30",
            "в пять минут",
        ] {
            assert_eq!(normalize_times(text), text, "{text}");
        }
    }

    #[test]
    fn phone_separators_include_typographic_spaces() {
        assert_eq!(
            normalize_phones(
                "+7\u{00a0}4\u{202f}9\u{2011}5\u{00a0}1\u{00a0}2\u{00a0}3\u{00a0}4\u{00a0}5\u{00a0}6\u{00a0}7"
            ),
            "+7 495 123-45-67"
        );
        assert_eq!(
            normalize_phones("+ 7 (4 9 5) 1 2 3 4 5 6 7"),
            "+7 495 123-45-67"
        );
    }

    #[test]
    fn combined_itn_formats_dates_times_and_technical_text() {
        assert_eq!(
            normalize("встреча пятнадцатого марта в три часа тридцать минут"),
            "встреча 15 марта в 3:30"
        );
        assert_eq!(
            normalize("файл cleanup нижнее подчёркивание int 8"),
            "файл cleanup_int8"
        );
        for input in [
            "встреча пятнадцатого марта в три часа тридцать минут",
            "файл cleanup нижнее подчёркивание int 8",
            "в двенадцать ноль-ноль",
        ] {
            let once = normalize(input);
            assert_eq!(normalize(&once), once, "not idempotent: {input}");
        }
    }

    #[test]
    fn preserves_terminal_question_mark_rewritten_by_model() {
        assert_eq!(
            preserve_terminal_question(
                "А если поехать в Китай на 1 неделю в апреле, то куда посоветуешь, чтобы не было дождей и было не жарко?",
                "А если поехать в Китай на 1 неделю в апреле, то куда посоветуешь, чтобы не было дождей и было не жарко.",
            ),
            "А если поехать в Китай на 1 неделю в апреле, то куда посоветуешь, чтобы не было дождей и было не жарко?"
        );
        assert_eq!(
            preserve_terminal_question("Ты где?", "Ты где? "),
            "Ты где? "
        );
        assert_eq!(
            preserve_terminal_question("Это тест.", "Ты где?"),
            "Ты где?"
        );
        assert_eq!(
            preserve_terminal_question("Он спросил: «Где?»", "Он спросил: «Где.»"),
            "Он спросил: «Где?»"
        );
    }
}
