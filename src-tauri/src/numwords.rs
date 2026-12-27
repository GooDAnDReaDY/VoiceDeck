//! Russian cardinal numbers as words (#453): digits → "прописью".
//!
//! Covers 0..=999_999_999_999 in the nominative case (the form a dictation
//! uses in a standalone phrase). Scales follow the usual Russian plural
//! rules; thousands use the feminine form ("одна тысяча", "две тысячи").

const UNITS_M: [&str; 10] = [
    "ноль",
    "один",
    "два",
    "три",
    "четыре",
    "пять",
    "шесть",
    "семь",
    "восемь",
    "девять",
];
const UNITS_F: [&str; 10] = [
    "ноль",
    "одна",
    "две",
    "три",
    "четыре",
    "пять",
    "шесть",
    "семь",
    "восемь",
    "девять",
];
const TEENS: [&str; 10] = [
    "десять",
    "одиннадцать",
    "двенадцать",
    "тринадцать",
    "четырнадцать",
    "пятнадцать",
    "шестнадцать",
    "семнадцать",
    "восемнадцать",
    "девятнадцать",
];
const TENS: [&str; 10] = [
    "",
    "десять",
    "двадцать",
    "тридцать",
    "сорок",
    "пятьдесят",
    "шестьдесят",
    "семьдесят",
    "восемьдесят",
    "девяносто",
];
const HUNDREDS: [&str; 10] = [
    "",
    "сто",
    "двести",
    "триста",
    "четыреста",
    "пятьсот",
    "шестьсот",
    "семьсот",
    "восемьсот",
    "девятьсот",
];

fn plural(n: u64, one: &'static str, few: &'static str, many: &'static str) -> &'static str {
    let last_two = n % 100;
    if (11..=19).contains(&last_two) {
        return many;
    }
    match n % 10 {
        1 => one,
        2..=4 => few,
        _ => many,
    }
}

/// 1..=999 with an optional feminine form for the 1 and 2.
fn group3(n: u64, feminine: bool) -> String {
    let mut parts: Vec<String> = Vec::new();
    let hundreds = (n / 100) as usize;
    let rest = (n % 100) as usize;
    if hundreds > 0 {
        parts.push(HUNDREDS[hundreds].to_string());
    }
    if (10..=19).contains(&rest) {
        parts.push(TEENS[rest - 10].to_string());
    } else {
        let tens = rest / 10;
        let unit = rest % 10;
        if tens > 0 {
            parts.push(TENS[tens].to_string());
        }
        if unit > 0 {
            parts.push(
                if feminine {
                    UNITS_F[unit]
                } else {
                    UNITS_M[unit]
                }
                .to_string(),
            );
        }
    }
    parts.join(" ")
}

/// Scales: (divisor, one, few, many).
const SCALES: [(u64, &str, &str, &str); 3] = [
    (1_000_000_000, "миллиард", "миллиарда", "миллиардов"),
    (1_000_000, "миллион", "миллиона", "миллионов"),
    (1_000, "тысяча", "тысячи", "тысяч"),
];

/// Any number up to 999 999 999 999 written as Russian words; `None` when
/// the value is out of range.
pub fn ru(n: u64) -> Option<String> {
    if n == 0 {
        return Some(UNITS_M[0].to_string());
    }
    if n > 999_999_999_999 {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    let mut rest = n;
    for (divisor, one, few, many) in SCALES {
        let group = rest / divisor;
        if group > 0 {
            // Thousands are feminine ("одна тысяча", "две тысячи").
            let feminine = divisor == 1_000;
            parts.push(format!(
                "{} {}",
                group3(group, feminine),
                plural(group, one, few, many)
            ));
            rest %= divisor;
        }
    }
    if rest > 0 {
        parts.push(group3(rest, false));
    }
    Some(parts.join(" "))
}

#[cfg(test)]
mod tests {
    use super::ru;

    #[test]
    fn small_and_teen_numbers() {
        assert_eq!(ru(0).unwrap(), "ноль");
        assert_eq!(ru(1).unwrap(), "один");
        assert_eq!(ru(2).unwrap(), "два");
        assert_eq!(ru(10).unwrap(), "десять");
        assert_eq!(ru(11).unwrap(), "одиннадцать");
        assert_eq!(ru(19).unwrap(), "девятнадцать");
        assert_eq!(ru(21).unwrap(), "двадцать один");
        assert_eq!(ru(79).unwrap(), "семьдесят девять");
        assert_eq!(ru(150).unwrap(), "сто пятьдесят");
        assert_eq!(ru(999).unwrap(), "девятьсот девяносто девять");
    }

    #[test]
    fn thousands_use_feminine_and_plural_rules() {
        assert_eq!(ru(1_000).unwrap(), "одна тысяча");
        assert_eq!(ru(2_000).unwrap(), "две тысячи");
        assert_eq!(ru(5_000).unwrap(), "пять тысяч");
        assert_eq!(ru(21_000).unwrap(), "двадцать одна тысяча");
        assert_eq!(ru(11_000).unwrap(), "одиннадцать тысяч");
        assert_eq!(ru(1_234).unwrap(), "одна тысяча двести тридцать четыре");
    }

    #[test]
    fn millions_and_billions() {
        assert_eq!(ru(1_000_000).unwrap(), "один миллион");
        assert_eq!(ru(2_000_000).unwrap(), "два миллиона");
        assert_eq!(ru(5_000_000).unwrap(), "пять миллионов");
        assert_eq!(ru(1_000_000_000).unwrap(), "один миллиард");
        assert_eq!(ru(2_024).unwrap(), "две тысячи двадцать четыре");
    }

    #[test]
    fn out_of_range_is_none() {
        assert!(ru(1_000_000_000_000).is_none());
    }
}
