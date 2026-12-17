//! Deterministic cleanup decoder: `(raw_text, labels) -> cleaned text`.
//!
//! This is a faithful port of the Python reference implementation used to
//! train the cleanup model (`training/cleanup/align_labels.py`), restricted to
//! the inference path: `extract_units`, `cleanup_from_labels` and
//! `_quote_wrappers`, plus `schema.protected_spans` from
//! `training/cleanup/schema.py`. Training-only helpers (`align_pair`,
//! `target_punctuation`, CLI) are intentionally not ported.
//!
//! The decoder only applies allowed edits: it never deletes a word that is not
//! a recognized filler, an exact adjacent repeat, or part of a repair block
//! that contains a repair marker. Everything else is kept verbatim, which is
//! what makes the model safe on unseen context.
//!
//! Byte offsets are used throughout; Python's implementation indexes by code
//! point, but slicing behaviour is identical for valid UTF-8.
//!
//! Parity with the Python implementation is covered by
//! `tests/fixtures/decoder_cases.json`.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use fancy_regex::Regex;

/// A word or an opaque protected span (URL, path, code, number, ...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    pub text: String,
    /// Byte offset of the first character in the raw text.
    pub start: usize,
    /// Byte offset one past the last character in the raw text.
    pub end: usize,
    pub protected: bool,
}

/// One label row per raw unit. Values match the Python schema names:
/// `delete` is `KEEP`, `FILLER_VOCAL`, `FILLER_DISCOURSE`, `REPEAT`,
/// `B-REPAIR` or `I-REPAIR`; `punct_after` is `none`, `,`, `.`, `?`, `!`,
/// `:`, `;`, `—` or `\n`; `case` is `keep`, `capitalize`, `lower` or `upper`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub delete: String,
    pub punct_after: String,
    pub case: String,
}

impl Label {
    /// Convenience constructor for tests and model-output adapters.
    pub fn new(delete: &str, punct_after: &str, case: &str) -> Self {
        Self {
            delete: delete.to_string(),
            punct_after: punct_after.to_string(),
            case: case.to_string(),
        }
    }
}

// ---------------------------------------------------------------------------
// Constants (verbatim from training/cleanup/align_labels.py).
// ---------------------------------------------------------------------------

const VOCAL_FILLERS: &[&str] = &[
    "ah", "erm", "oh", "uh", "uhh", "um", "м", "мм", "э", "э-э", "эм", "ээ",
];

const DISCOURSE_PHRASES: &[&[&str]] = &[
    &["как", "бы"],
    &["you", "know"],
    &["i", "mean"],
    &["sort", "of"],
];

const DISCOURSE_SINGLE: &[&str] = &[
    "actually",
    "kinda",
    "like",
    "well",
    "вот",
    "вроде",
    "короче",
    "ну",
    "типа",
];

const LOWERCASE_FUNCTION_WORDS: &[&str] = &[
    "a",
    "an",
    "and",
    "are",
    "as",
    "at",
    "be",
    "but",
    "by",
    "for",
    "from",
    "he",
    "her",
    "his",
    "i",
    "in",
    "is",
    "it",
    "my",
    "no",
    "not",
    "of",
    "on",
    "or",
    "our",
    "she",
    "that",
    "the",
    "their",
    "these",
    "they",
    "this",
    "those",
    "to",
    "was",
    "we",
    "were",
    "with",
    "you",
    "your",
    "а",
    "бы",
    "в",
    "вам",
    "вас",
    "во",
    "восемнадцать",
    "восемь",
    "восемьдесят",
    "вы",
    "выбери",
    "где",
    "даже",
    "дай",
    "два",
    "двадцать",
    "две",
    "двенадцать",
    "девяносто",
    "девятнадцать",
    "девять",
    "десять",
    "для",
    "до",
    "добавь",
    "его",
    "ее",
    "ей",
    "ему",
    "если",
    "еще",
    "ещё",
    "её",
    "же",
    "значит",
    "наоборот",
    "наконец",
    "кстати",
    "например",
    "конечно",
    "следовательно",
    "впрочем",
    "вчера",
    "сегодня",
    "завтра",
    "утром",
    "вечером",
    "днём",
    "днем",
    "ночью",
    "сейчас",
    "спасибо",
    "правду",
    "за",
    "забронируй",
    "запиши",
    "запусти",
    "зарезервируй",
    "зачем",
    "здесь",
    "и",
    "из",
    "или",
    "им",
    "исправь",
    "их",
    "к",
    "как",
    "ко",
    "когда",
    "которая",
    "которое",
    "которые",
    "который",
    "купи",
    "ли",
    "между",
    "меня",
    "мне",
    "мной",
    "мы",
    "на",
    "над",
    "найди",
    "нам",
    "напиши",
    "напомни",
    "нас",
    "настрой",
    "не",
    "ни",
    "но",
    "о",
    "об",
    "обнови",
    "объясни",
    "один",
    "одиннадцать",
    "одна",
    "одно",
    "он",
    "она",
    "они",
    "оно",
    "оплати",
    "от",
    "открой",
    "отправь",
    "перед",
    "перезвони",
    "перенеси",
    "по",
    "под",
    "подготовь",
    "позвони",
    "покажи",
    "после",
    "поставь",
    "потом",
    "потому",
    "почему",
    "поэтому",
    "презентуй",
    "при",
    "пришли",
    "про",
    "проверь",
    "пятнадцать",
    "пять",
    "пятьдесят",
    "с",
    "сделай",
    "себе",
    "себя",
    "семнадцать",
    "семь",
    "семьдесят",
    "скажи",
    "скинь",
    "со",
    "собой",
    "сорок",
    "сохрани",
    "сравни",
    "сто",
    "та",
    "так",
    "там",
    "те",
    "тебе",
    "тебя",
    "тем",
    "то",
    "тобой",
    "только",
    "тот",
    "три",
    "тридцать",
    "тринадцать",
    "тут",
    "ты",
    "тысяча",
    "у",
    "удали",
    "уже",
    "чем",
    "через",
    "четыре",
    "четырнадцать",
    "что",
    "шестнадцать",
    "шесть",
    "шестьдесят",
    "эта",
    "эти",
    "это",
    "этот",
    "я",
];

