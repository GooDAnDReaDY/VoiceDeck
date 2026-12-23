//! Case-sensitive WordPiece tokenizer matching the RUPunct_small
//! `tokenizer.json` configuration (BertNormalizer lowercase=false, strip
//! accents=false, BertPreTokenizer, [CLS]/[SEP] template).
//!
//! The normalizer flags are read from the file: newer bases (Electra) set
//! `lowercase=true` and strip accents, which turns "Отчёт" into "отчет" and
//! "мой" into "мои" before WordPiece lookup.
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

use unicode_normalization::UnicodeNormalization;

const UNK: &str = "[UNK]";
const CLS: &str = "[CLS]";
const SEP: &str = "[SEP]";

#[derive(Clone, Debug)]
pub struct Encoded {
    pub input_ids: Vec<i64>,
    pub attention_mask: Vec<i64>,
    pub token_type_ids: Vec<i64>,
    pub word_ids: Vec<Option<usize>>,
}

#[derive(Debug)]
pub struct WordPieceTokenizer {
    vocab: HashMap<String, i64>,
    unk_id: i64,
    cls_id: i64,
    sep_id: i64,
    pad_id: i64,
    lowercase: bool,
    strip_accents: bool,
}

impl WordPieceTokenizer {
    pub fn from_file(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("read tokenizer {}: {e}", path.display()))?;
        Self::from_json_str(&text)
    }

    pub fn from_json_str(text: &str) -> Result<Self, String> {
        let root: Value =
            serde_json::from_str(text).map_err(|e| format!("parse tokenizer.json: {e}"))?;
        let mut vocab = HashMap::new();
        let map = root
            .get("model")
            .and_then(|m| m.get("vocab"))
            .and_then(|v| v.as_object())
            .ok_or_else(|| "tokenizer.json missing model.vocab".to_string())?;
        for (token, id) in map {
            let id = id
                .as_i64()
                .ok_or_else(|| format!("invalid vocab id for {token}"))?;
            vocab.insert(token.clone(), id);
        }
        let id_of = |name: &str| -> Result<i64, String> {
            vocab
                .get(name)
                .copied()
                .ok_or_else(|| format!("tokenizer vocab missing {name}"))
        };
        let normalizer = root.get("normalizer");
        let lowercase = normalizer
            .and_then(|value| value.get("lowercase"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let strip_accents = match normalizer.and_then(|value| value.get("strip_accents")) {
            Some(Value::Bool(value)) => *value,
            _ => lowercase,
        };
        Ok(Self {
            unk_id: id_of(UNK)?,
            cls_id: id_of(CLS)?,
            sep_id: id_of(SEP)?,
            pad_id: id_of("[PAD]")?,
            vocab,
            lowercase,
            strip_accents,
        })
    }

    pub fn pad_id(&self) -> i64 {
        self.pad_id
    }

    /// Tokenize a unit list the way `tokenizer(units, is_split_into_words=True,
    /// truncation=True, max_length=max_length)` does.
    pub fn encode_units(&self, units: &[String], max_length: usize) -> Encoded {
        let mut ids: Vec<i64> = Vec::new();
        let mut words: Vec<Option<usize>> = Vec::new();
        for (unit_index, unit) in units.iter().enumerate() {
            for piece in self.tokenize_unit(unit) {
                ids.push(piece);
                words.push(Some(unit_index));
            }
        }
        let body_limit = max_length.saturating_sub(2);
        if ids.len() > body_limit {
            ids.truncate(body_limit);
            words.truncate(body_limit);
        }
        let mut input_ids = Vec::with_capacity(ids.len() + 2);
        let mut word_ids = Vec::with_capacity(ids.len() + 2);
        input_ids.push(self.cls_id);
        word_ids.push(None);
        input_ids.extend(ids);
        word_ids.extend(words);
        input_ids.push(self.sep_id);
        word_ids.push(None);
        let n = input_ids.len();
        Encoded {
            input_ids,
            attention_mask: vec![1; n],
            token_type_ids: vec![0; n],
            word_ids,
        }
    }

    fn tokenize_unit(&self, unit: &str) -> Vec<i64> {
        let mut cleaned = clean_text(unit);
        if self.lowercase {
            cleaned = cleaned.to_lowercase();
        }
        if self.strip_accents {
            cleaned = cleaned
                .nfd()
                .filter(|ch| !unicode_normalization::char::is_combining_mark(*ch))
                .collect();
        }
        let mut out = Vec::new();
        for pretoken in basic_pretokenize(&cleaned) {
            out.extend(self.wordpiece(&pretoken));
        }
        out
    }

    fn wordpiece(&self, word: &str) -> Vec<i64> {
        let chars: Vec<char> = word.chars().collect();
        if chars.is_empty() {
            return Vec::new();
        }
        if chars.len() > 100 {
            return vec![self.unk_id];
        }
        let mut out = Vec::new();
        let mut start = 0usize;
        while start < chars.len() {
            let mut end = chars.len();
            let mut found: Option<i64> = None;
            while end > start {
                let mut piece: String = String::new();
                if start > 0 {
                    piece.push_str("##");
                }
                piece.extend(chars[start..end].iter());
                if let Some(id) = self.vocab.get(&piece) {
                    found = Some(*id);
                    break;
                }
                end -= 1;
            }
            match found {
                Some(id) => {
                    out.push(id);
                    start = end;
                }
                None => {
                    out.push(self.unk_id);
                    break;
                }
            }
        }
        out
    }
}

fn clean_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if is_control(ch) {
            continue;
        }
        if ch == ' ' || ch == '\t' || ch == '\n' || ch == '\r' || ch.is_whitespace() {
            out.push(' ');
        } else if is_chinese_char(ch) {
            out.push(' ');
            out.push(ch);
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out
}

fn is_control(ch: char) -> bool {
    let code = ch as u32;
    if ch == '\t' || ch == '\n' || ch == '\r' {
        return false;
    }
    code == 0x7f || (code < 0x20) || (0x80..=0x9f).contains(&code)
}

fn is_chinese_char(ch: char) -> bool {
    let cp = ch as u32;
    (0x4E00..=0x9FFF).contains(&cp)
        || (0x3400..=0x4DBF).contains(&cp)
        || (0x20000..=0x2A6DF).contains(&cp)
        || (0x2A700..=0x2B73F).contains(&cp)
        || (0x2B740..=0x2B81F).contains(&cp)
        || (0x2B820..=0x2CEAF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0x2F800..=0x2FA1F).contains(&cp)
}

fn is_punctuation(ch: char) -> bool {
    if ch.is_ascii_punctuation() {
        return true;
    }
    // Non-ASCII punctuation/symbols: whitespace/alphanumerics stay word chars.
    !ch.is_ascii() && !ch.is_alphanumeric() && !ch.is_whitespace() && !ch.is_control()
}

fn basic_pretokenize(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
        } else if is_punctuation(ch) {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            out.push(ch.to_string());
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::WordPieceTokenizer;

    fn mini_tokenizer() -> WordPieceTokenizer {
        let json = r###"{
          "model": {"vocab": {
            "[PAD]": 0, "[UNK]": 1, "[CLS]": 2, "[SEP]": 3, "[MASK]": 4,
            "!": 5, "\"": 6, "-": 17, "26": 719, "8": 28, "9": 29,
            "й": 321, "м": 324, "Пус": 30986, "##к": 865,
            "привет": 311, "мир": 312,
            "https": 400, ":": 20, "/": 21, ".": 22, "example": 401,
            "com": 402, "какой": 500, "нибудь": 501, " " : 999
          }}
        }"###;
        WordPieceTokenizer::from_json_str(json).expect("mini tokenizer")
    }

    fn encode_words(tok: &WordPieceTokenizer, words: &[&str]) -> Vec<i64> {
        let units: Vec<String> = words.iter().map(|s| s.to_string()).collect();
        tok.encode_units(&units, 192).input_ids
    }

    #[test]
    fn tokenizes_words_punctuation_and_subwords() {
        let tok = mini_tokenizer();
        assert_eq!(encode_words(&tok, &["привет", "мир"]), vec![2, 311, 312, 3]);
        assert_eq!(
            encode_words(&tok, &["\"Пуск\""]),
            vec![2, 6, 30986, 865, 6, 3]
        );
        assert_eq!(
            encode_words(&tok, &["8-9-й", "26-м"]),
            vec![2, 28, 17, 29, 17, 321, 719, 17, 324, 3]
        );
        assert_eq!(
            encode_words(&tok, &["какой-нибудь"]),
            vec![2, 500, 17, 501, 3]
        );
    }

    #[test]
    fn truncates_to_max_length_with_specials() {
        let tok = mini_tokenizer();
        let units: Vec<String> = (0..30).map(|_| "привет".to_string()).collect();
        let enc = tok.encode_units(&units, 12);
        assert_eq!(enc.input_ids.len(), 12);
        assert_eq!(enc.input_ids[0], 2);
        assert_eq!(enc.input_ids[11], 3);
        assert_eq!(enc.word_ids[0], None);
        assert_eq!(enc.word_ids[11], None);
    }

    #[test]
    fn normalizer_lowercases_and_strips_accents() {
        let json = r###"{
          "normalizer": {"type": "BertNormalizer", "lowercase": true, "strip_accents": null},
          "model": {"vocab": {
            "[PAD]": 0, "[UNK]": 1, "[CLS]": 2, "[SEP]": 3,
            "отчет": 10, "мои": 11
          }}
        }"###;
        let tok = WordPieceTokenizer::from_json_str(json).expect("tokenizer");
        let units = vec!["Отчёт".to_string(), "мой".to_string()];
        let encoded = tok.encode_units(&units, 16);
        assert_eq!(encoded.input_ids, vec![2, 10, 11, 3]);
    }

    #[test]
    fn case_sensitive_tokenizer_keeps_accents() {
        let json = r###"{
          "normalizer": {"type": "BertNormalizer", "lowercase": false, "strip_accents": false},
          "model": {"vocab": {
            "[PAD]": 0, "[UNK]": 1, "[CLS]": 2, "[SEP]": 3,
            "отчёт": 10
          }}
        }"###;
        let tok = WordPieceTokenizer::from_json_str(json).expect("tokenizer");
        let units = vec!["отчёт".to_string()];
        let encoded = tok.encode_units(&units, 16);
        assert_eq!(encoded.input_ids, vec![2, 10, 3]);
    }
}
