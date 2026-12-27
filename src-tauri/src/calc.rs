//! Deterministic inline arithmetic for spoken "посчитай …" requests.
//!
//! The cleanup model must never be asked to calculate: a small model may
//! restate the expression or invent a result. This parser only handles the
//! four basic operations, parentheses and decimal points, and appends the
//! answer to the dictation without touching the surrounding text.

const TRIGGERS: &[&str] = &[
    "сколько будет",
    "посчитайте",
    "посчитаем",
    "посчитай",
    "calculate",
    "compute",
];

/// Append `= result` after the first valid arithmetic expression that follows
/// a spoken trigger. Returns `None` when there is no trigger, no expression,
/// or the expression is invalid (division by zero included).
pub fn apply(text: &str) -> Option<String> {
    for trigger in TRIGGERS {
        let mut from = 0usize;
        while let Some((_trigger_start, trigger_end)) =
            crate::text_case::find_word_ci(text, trigger, from)
        {
            from = trigger_end;
            let mut start = trigger_end;
            while start < text.len() {
                let ch = text[start..].chars().next()?;
                if ch.is_whitespace() || ch == ':' || ch == ',' {
                    start += ch.len_utf8();
                } else {
                    break;
                }
            }
            if let Some(result) = apply_at(text, start) {
                return Some(result);
            }
        }
    }
    None
}

fn apply_at(text: &str, start: usize) -> Option<String> {
    let mut end = start;
    while end < text.len() {
        let ch = text[end..].chars().next()?;
        if ch == '.' {
            // A decimal point sits between two digits; a sentence period
            // ends the expression.
            let prev = text[..end].chars().next_back();
            let next = text[end + 1..].chars().next();
            if prev.is_some_and(|c| c.is_ascii_digit()) && next.is_some_and(|c| c.is_ascii_digit())
            {
                end += 1;
                continue;
            }
            break;
        }
        if matches!(ch, '!' | '?' | ';' | ',' | '\n' | '\r')
            || !(ch.is_ascii_digit()
                || ch.is_whitespace()
                || matches!(
                    ch,
                    '+' | '-' | '*' | '/' | '×' | '÷' | '(' | ')' | '—' | '–'
                ))
        {
            break;
        }
        end += ch.len_utf8();
    }
    let expression = text[start..end].trim();
    // "10-15 минут" is a range with a unit, not a subtraction (#449): a bare
    // `number-number` that runs into a word is left alone.
    let runs_into_word = text[end..]
        .trim_start()
        .chars()
        .next()
        .is_some_and(|c| c.is_alphabetic());
    if runs_into_word && is_bare_range(expression) {
        return None;
    }
    let value = evaluate(expression)?;
    let expression_end = start + text[start..end].trim_end().len();
    let mut out = String::with_capacity(text.len() + 12);
    out.push_str(&text[..expression_end]);
    out.push_str(" = ");
    out.push_str(&format_value(value));
    out.push_str(&text[expression_end..]);
    Some(out)
}

/// Whether the expression is nothing but `number-number`: the shape of a
/// range ("10-15", "3 – 7") rather than of a subtraction someone asks for.
fn is_bare_range(expression: &str) -> bool {
    let joined = expression.split_whitespace().collect::<String>();
    let numeric = |part: &str| {
        !part.is_empty()
            && !part.ends_with('.')
            && part.chars().all(|c| c.is_ascii_digit() || c == '.')
    };
    let mut parts = joined.split(['-', '—', '–']);
    let (first, second) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    parts.next().is_none() && numeric(first) && numeric(second)
}

/// Evaluate one arithmetic expression. Returns `None` for anything the
/// tokenizer or parser does not fully understand.
pub fn evaluate(expression: &str) -> Option<f64> {
    let mut parser = Parser::new(expression);
    let value = parser.expression()?;
    parser.skip_spaces();
    if parser.pos != parser.chars.len() || !value.is_finite() || value.abs() > 1e12 {
        return None;
    }
    Some(value)
}