/// Deterministic brand/tech surface restoration for lowercased raw input.
/// Applied only to unprotected units; protected mixed-case spans already keep
/// their exact bytes.
const CANONICAL_SURFACE: &[(&str, &str)] = &[
    ("ai", "AI"),
    ("api", "API"),
    ("cd", "CD"),
    ("ci", "CI"),
    ("claude", "Claude"),
    ("cli", "CLI"),
    ("docker", "Docker"),
    ("excel", "Excel"),
    ("fastapi", "FastAPI"),
    ("gigaam", "GigaAM"),
    ("github", "GitHub"),
    ("gitlab", "GitLab"),
    ("iphone", "iPhone"),
    ("json", "JSON"),
    ("kubernetes", "Kubernetes"),
    ("linux", "Linux"),
    ("llama", "Llama"),
    ("llm", "LLM"),
    ("macos", "macOS"),
    ("mcp", "MCP"),
    ("mistral", "Mistral"),
    ("node", "Node"),
    ("ollama", "Ollama"),
    ("openai", "OpenAI"),
    ("parakeet", "Parakeet"),
    ("pdf", "PDF"),
    ("postgresql", "PostgreSQL"),
    ("powerpoint", "PowerPoint"),
    ("pr", "PR"),
    ("python", "Python"),
    ("qwen", "Qwen"),
    ("redis", "Redis"),
    ("rust", "Rust"),
    ("sdk", "SDK"),
    ("sql", "SQL"),
    ("telegram", "Telegram"),
    ("terraform", "Terraform"),
    ("ui", "UI"),
    ("url", "URL"),
    ("vllm", "vLLM"),
    ("whatsapp", "WhatsApp"),
    ("whisper", "Whisper"),
    ("windows", "Windows"),
    ("yaml", "YAML"),
    ("youtube", "YouTube"),
    ("ип", "ИП"),
    ("ндс", "НДС"),
    ("ооо", "ООО"),
];

/// Russian name forms used as capitalized proper nouns; keep their case when
/// raw ASR capitalization follows a colon/dash.
const PROPER_CASE_WORDS: &[&str] = &[
    "алексеем",
    "алексей",
    "алексей николаевич",
    "алексею",
    "алексея",
    "анна",
    "анна сергеевна",
    "анне",
    "анной",
    "анну",
    "анны",
    "дмитрием",
    "дмитрий",
    "дмитрий александрович",
    "дмитрию",
    "дмитрия",
    "дон",
    "екатерина",
    "екатерина павловна",
    "екатерине",
    "екатериной",
    "екатерину",
    "иван",
    "иван петрович",
    "иван сергеевич",
    "ивана",
    "иваном",
    "ивану",
    "марией",
    "марии",
    "марию",
    "мария",
    "мария ивановна",
    "наталье",
    "натальей",
    "наталью",
    "наталья",
    "ольга",
    "ольга николаевна",
    "ольге",
    "ольгой",
    "ольгу",
    "павел",
    "павел андреевич",
    "павла",
    "павлом",
    "павлу",
    "сергеем",
    "сергей",
    "сергей владимирович",
    "сергею",
    "сергея",
];

const REPAIR_MARKERS: &[&str] = &[
    "actually",
    "rather",
    "вернее",
    "есть",
    "нет",
    "то",
    "точнее",
];

const CLAUSE_COMMA_NEXT: &[&str] = &[
    "а",
    "где",
    "если",
    "когда",
    "которая",
    "которое",
    "которые",
    "который",
    "куда",
    "но",
    "однако",
    "пожалуйста",
    "потому",
    "поэтому",
    "причем",
    "причём",
    "хотя",
    "что",
    "чтобы",
];

const INTRO_COMMA_WORDS: &[&str] = &[
    "в-пятых",
    "в-третьих",
    "в-четвёртых",
    "во-вторых",
    "во-первых",
    "впрочем",
    "значит",
    "конечно",
    "кстати",
    "наконец",
    "наоборот",
    "например",
    "пожалуйста",
    "следовательно",
    "сожалению",
];

// Intro words that are unambiguously followed by a comma on unpunctuated
// dictation. Ambiguous words ("наконец", "значит", "наоборот") are left to
// the model: they can be sentence members without a comma.
const INTRO_ALWAYS_COMMA_WORDS: &[&str] = &[
    "в-пятых",
    "в-третьих",
    "в-четвёртых",
    "во-вторых",
    "во-первых",
    "впрочем",
    "например",
    "конечно",
    "кстати",
    "следовательно",
];

const SENTENCE_PERIOD_NEXT: &[&str] = &[
    "анна",
    "важно",
    "война",
    "выбери",
    "дай",
    "добавь",
    "забронируй",
    "запиши",
    "запусти",
    "зарезервируй",
    "исправь",
    "купи",
    "мастер",
    "много",
    "найди",
    "напиши",
    "напомни",
    "настрой",
    "обнови",
    "объясни",
    "однажды",
    "оплати",
    "открой",
    "отправь",
    "передай",
    "перенеси",
    "подготовь",
    "позвони",
    "поздней",
    "поздним",
    "покажи",
    "помни",
    "поставь",
    "принеси",
    "проверь",
    "сделай",
    "скажи",
    "скинь",
    "сохрани",
    "список",
    "сравни",
    "тихий",
    "удали",
];

const COLON_CUE_WORDS: &[&str] = &["важно", "дел", "помни", "цитату"];
const SEMICOLON_NEXT_WORDS: &[&str] = &["потом"];
const DASH_CUE_WORDS: &[&str] = &["дон", "каренина", "маргарита", "мир", "ночь", "товарища"];

// Cues that introduce a quoted title/name directly, without punctuation
// before the opening quote ("файл «...»", "компания «...»"). "цитату" is not
// here: "Прочитай цитату: «...»" keeps its colon.
const QUOTE_INTRO_CUES: &[&str] = &[
    "компания",
    "компании",
    "компанию",
    "проект",
    "файл",
    "файла",
    "файлу",
    "книга",
    "книге",
    "книгу",
    "фильм",
    "фильма",
    "фильме",
    "статья",
    "статье",
    "статью",
    "журнал",
    "журнале",
    "журнала",
    "слово",
    "слова",
    "словом",
    "текст",
    "текста",
    "текстом",
    "названием",
    "документ",
    "документа",
    "документом",
];
const COLON_BAD_NEXT: &[&str] = &[
    "с",
    "со",
    "на",
    "в",
    "во",
    "к",
    "ко",
    "по",
    "из",
    "от",
    "до",
    "за",
    "у",
    "о",
    "об",
    "для",
    "при",
    "про",
    "через",
    "после",
    "перед",
    "под",
    "над",
    "между",
    "и",
    "а",
    "но",
    "или",
];
const SUBORDINATE_COMMA_NEXT: &[&str] = &[
    "что",
    "чтобы",
    "как",
    "если",
    "когда",
    "где",
    "куда",
    "почему",
    "зачем",
    "который",
    "которая",
    "которое",
    "которые",
    "хотя",
    "потому",
    "поэтому",
    "причем",
    "причём",
];

const COMPOUND_NUMBER_WORDS: &[&str] = &[
    "восемнадцати",
    "восемнадцать",
    "восемь",
    "восемьдесят",
    "восемьсот",
    "восемью",
    "восьми",
    "восьмидесяти",
    "восьмисот",
    "восьмой",
    "восьмом",
    "второй",
    "втором",
    "два",
    "двадцати",
    "двадцатом",
    "двадцатый",
    "двадцать",
    "две",
    "двенадцати",
    "двенадцать",
    "двести",
    "двум",
    "двумя",
    "двух",
    "двухсот",
    "девяноста",
    "девяносто",
    "девяти",
    "девятисот",
    "девятнадцати",
    "девятнадцать",
    "девятом",
    "девятый",
    "девять",
    "девятьсот",
    "девятью",
    "десяти",
    "десятом",
    "десятый",
    "десять",
    "десятью",
    "миллиард",
    "миллиарда",
    "миллиардов",
    "миллион",
    "миллиона",
    "миллионе",
    "миллионов",
    "один",
    "одиннадцати",
    "одиннадцать",
    "одна",
    "одно",
    "одного",
    "одной",
    "одном",
    "первом",
    "первый",
    "пяти",
    "пятидесяти",
    "пятисот",
    "пятнадцати",
    "пятнадцать",
    "пятом",
    "пятый",
    "пять",
    "пятьдесят",
    "пятьсот",
    "пятью",
    "седьмой",
    "седьмом",
    "семи",
    "семидесяти",
    "семисот",
    "семнадцати",
    "семнадцать",
    "семь",
    "семьдесят",
    "семьсот",
    "семью",
    "сорок",
    "сорока",
    "ста",
    "сто",
    "трем",
    "тремя",
    "третий",
    "третьем",
    "трех",
    "трехсот",
    "три",
    "тридцати",
    "тридцатом",
    "тридцатый",
    "тридцать",
    "тринадцати",
    "тринадцать",
    "триста",
    "трём",
    "трёх",
    "трёхсот",
    "тысяч",
    "тысяча",
    "тысячах",
    "тысяче",
    "тысячей",
    "тысячи",
    "тысячу",
    "четвертом",
    "четвертый",
    "четвёртом",
    "четвёртый",
    "четыре",
    "четырем",
    "четыреста",
    "четырех",
    "четырехсот",
    "четырнадцати",
    "четырнадцать",
    "четырьмя",
    "четырём",
    "четырёх",
    "четырёхсот",
    "шести",
    "шестидесяти",
    "шестисот",
    "шестнадцати",
    "шестнадцать",
    "шестой",
    "шестом",
    "шесть",
    "шестьдесят",
    "шестьсот",
    "шестью",
];

/// Gap characters ignored while looking for punctuation between units.
const IGNORED_GAP_CHARS: &str = " \t\r\n«»\"'()[]{}“”‘’";

// ---------------------------------------------------------------------------
// Regexes.
// ---------------------------------------------------------------------------

/// Word pattern from `align_labels.py`: `\w+(?:['’\-]\w+)*`.
static WORD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\w+(?:['’\-]\w+)*").expect("valid word regex"));

/// Protected-span patterns, in the same order as `schema.PROTECTED_PATTERNS`.
/// Order matters because overlapping spans are merged after collection.
const PROTECTED_PATTERN_SOURCES: &[&str] = &[
    r"(?s)```.*?```",
    r"`[^`\n]+`",
    r#"(?i)https?://[^\s<>()«»\"]*[^\s<>()\.,;:!?«»\"]"#,
    r"\b[\w.+-]+@[\w-]+(?:\.[\w-]+)+\b",
    r#"(?<!\w)(?:[A-Za-z]:\\|~/|/)[^\s,;:!?«»\"]*[^\s,;:!?«»\"\.]"#,
    r"(?<!\w)--?[A-Za-z][\w-]*",
    r"\b[A-Z][a-z0-9]+(?:[A-Z][A-Za-z0-9]*)+\b",
    r"\b[a-z]+(?:[A-Z][A-Za-z0-9]*)+\b",
    r"(?<![\w-])[A-Za-z][A-Za-z0-9#+.]*(?:-[A-Za-z0-9#+][A-Za-z0-9#+.]*)+(?<!\.)(?![\w-])",
    r"\b[A-ZА-ЯЁ]{2,}(?:-[A-Za-z0-9А-Яа-яЁё]+)+\b",
    r"(?<![\w-])[A-Z]{2,}(?:[/-][A-Z0-9]{2,})*(?![\w-])",
    r"\b[\w.-]+(?:/[\w.-]+)+\b",
    r"\b[\w-]+(?:\.[A-Za-z0-9][\w-]*)+\b",
    r"\b\d{4}-\d{2}-\d{2}\b",
    r"\b\d+(?:-\d+)+(?:-[A-Za-zА-Яа-яЁё]+)?\b",
    r"\b\d+-[A-Za-zА-Яа-яЁё]+\b",
    r"\+?\d[\d()\- ]{7,}\d",
    r"\bv?\d+(?:\.\d+){1,3}\b",
    r"\b\d+(?:[.,:]\d+)+\b",
    r"\b\d+\b",
];

static PROTECTED_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    PROTECTED_PATTERN_SOURCES
        .iter()
        .map(|pattern| Regex::new(pattern).expect("valid protected-span regex"))
        .collect()
});

// ---------------------------------------------------------------------------
// Small helpers.
// ---------------------------------------------------------------------------

/// Lowercase ASCII `ё` to `е` as the reference decoder does before comparing.
fn normalize_unit(text: &str) -> String {
    text.to_lowercase().replace('ё', "е")
}

fn canonical_surface(word: &str) -> Option<&'static str> {
    CANONICAL_SURFACE
        .iter()
        .find_map(|&(key, value)| (key == word).then_some(value))
}

fn position_in_spans(position: usize, spans: &[(usize, usize)]) -> bool {
    spans
        .iter()
        .any(|&(start, end)| start <= position && position < end)
}

fn first_char_is_lowercase(text: &str) -> bool {
    text.chars().next().is_some_and(|ch| ch.is_lowercase())
}

fn first_char_is_uppercase(text: &str) -> bool {
    text.chars().next().is_some_and(|ch| ch.is_uppercase())
}

/// Python `str.capitalize()`: uppercase the first character, lowercase the rest.
fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => {
            let mut out: String = first.to_uppercase().collect();
            out.push_str(&chars.as_str().to_lowercase());
            out
        }
        None => String::new(),
    }
}