fn format_value(value: f64) -> String {
    if value.abs() < 1e-9 {
        return "0".into();
    }
    let rounded = value.round();
    if (value - rounded).abs() < 1e-9 {
        return format!("{:.0}", rounded);
    }
    let mut s = format!("{value:.6}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    s
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    depth: usize,
}

impl Parser {
    fn new(text: &str) -> Self {
        Self {
            chars: text.chars().collect(),
            pos: 0,
            depth: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn skip_spaces(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.pos += 1;
        }
    }

    fn expression(&mut self) -> Option<f64> {
        let mut value = self.term()?;
        loop {
            self.skip_spaces();
            match self.peek() {
                Some('+') => {
                    self.pos += 1;
                    value += self.term()?;
                }
                Some('-') | Some('—') | Some('–') => {
                    self.pos += 1;
                    value -= self.term()?;
                }
                _ => return Some(value),
            }
        }
    }

    fn term(&mut self) -> Option<f64> {
        let mut value = self.factor()?;
        loop {
            self.skip_spaces();
            match self.peek() {
                Some('*') | Some('×') => {
                    self.pos += 1;
                    value *= self.factor()?;
                }
                Some('/') | Some('÷') => {
                    self.pos += 1;
                    let divisor = self.factor()?;
                    if divisor.abs() < 1e-12 {
                        return None;
                    }
                    value /= divisor;
                }
                _ => return Some(value),
            }
        }
    }

    fn factor(&mut self) -> Option<f64> {
        if self.depth >= 64 {
            return None;
        }
        self.depth += 1;
        let value = self.factor_inner();
        self.depth -= 1;
        value
    }

    fn factor_inner(&mut self) -> Option<f64> {
        self.skip_spaces();
        match self.peek() {
            Some('+') => {
                self.pos += 1;
                self.factor()
            }
            Some('-') | Some('—') | Some('–') => {
                self.pos += 1;
                Some(-self.factor()?)
            }
            Some('(') => {
                self.pos += 1;
                let value = self.expression()?;
                self.skip_spaces();
                if self.peek() != Some(')') {
                    return None;
                }
                self.pos += 1;
                Some(value)
            }
            _ => self.number(),
        }
    }

    fn number(&mut self) -> Option<f64> {
        self.skip_spaces();
        let start = self.pos;
        let mut seen_digit = false;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
            seen_digit = true;
        }
        if self.peek() == Some('.') {
            self.pos += 1;
            while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                self.pos += 1;
                seen_digit = true;
            }
        }
        if !seen_digit {
            self.pos = start;
            return None;
        }
        let value: String = self.chars[start..self.pos].iter().collect();
        value.parse().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::{apply, evaluate};

    #[test]
    fn addition_is_appended_after_the_expression() {
        assert_eq!(
            apply("А теперь посчитаем: 2 + 3 + 5 + 9."),
            Some("А теперь посчитаем: 2 + 3 + 5 + 9 = 19.".into())
        );
    }

    #[test]
    fn unary_signs_and_clause_boundaries_are_preserved() {
        assert_eq!(
            super::apply("посчитай -2 + 3").as_deref(),
            Some("посчитай -2 + 3 = 1")
        );
        assert_eq!(
            super::apply("посчитай: —5").as_deref(),
            Some("посчитай: —5 = -5")
        );
        assert_eq!(
            super::apply("посчитай 2+2, пожалуйста").as_deref(),
            Some("посчитай 2+2 = 4, пожалуйста")
        );
        assert_eq!(
            super::apply("посчитай это, потом посчитай 2+2").as_deref(),
            Some("посчитай это, потом посчитай 2+2 = 4")
        );
    }

    #[test]
    fn parser_depth_is_bounded() {
        let expression = format!("{}1{}", "(".repeat(200), ")".repeat(200));
        assert!(super::evaluate(&expression).is_none());
    }

    #[test]
    fn unicode_case_expansion_before_trigger_is_safe() {
        let text = "İİİİ посчитай 2+2";
        assert_eq!(super::apply(text).as_deref(), Some("İİİİ посчитай 2+2 = 4"));
    }

    #[test]
    fn an_em_dash_is_minus() {
        assert_eq!(
            apply("посчитай 2 + 3 — 5 + 9"),
            Some("посчитай 2 + 3 — 5 + 9 = 9".into())
        );
    }

    #[test]
    fn precedence_and_parentheses() {
        assert_eq!(evaluate("2 + 3 * 5"), Some(17.0));
        assert_eq!(evaluate("(2 + 3) * 5"), Some(25.0));
        assert_eq!(evaluate("10 / 4"), Some(2.5));
        assert_eq!(evaluate("-2 + 3"), Some(1.0));
    }

    #[test]
    fn invalid_input_is_left_alone() {
        assert_eq!(apply("просто текст"), None);
        assert_eq!(apply("посчитай 2 +"), None);
        assert_eq!(apply("посчитай 2 / 0"), None);
        assert_eq!(evaluate("2 + abc"), None);
    }

    #[test]
    fn triggers_need_word_boundaries() {
        assert_eq!(apply("перепосчитай 2+2"), None);
    }

    #[test]
    fn a_number_range_with_a_unit_is_not_arithmetic() {
        // "10-15 минут" names a span; only a subtraction is computed (#449).
        assert_eq!(apply("посчитай 10-15 минут"), None);
        assert_eq!(apply("посчитай 10 - 15 минут"), None);
        assert_eq!(apply("займёт 10 – 15 минут, посчитай 10-15 минут"), None);
        // A real subtraction, with or without a unit, still gets its result.
        assert_eq!(
            apply("посчитай 10-15").as_deref(),
            Some("посчитай 10-15 = -5")
        );
        assert_eq!(
            apply("посчитай 2+2 рубля").as_deref(),
            Some("посчитай 2+2 = 4 рубля")
        );
    }
}