fn lowercase_first_char(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Uppercase the first alphabetic character, stopping at the first digit
/// (mirrors the sentence-start rule; digits are left untouched).
fn uppercase_first_alpha(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(ch) = rest.chars().next() {
        let len = ch.len_utf8();
        if ch.is_alphabetic() {
            out.extend(ch.to_uppercase());
            out.push_str(&rest[len..]);
            return out;
        }
        if ch.is_numeric() {
            out.push_str(rest);
            return out;
        }
        out.push(ch);
        rest = &rest[len..];
    }
    out
}

/// Python `re` character class membership used by `_gap_punct`.
fn punct_char(ch: char) -> Option<&'static str> {
    match ch {
        '.' => Some("."),
        '?' => Some("?"),
        '!' => Some("!"),
        ':' => Some(":"),
        ';' => Some(";"),
        ',' => Some(","),
        '—' => Some("—"),
        // En dash and hyphen are normalized to an em dash, matching PUNCT_CHARS.
        '–' => Some("—"),
        '-' => Some("—"),
        '\n' => Some("\n"),
        _ => None,
    }
}

fn render_punctuation(label: &str) -> String {
    match label {
        "none" => String::new(),
        "—" => " —".to_string(),
        "\n" => "\n".to_string(),
        other => other.to_string(),
    }
}

fn is_numeric_like(text: &str) -> bool {
    // Python: any digit and every char in "<digits>+-().,:/\u00a0 \t".
    text.chars().any(|ch| ch.is_numeric())
        && text
            .chars()
            .all(|ch| ch.is_numeric() || "+-().,:/\u{a0} \t".contains(ch))
}

fn ends_with_terminal_punctuation(text: &str) -> bool {
    text.chars()
        .last()
        .is_some_and(|ch| matches!(ch, '.' | '?' | '!' | '…'))
}

// ---------------------------------------------------------------------------
// Protected spans and unit extraction (schema.py + extract_units).
// ---------------------------------------------------------------------------

/// Protected spans are never edited by the decoder (except an explicit repeat
/// such as "Docker Docker"). Overlapping matches are merged, matching
/// `schema.protected_spans`.
pub fn protected_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for pattern in PROTECTED_PATTERNS.iter() {
        for matched in pattern.find_iter(text) {
            // Rust regex backtracking errors are not expected for these fixed
            // patterns; treat a runtime error as the end of this pattern.
            let Ok(found) = matched else { break };
            spans.push((found.start(), found.end()));
        }
    }
    spans.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in spans {
        match merged.last_mut() {
            Some(last) if start <= last.1 => {
                last.1 = last.1.max(end);
            }
            _ => merged.push((start, end)),
        }
    }
    merged
}

/// Return word and protected-span units in reading order (no punctuation).
pub fn extract_units(raw_text: &str) -> Vec<Unit> {
    let spans = protected_spans(raw_text);
    let mut units: Vec<Unit> = Vec::new();
    let mut cursor = 0usize;
    for &(start, end) in &spans {
        if start < cursor {
            continue;
        }
        add_plain_units(raw_text, cursor, start, &mut units);
        if end > start {
            units.push(Unit {
                text: raw_text[start..end].to_string(),
                start,
                end,
                protected: true,
            });
        }
        cursor = end;
    }
    add_plain_units(raw_text, cursor, raw_text.len(), &mut units);
    units
}

fn add_plain_units(text: &str, from: usize, to: usize, out: &mut Vec<Unit>) {
    let chunk = &text[from..to];
    for matched in WORD_RE.find_iter(chunk) {
        let Ok(found) = matched else { break };
        out.push(Unit {
            text: chunk[found.start()..found.end()].to_string(),
            start: from + found.start(),
            end: from + found.end(),
            protected: false,
        });
    }
}

// ---------------------------------------------------------------------------
// Decoder internals (align_labels.py).
// ---------------------------------------------------------------------------

/// Punctuation in the raw gap between two offsets, or `"none"`.
fn gap_punct(text: &str, start: usize, end: usize) -> String {
    let gap = &text[start..end];
    for ch in gap.chars() {
        if IGNORED_GAP_CHARS.contains(ch) {
            continue;
        }
        if let Some(mapped) = punct_char(ch) {
            return mapped.to_string();
        }
        if !ch.is_whitespace() {
            // Unknown punctuation (quote-like or symbol): keep scanning.
            continue;
        }
    }
    "none".to_string()
}

/// Classify known filler tokens/phrases in raw units.
fn filler_class_map(units: &[Unit]) -> HashMap<usize, &'static str> {
    let norms: Vec<String> = units
        .iter()
        .map(|unit| normalize_unit(&unit.text))
        .collect();
    let mut labels: HashMap<usize, &'static str> = HashMap::new();
    let mut index = 0usize;
    while index < norms.len() {
        let mut matched_phrase = false;
        for phrase in DISCOURSE_PHRASES {
            let length = phrase.len();
            if index + length <= norms.len()
                && phrase
                    .iter()
                    .zip(norms[index..index + length].iter())
                    .all(|(expected, actual)| *expected == actual.as_str())
            {
                for offset in 0..length {
                    labels.insert(index + offset, "FILLER_DISCOURSE");
                }
                index += length;
                matched_phrase = true;
                break;
            }
        }
        if matched_phrase {
            continue;
        }
        let token = norms[index].as_str();
        if VOCAL_FILLERS.contains(&token) {
            labels.insert(index, "FILLER_VOCAL");
        } else if DISCOURSE_SINGLE.contains(&token) {
            labels.insert(index, "FILLER_DISCOURSE");
        }
        index += 1;
    }
    labels
}

/// Whether the raw text looks like E2E punctuation: an uppercase letter or a
/// punctuation mark outside protected spans (a lone trailing period after a
/// raw-unpunctuated URL is not evidence).
fn raw_is_punctuated(raw_text: &str, spans: &[(usize, usize)]) -> bool {
    for (index, ch) in raw_text.char_indices() {
        if position_in_spans(index, spans) {
            continue;
        }
        if ch.is_alphabetic() && ch.is_uppercase() {
            return true;
        }
        if matches!(ch, '.' | ',' | '!' | '?' | ';' | ':' | '—' | '–') {
            if ch == '.' && raw_text[index + ch.len_utf8()..].trim().is_empty() {
                continue;
            }
            return true;
        }
    }
    false
}

/// Index of the innermost matching opening quote for a closing mark.
fn find_quote_open(stack: &[(usize, char)], close: char) -> Option<usize> {
    for depth in (0..stack.len()).rev() {
        let open = stack[depth].1;
        let matches = match close {
            '»' => open == '«',
            '”' => open == '“' || open == '„',
            _ => false,
        };
        if matches {
            return Some(depth);
        }
    }
    None
}

/// Preserve paired quotation marks around kept words.
///
/// The decoder only emits word units and sentence punctuation; quotation
/// marks live between units, so they would otherwise be dropped. Pair them in
/// raw text and attach the opening mark to the first kept unit and the closing
/// mark to the last kept unit in the span.
fn quote_wrappers(
    raw_text: &str,
    spans: &[(usize, usize)],
    units: &[Unit],
    kept: &[bool],
) -> (HashMap<usize, String>, HashMap<usize, String>) {
    let mut pairs: Vec<(usize, usize, char, char)> = Vec::new();
    let mut stack: Vec<(usize, char)> = Vec::new();

    for (position, ch) in raw_text.char_indices() {
        if position_in_spans(position, spans) {
            continue;
        }
        match ch {
            '"' => {
                if let Some(&(open_position, open_char)) = stack.last() {
                    if open_char == '"' {
                        stack.pop();
                        pairs.push((open_position, position, open_char, ch));
                    } else {
                        stack.push((position, ch));
                    }
                } else {
                    stack.push((position, ch));
                }
            }
            '«' | '„' | '“' => stack.push((position, ch)),
            '»' | '”' => {
                if let Some(depth) = find_quote_open(&stack, ch) {
                    let (open_position, open_char) = stack.remove(depth);
                    pairs.push((open_position, position, open_char, ch));
                }
            }
            _ => {}
        }
    }

    let mut open_by: HashMap<usize, Vec<(usize, char)>> = HashMap::new();
    let mut close_by: HashMap<usize, Vec<(usize, char)>> = HashMap::new();
    for (open_position, close_position, open_char, close_char) in pairs {
        let mut first: Option<usize> = None;
        let mut last: Option<usize> = None;
        for (index, unit) in units.iter().enumerate() {
            if kept[index] && open_position < unit.start && unit.end <= close_position {
                if first.is_none() {
                    first = Some(index);
                }
                last = Some(index);
            }
        }
        if let (Some(first), Some(last)) = (first, last) {
            open_by
                .entry(first)
                .or_default()
                .push((open_position, open_char));
            close_by
                .entry(last)
                .or_default()
                .push((close_position, close_char));
        }
    }

    let join_chars = |mut items: Vec<(usize, char)>| {
        // Python sorts (position, character) tuples: position first, then the
        // character code point.
        items.sort_unstable_by_key(|&(position, ch)| (position, ch as u32));
        items.into_iter().map(|(_, ch)| ch).collect::<String>()
    };
    (
        open_by
            .into_iter()
            .map(|(index, items)| (index, join_chars(items)))
            .collect(),
        close_by
            .into_iter()
            .map(|(index, items)| (index, join_chars(items)))
            .collect(),
    )
}

// ---------------------------------------------------------------------------
// Public decoder entry point.
// ---------------------------------------------------------------------------

/// Rebuild cleaned text from raw text plus one label row per raw unit.
///
/// Mirrors `align_labels.cleanup_from_labels`: only fillers, exact adjacent
/// repeats and safe repair blocks are deleted; punctuation and case follow the
/// rules below. Returns `Err` when the label count does not match the number of
/// raw units.
pub fn cleanup_from_labels(raw_text: &str, labels: &[Label]) -> Result<String, String> {
    let units = extract_units(raw_text);
    if units.len() != labels.len() {
        return Err(format!(
            "unit/label count mismatch: {} units, {} labels",
            units.len(),
            labels.len()
        ));
    }
    let allowed_fillers = filler_class_map(&units);
    let raw_spans = protected_spans(raw_text);
    let raw_is_punctuated = raw_is_punctuated(raw_text, &raw_spans);

    // A repair block is only deletable when it contains a repair marker and
    // the corrected phrase after the marker repeats at least one deleted
    // content word. Otherwise "нет" is probably a meaningful word.
    let mut repair_allowed: HashSet<usize> = HashSet::new();
    let mut block_index = 0usize;
    while block_index < units.len() {
        if labels[block_index].delete == "KEEP" {
            block_index += 1;
            continue;
        }
        let block_start = block_index;
        while block_index < units.len() && labels[block_index].delete != "KEEP" {
            block_index += 1;
        }
        let block: Vec<usize> = (block_start..block_index).collect();
        let has_repair_label = block
            .iter()
            .any(|&j| matches!(labels[j].delete.as_str(), "B-REPAIR" | "I-REPAIR"));
        let has_marker = block
            .iter()
            .any(|&j| REPAIR_MARKERS.contains(&normalize_unit(&units[j].text).as_str()));
        if has_repair_label && has_marker {
            let last_marker = *block
                .iter()
                .rev()
                .find(|&&j| REPAIR_MARKERS.contains(&normalize_unit(&units[j].text).as_str()))
                .expect("block contains a repair marker");
            let deletable: Vec<usize> = (block_start..=last_marker).collect();
            let content: Vec<usize> = deletable
                .iter()
                .copied()
                .filter(|&j| {
                    !allowed_fillers.contains_key(&j)
                        && !REPAIR_MARKERS.contains(&normalize_unit(&units[j].text).as_str())
                })
                .collect();
            let next_norms: Vec<String> = (block_index..units.len().min(block_index + 8))
                .map(|j| normalize_unit(&units[j].text))
                .collect();
            let mut repeated_after = false;
            for &j in &content {
                let token = normalize_unit(&units[j].text);
                if next_norms.contains(&token) {
                    repeated_after = true;
                    break;
                }
                let parts: Vec<&str> = token.split('-').collect();
                if parts.len() > 1
                    && parts.iter().all(|part| *part == parts[0])
                    && parts
                        .iter()
                        .any(|part| next_norms.iter().any(|norm| norm == part))
                {
                    repeated_after = true;
                    break;
                }
            }
            // A restart corrects a false start: the corrected phrase after the
            // marker normally repeats at least one deleted content word. If it
            // does not, the block is kept verbatim.
            if content.is_empty() || repeated_after {
                // Never delete meaningful words after the repair marker; a
                // restart corrects the false start, it does not drop the suffix.
                repair_allowed.extend(deletable);
            }
        }
    }

    // Decoder safety veto: only delete recognized fillers, an exact adjacent
    // repeat, or a repair block that contains a repair marker.
    let mut kept = vec![false; units.len()];
    let mut previous_kept: Option<String> = None;
    for (index, (unit, label)) in units.iter().zip(labels.iter()).enumerate() {
        let mut delete = label.delete.as_str();
        if delete != "KEEP" && !unit.protected {
            let normalized = normalize_unit(&unit.text);
            let allowed_repeat =
                delete == "REPEAT" && previous_kept.as_deref() == Some(normalized.as_str());
            let allowed_filler = matches!(delete, "FILLER_VOCAL" | "FILLER_DISCOURSE")
                && allowed_fillers.contains_key(&index);
            let allowed_repair =
                matches!(delete, "B-REPAIR" | "I-REPAIR") && repair_allowed.contains(&index);
            if !(allowed_repeat || allowed_filler || allowed_repair) {
                delete = "KEEP";
            }
        }
        if delete != "KEEP" && !unit.protected {
            continue;
        }
        kept[index] = true;
        previous_kept = Some(normalize_unit(&unit.text));
    }

    let (quote_opens, quote_closes) = quote_wrappers(raw_text, &raw_spans, &units, &kept);
    let mut next_kept: Vec<Option<usize>> = vec![None; units.len()];
    let mut upcoming: Option<usize> = None;
    for index in (0..units.len()).rev() {
        next_kept[index] = upcoming;
        if kept[index] {
            upcoming = Some(index);
        }
    }

    let mut parts: Vec<String> = Vec::new();
    let mut sentence_start = true;
    let mut previous_kept: Option<String> = None;
    let mut last_output_punct: Option<String> = None;

    for (index, (unit, label)) in units.iter().zip(labels.iter()).enumerate() {
        if !kept[index] {
            continue;
        }
        let mut surface = unit.text.clone();
        let mut case = label.case.as_str();
        if !unit.protected {
            let normalized_surface = normalize_unit(&surface);
            if case == "capitalize"
                && !sentence_start
                && LOWERCASE_FUNCTION_WORDS.contains(&normalized_surface.as_str())
            {
                case = "keep";
            }
            if raw_is_punctuated
                && case == "capitalize"
                && !sentence_start
                && first_char_is_lowercase(&surface)
                && canonical_surface(&normalized_surface).is_none()
                && !PROPER_CASE_WORDS.contains(&normalized_surface.as_str())
            {
                // On punctuated ASR output, trust its casing mid-sentence
                // unless the word is a known proper noun or brand.
                case = "keep";
            }
            let lower_after_punct = (last_output_punct.as_deref() == Some(":")
                && matches!(
                    previous_kept.as_deref(),
                    Some("дел") | Some("важно") | Some("помни")
                ))
                || (last_output_punct.as_deref() == Some(";") && normalized_surface == "потом")
                || (last_output_punct.as_deref() == Some("—")
                    && matches!(
                        normalized_surface.as_str(),
                        "любимый" | "любимая" | "любимое" | "любимые"
                    ));
            if case != "lower"
                && !sentence_start
                && lower_after_punct
                && !quote_opens.contains_key(&index)
                && first_char_is_uppercase(&surface)
                && canonical_surface(&surface.to_lowercase()).is_none()
                && !PROPER_CASE_WORDS.contains(&surface.to_lowercase().as_str())
            {
                surface = lowercase_first_char(&surface);
                case = "keep";
            }
        }
        match case {
            "lower" => surface = surface.to_lowercase(),
            "capitalize" => surface = capitalize(&surface),
            "upper" => surface = surface.to_uppercase(),
            _ => {}
        }
        if !unit.protected {
            if let Some(canonical) = canonical_surface(&surface.to_lowercase()) {
                surface = canonical.to_string();
            }
        }
        if sentence_start && !unit.protected {
            // The first word after a leading filler or a sentence-ending
            // punctuation mark is capitalized even when the small model is
            // unsure about its case head.
            surface = uppercase_first_alpha(&surface);
        }
        sentence_start = false;

        let mut punct: String = if raw_is_punctuated {
            let next_index = next_kept[index];
            let model_punct = label.punct_after.as_str();
            match next_index {
                None => {
                    // All remaining raw units are deleted fillers/repeats:
                    // keep the utterance-final raw mark (or a terminal model
                    // mark).
                    let mut resolved =
                        gap_punct(raw_text, units[units.len() - 1].end, raw_text.len());
                    if matches!(model_punct, "." | "!" | "?")
                        && model_punct != resolved.as_str()
                        && (resolved == "none" || (resolved == "?" && model_punct == "."))
                    {
                        resolved = model_punct.to_string();
                    }
                    resolved
                }
                Some(next_kept_index) => {
                    let mut resolved = if kept[index + 1] {
                        gap_punct(raw_text, unit.end, units[index + 1].start)
                    } else {
                        // The next raw unit is a deleted filler/repair; trust
                        // the model for this boundary rather than the raw ASR
                        // mark around the filler.
                        model_punct.to_string()
                    };
                    // Selective restoration on punctuated input: trust raw
                    // marks except where the model restores clause punctuation
                    // that ASR commonly loses.
                    if model_punct != resolved.as_str() {
                        let next_norm = normalize_unit(&units[next_kept_index].text);
                        let cur_norm = normalize_unit(&unit.text);
                        if model_punct == ":" && COLON_CUE_WORDS.contains(&cur_norm.as_str()) {
                            resolved = ":".to_string();
                        } else if model_punct == ";"
                            && SEMICOLON_NEXT_WORDS.contains(&next_norm.as_str())
                            && !quote_closes.contains_key(&index)
                        {
                            resolved = ";".to_string();
                        } else if model_punct == "—" && DASH_CUE_WORDS.contains(&cur_norm.as_str())
                        {
                            resolved = "—".to_string();
                        } else if model_punct == ","
                            && (CLAUSE_COMMA_NEXT.contains(&next_norm.as_str())
                                || INTRO_COMMA_WORDS.contains(&cur_norm.as_str()))
                        {
                            resolved = ",".to_string();
                        } else if model_punct == "."
                            && SENTENCE_PERIOD_NEXT.contains(&next_norm.as_str())
                        {
                            resolved = ".".to_string();
                        }
                    }
                    resolved
                }
            }
        } else {
            let mut resolved = label.punct_after.clone();
            let next_index = next_kept[index];
            if let Some(next_kept_index) = next_index {
                let next_unit = &units[next_kept_index];
                let next_norm = normalize_unit(&next_unit.text);
                let cur_norm = normalize_unit(&unit.text);
                if COMPOUND_NUMBER_WORDS.contains(&cur_norm.as_str())
                    && COMPOUND_NUMBER_WORDS.contains(&next_norm.as_str())
                    && matches!(resolved.as_str(), "." | "," | ";" | ":" | "—" | "?")
                {
                    // Do not split a compound numeral ("двух тысячах двадцать
                    // шестом") with a punctuation mark.
                    resolved = "none".to_string();
                }
                let at_quote_end = quote_closes.contains_key(&index);
                if next_norm == "пожалуйста" && resolved == "none" && !at_quote_end {
                    resolved = ",".to_string();
                }
                if cur_norm == "пожалуйста"
                    && (resolved == "none" || resolved == ",")
                    && !at_quote_end
                {
                    resolved = ",".to_string();
                }
                // Introductory words always take a following comma on
                // unpunctuated dictation, including at sentence start:
                // "Во-первых, проверь..." / "К сожалению, отчёт не готов."
                // "Конечно же" and "кстати говоря" keep the comma after the
                // second word, not between the two. A word that closes a quote
                // does not force a comma outside the quote: the model decides
                // the outer punctuation.
                if resolved == "none" && !at_quote_end {
                    let next_next = next_kept[next_kept_index];
                    let next_next_norm = next_next.map(|i| normalize_unit(&units[i].text));
                    if INTRO_ALWAYS_COMMA_WORDS.contains(&cur_norm.as_str())
                        && !(cur_norm == "конечно" && next_norm == "же")
                        && !(cur_norm == "кстати" && next_norm == "говоря")
                    {
                        resolved = ",".to_string();
                    } else if cur_norm == "же" && previous_kept.as_deref() == Some("конечно")
                    {
                        resolved = ",".to_string();
                    } else if cur_norm == "говоря" && previous_kept.as_deref() == Some("кстати")
                    {
                        resolved = ",".to_string();
                    } else if cur_norm == "сожалению" && previous_kept.as_deref() == Some("к")
                    {
                        resolved = ",".to_string();
                    } else if next_norm == "потому" && next_next_norm.as_deref() == Some("что")
                    {
                        resolved = ",".to_string();
                    } else if next_norm == "то" && next_next_norm.as_deref() == Some("есть") {
                        resolved = ",".to_string();
                    }
                }
                if cur_norm == "забудь"
                    && previous_kept.as_deref() == Some("не")
                    && resolved == ","
                    && !matches!(
                        next_norm.as_str(),
                        "что" | "как" | "когда" | "если" | "где" | "куда" | "почему" | "зачем"
                    )
                {
                    resolved = "none".to_string();
                }
                if next_unit.protected {
                    if resolved == ":" && canonical_surface(&cur_norm).is_some() {
                        resolved = "none".to_string();
                    }
                    if resolved == "," && !is_numeric_like(&next_unit.text) {
                        resolved = "none".to_string();
                    }
                }
            }
            resolved
        };

        if let Some(next_kept_index) = next_kept[index] {
            let next_norm = normalize_unit(&units[next_kept_index].text);
            let cur_norm = normalize_unit(&unit.text);
            let next_starts_quote = quote_opens.contains_key(&next_kept_index);
            if punct == "."
                && (unit.protected || canonical_surface(&cur_norm).is_some())
                && matches!(next_norm.as_str(), "перед" | "после")
            {
                // "Обнови Redis перед релизом." — a protected token or brand
                // followed by a lowercase preposition is one phrase.
                punct = "none".to_string();
            }
            if punct == ":"
                && SUBORDINATE_COMMA_NEXT.contains(&next_norm.as_str())
                && !next_starts_quote
            {
                punct = ",".to_string();
            }
            if punct == ":"
                && COLON_BAD_NEXT.contains(&next_norm.as_str())
                && !COLON_CUE_WORDS.contains(&cur_norm.as_str())
                && !next_starts_quote
            {
                punct = "none".to_string();
            }
            if next_starts_quote
                && QUOTE_INTRO_CUES.contains(&cur_norm.as_str())
                && matches!(punct.as_str(), ":" | "—" | "," | ".")
            {
                punct = "none".to_string();
            }
            if punct == "," && cur_norm == "конечно" && next_norm == "же" {
                punct = "none".to_string();
            }
            if punct == "," && cur_norm == "кстати" && next_norm == "говоря" {
                punct = "none".to_string();
            }
            if punct == "," && cur_norm == "потому" && next_norm == "что" {
                punct = "none".to_string();
            }
        }

        let mut rendered = String::new();
        if let Some(opens) = quote_opens.get(&index) {
            rendered.push_str(opens);
        }
        rendered.push_str(&surface);
        if let Some(closes) = quote_closes.get(&index) {
            rendered.push_str(closes);
        }
        rendered.push_str(&render_punctuation(&punct));
        parts.push(rendered);
        previous_kept = Some(normalize_unit(&unit.text));
        last_output_punct = Some(punct.clone());
        if matches!(punct.as_str(), "." | "!" | "?" | "\n") {
            sentence_start = true;
        }
    }

    let mut text = parts.join(" ").replace(" \n", "\n").trim().to_string();
    let raw_stripped = raw_text.trim_end();
    let raw_last = raw_stripped.chars().last();
    if let Some(last) = raw_last {
        if matches!(last, '.' | '?' | '!') {
            // Preserve existing sentence-final punctuation when the model
            // predicts none; important for do-no-harm / idempotency.
            if !ends_with_terminal_punctuation(&text) {
                text.push(last);
            }
        } else if !raw_is_punctuated && !text.is_empty() && !ends_with_terminal_punctuation(&text) {
            // Unpunctuated dictation is a sentence: close it with a period when
            // the punctuation head did not choose a final mark.
            text.push('.');
        }
    }
    if raw_is_punctuated
        && !units.is_empty()
        && !kept[units.len() - 1]
        && !text.is_empty()
        && !ends_with_terminal_punctuation(&text)
    {
        // Trailing filler deletion left no final mark (e.g. "домой вот").
        text.push('.');
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(rows: &[(&str, &str, &str)]) -> Vec<Label> {
        rows.iter()
            .map(|&(delete, punct, case)| Label::new(delete, punct, case))
            .collect()
    }

    fn keep_labels(count: usize) -> Vec<Label> {
        vec![Label::new("KEEP", "none", "keep"); count]
    }

    #[test]
    fn intro_words_get_a_following_comma_on_unpunctuated_input() {
        for (raw, expected) in [
            ("во-первых проверь отчёт", "Во-первых, проверь отчёт."),
            (
                "например завтра будет дождь",
                "Например, завтра будет дождь.",
            ),
            ("конечно же всё готово", "Конечно же, всё готово."),
            ("кстати говоря отчёт готов", "Кстати говоря, отчёт готов."),
            ("к сожалению отчёт не готов", "К сожалению, отчёт не готов."),
            (
                "следовательно заказ уже доставлен",
                "Следовательно, заказ уже доставлен.",
            ),
        ] {
            let count = extract_units(raw).len();
            let result = cleanup_from_labels(raw, &keep_labels(count)).expect("cleanup");
            assert_eq!(result, expected, "raw: {raw}");
        }
    }

    #[test]
    fn compound_conjunctions_get_a_leading_comma_on_unpunctuated_input() {
        for (raw, expected) in [
            (
                "я не пришёл потому что заболел",
                "Я не пришёл, потому что заболел.",
            ),
            (
                "проверь отчёт то есть таблицу",
                "Проверь отчёт, то есть таблицу.",
            ),
            ("проверь пожалуйста отчёт", "Проверь, пожалуйста, отчёт."),
            ("отправь письмо пожалуйста", "Отправь письмо, пожалуйста."),
        ] {
            let count = extract_units(raw).len();
            let result = cleanup_from_labels(raw, &keep_labels(count)).expect("cleanup");
            assert_eq!(result, expected, "raw: {raw}");
        }
    }

    #[test]
    fn colon_and_clause_guards_match_python_reference() {
        let cases = [
            (
                "он сказал чтобы мы проверили отчёт",
                &[
                    ("KEEP", "none", "keep"),
                    ("KEEP", ":", "keep"),
                    ("KEEP", "none", "keep"),
                    ("KEEP", "none", "keep"),
                    ("KEEP", "none", "keep"),
                    ("KEEP", ".", "keep"),
                ][..],
                "Он сказал, чтобы мы проверили отчёт.",
            ),
            (
                "слово интернет пишется с двумя буквами",
                &[
                    ("KEEP", "none", "keep"),
                    ("KEEP", "none", "keep"),
                    ("KEEP", ":", "keep"),
                    ("KEEP", "none", "keep"),
                    ("KEEP", "none", "keep"),
                    ("KEEP", ".", "keep"),
                ][..],
                "Слово интернет пишется с двумя буквами.",
            ),
        ];
        for (raw, rows, expected) in cases {
            let result = cleanup_from_labels(raw, &labels(rows)).expect("cleanup");
            assert_eq!(result, expected, "raw: {raw}");
        }
    }

    #[test]
    fn quote_intro_cue_removes_extra_punctuation_before_raw_quote() {
        let raw = "он открыл файл \"тихий сад\"";
        let result = cleanup_from_labels(
            raw,
            &labels(&[
                ("KEEP", "none", "keep"),
                ("KEEP", "none", "keep"),
                ("KEEP", "—", "keep"),
                ("KEEP", "none", "keep"),
                ("KEEP", ".", "keep"),
            ]),
        )
        .expect("cleanup");
        assert_eq!(result, "Он открыл файл \"тихий сад\".");
    }

    #[test]
    fn ambiguous_intro_like_words_are_not_forced_to_take_a_comma() {
        for (raw, expected) in [
            ("он пришёл наконец", "Он пришёл наконец."),
            ("он сделал это наоборот", "Он сделал это наоборот."),
        ] {
            let count = extract_units(raw).len();
            let result = cleanup_from_labels(raw, &keep_labels(count)).expect("cleanup");
            assert_eq!(result, expected, "raw: {raw}");
        }
    }

    #[test]
    fn extract_units_protects_url_email_and_paths() {
        let units =
            extract_units("открой https://example.com/a?b=1 и ivan@example.com на C:\\tmp\\x.txt");
        let protected: Vec<&str> = units
            .iter()
            .filter(|unit| unit.protected)
            .map(|unit| unit.text.as_str())
            .collect();
        assert_eq!(
            protected,
            vec![
                "https://example.com/a?b=1",
                "ivan@example.com",
                "C:\\tmp\\x.txt"
            ]
        );
        assert!(units.iter().filter(|unit| !unit.protected).all(|unit| unit
            .text
            .chars()
            .all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '-' || ch == '\'' || ch == '’')));
    }

    #[test]
    fn extract_units_protects_hyphenated_numbers() {
        let units = extract_units("это было 26-м и 8-9-й раз");
        let texts: Vec<&str> = units.iter().map(|unit| unit.text.as_str()).collect();
        assert_eq!(texts, vec!["это", "было", "26-м", "и", "8-9-й", "раз"]);
        assert!(units[2].protected);
        assert!(units[4].protected);
    }

    #[test]
    fn unit_offsets_slice_the_raw_text() {
        let raw = "привет, GitHub! как дела";
        for unit in extract_units(raw) {
            assert_eq!(&raw[unit.start..unit.end], unit.text);
        }
    }

    #[test]
    fn quote_wrappers_survive_deletions_inside_the_quotes() {
        let raw = "\"очень очень важно\"";
        let result = cleanup_from_labels(
            raw,
            &labels(&[
                ("KEEP", "none", "keep"),
                ("REPEAT", "none", "keep"),
                ("KEEP", "none", "keep"),
            ]),
        )
        .expect("cleanup");
        assert_eq!(result, "\"Очень важно\".");
    }

    #[test]
    fn lower_after_punct_cue_lowercases_a_capitalized_word() {
        let raw = "Важно: Купи хлеб";
        let result = cleanup_from_labels(
            raw,
            &labels(&[
                ("KEEP", ":", "keep"),
                ("KEEP", "none", "capitalize"),
                ("KEEP", ".", "keep"),
            ]),
        )
        .expect("cleanup");
        assert_eq!(result, "Важно: купи хлеб.");
    }

    #[test]
    fn repair_labels_without_marker_are_vetoed() {
        let raw = "я вчера пошёл";
        let result = cleanup_from_labels(
            raw,
            &labels(&[
                ("I-REPAIR", "none", "keep"),
                ("KEEP", "none", "keep"),
                ("KEEP", ".", "keep"),
            ]),
        )
        .expect("cleanup");
        assert_eq!(result, "Я вчера пошёл.");
    }

    #[test]
    fn filler_label_on_a_regular_word_is_vetoed() {
        let raw = "кот сидит";
        let result = cleanup_from_labels(
            raw,
            &labels(&[("FILLER_VOCAL", "none", "keep"), ("KEEP", ".", "keep")]),
        )
        .expect("cleanup");
        assert_eq!(result, "Кот сидит.");
    }

    #[test]
    fn protected_units_are_never_deleted() {
        let raw = "открой GitHub сейчас";
        let result = cleanup_from_labels(
            raw,
            &labels(&[
                ("KEEP", "none", "keep"),
                ("FILLER_DISCOURSE", "none", "keep"),
                ("KEEP", ".", "keep"),
            ]),
        )
        .expect("cleanup");
        assert_eq!(result, "Открой GitHub сейчас.");
    }

    #[test]
    fn unit_label_count_mismatch_is_an_error() {
        let err = cleanup_from_labels("привет мир", &labels(&[("KEEP", "none", "keep")]))
            .expect_err("mismatch must fail");
        assert!(err.contains("mismatch"), "unexpected error: {err}");
    }
}
