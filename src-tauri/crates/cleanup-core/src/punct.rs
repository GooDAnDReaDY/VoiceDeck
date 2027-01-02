//! Punctuation and truecase restoration with ONNX token-classification models
//! (#748). Supports the label schemes of RUPunct (ru), mmBERT-small,
//! mmBERT-base/Horizon and empiriolabs punctuation-restoration.
//!
//! Input text is expected without punctuation and is lowercased first; the
//! model predicts, for every word, its case (lower / Capitalized / UPPER) and
//! the punctuation mark after it.

use ort::session::Session;
use ort::value::Tensor;
use std::path::Path;
use tokenizers::Tokenizer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Lower,
    Cap,
    Upper,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WordLabel {
    case: Case,
    punct: &'static str,
}

/// Text appended after a word before the separating space; dashes keep a
/// leading space so `слово - следующее` reads naturally.
fn punct_text(code: &str) -> Option<&'static str> {
    Some(match code {
        "O" | "0" | "" => "",
        "PERIOD" | "." => ".",
        "COMMA" | "," => ",",
        "QUESTION" | "?" => "?",
        "EXCLAM" | "VOSKL" | "!" => "!",
        "COLON" | "DVOETOCHIE" | ":" => ":",
        "SEMICOLON" | "PERIODCOMMA" | ";" => ";",
        "DASH" | "DEFIS" | "-" => " -",
        "TIRE" | "—" => " —",
        "MNOGOTOCHIE" => "…",
        "QUESTIONVOSKL" => "?!",
        _ => return None,
    })
}

/// Parse a label of any of the four schemes into a case and a punctuation mark.
fn parse_label(label: &str) -> Option<WordLabel> {
    // Horizon-Labs style: "punct|case" (".|Cap", "0|lower", "?|UPPER").
    if let Some((punct, case)) = label.split_once('|') {
        let case = match case {
            "lower" => Case::Lower,
            "Cap" => Case::Cap,
            "UPPER" => Case::Upper,
            _ => return None,
        };
        let punct = match punct {
            "0" => "",
            "." => ".",
            "," => ",",
            "?" => "?",
            "!" => "!",
            ":" => ":",
            ";" => ";",
            "-" => " -",
            _ => return None,
        };
        return Some(WordLabel { case, punct });
    }
    // RUPunct style: LOWER_X / UPPER_X / UPPER_TOTAL_X.
    for (prefix, case) in [
        ("LOWER_", Case::Lower),
        ("UPPER_TOTAL_", Case::Upper),
        ("UPPER_", Case::Cap),
    ] {
        if let Some(code) = label.strip_prefix(prefix) {
            return punct_text(code).map(|punct| WordLabel { case, punct });
        }
    }
    // mmBERT style: L_/C_/U_ + code (L_O, C_COMMA, U_DASH).
    if let Some((tag, code)) = label.split_once('_') {
        let case = match tag {
            "L" => Case::Lower,
            "C" => Case::Cap,
            "U" => Case::Upper,
            _ => return None,
        };
        return punct_text(code).map(|punct| WordLabel { case, punct });
    }
    // empiriolabs style: O, CAP, ., CAP., ...
    if label == "O" {
        return Some(WordLabel {
            case: Case::Lower,
            punct: "",
        });
    }
    if label == "CAP" {
        return Some(WordLabel {
            case: Case::Cap,
            punct: "",
        });
    }
    if let Some(symbol) = label.strip_prefix("CAP") {
        return punct_text(symbol).map(|punct| WordLabel {
            case: Case::Cap,
            punct,
        });
    }
    punct_text(label).map(|punct| WordLabel {
        case: Case::Lower,
        punct,
    })
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Words per model window; keeps the sequence well below the 512-token limit.
const WORDS_PER_WINDOW: usize = 160;

pub struct PunctuationRuntime {
    session: Session,
    tokenizer: Tokenizer,
    labels: Vec<WordLabel>,
    has_token_type_ids: bool,
    _environment: ort::environment::Environment,
}

impl PunctuationRuntime {
    /// Load an ONNX token-classification punctuation model.
    ///
    /// `labels_path` is `config.json` with `id2label` (mmBERT, Horizon,
    /// empiriolabs) or RUPunct's `id2label.json` (a plain index -> label map).
    pub fn load(
        model_path: &Path,
        tokenizer_path: &Path,
        labels_path: &Path,
        runtime_lib: Option<&Path>,
        intra_threads: usize,
    ) -> Result<Self, String> {
        if !model_path.is_file() {
            return Err(format!(
                "punctuation model not found: {}",
                model_path.display()
            ));
        }
        if !tokenizer_path.is_file() {
            return Err(format!(
                "punctuation tokenizer not found: {}",
                tokenizer_path.display()
            ));
        }
        let raw = std::fs::read_to_string(labels_path)
            .map_err(|e| format!("read punctuation labels {}: {e}", labels_path.display()))?;
        let json: serde_json::Value =
            serde_json::from_str(&raw).map_err(|e| format!("parse punctuation labels: {e}"))?;
        let map = match json.get("id2label") {
            Some(inner) => inner,
            None => &json,
        };
        let object = map
            .as_object()
            .ok_or_else(|| "punctuation labels are not an object".to_string())?;
        let mut pairs: Vec<(usize, String)> = Vec::new();
        for (index, value) in object {
            let id: usize = index
                .parse()
                .map_err(|_| format!("punctuation label index {index} is not a number"))?;
            let label = value
                .as_str()
                .ok_or_else(|| format!("punctuation label {index} is not a string"))?;
            pairs.push((id, label.to_string()));
        }
        pairs.sort_by_key(|(id, _)| *id);
        let mut labels = Vec::with_capacity(pairs.len());
        for (expected, (id, label)) in pairs.into_iter().enumerate() {
            if id != expected {
                return Err(format!("punctuation id2label gap at {id}"));
            }
            labels.push(
                parse_label(&label)
                    .ok_or_else(|| format!("unsupported punctuation label {label}"))?,
            );
        }
        let mut tokenizer = Tokenizer::from_file(tokenizer_path)
            .map_err(|e| format!("load punctuation tokenizer: {e}"))?;
        // Keep pathological windows inside the model's 512-token limit.
        let truncation = tokenizers::TruncationParams {
            max_length: 512,
            ..Default::default()
        };
        tokenizer
            .with_truncation(Some(truncation))
            .map_err(|e| format!("configure punctuation tokenizer: {e}"))?;
        let environment = crate::onnx::init_environment(runtime_lib, model_path)?;
        let session = Session::builder(&environment)
            .map_err(|e| format!("create ONNX session builder: {e}"))?
            .with_intra_threads(intra_threads.max(1))
            .map_err(|e| format!("configure ONNX threads: {e}"))?
            .commit_from_file(model_path)
            .map_err(|e| format!("load punctuation ONNX model: {e}"))?;
        let has_token_type_ids = session
            .inputs()
            .iter()
            .any(|outlet| outlet.name() == "token_type_ids");
        Ok(Self {
            session,
            tokenizer,
            labels,
            has_token_type_ids,
            _environment: environment,
        })
    }

    /// Restore punctuation and capitalization for an unpunctuated transcript.
    pub fn punctuate(&mut self, text: &str) -> Result<String, String> {
        let words: Vec<String> = text
            .split_whitespace()
            .map(|word| word.to_lowercase())
            .collect();
        if words.is_empty() {
            return Ok(String::new());
        }
        let mut out: Vec<String> = Vec::with_capacity(words.len());
        for chunk in words.chunks(WORDS_PER_WINDOW) {
            let joined = format!(" {}", chunk.join(" "));
            let encoding = self
                .tokenizer
                .encode(joined.as_str(), true)
                .map_err(|e| format!("punctuation tokenizer: {e}"))?;
            let ids: Vec<i64> = encoding.get_ids().iter().map(|&v| v as i64).collect();
            let mask: Vec<i64> = encoding
                .get_attention_mask()
                .iter()
                .map(|&v| v as i64)
                .collect();
            let types: Vec<i64> = encoding.get_type_ids().iter().map(|&v| v as i64).collect();
            let seq = ids.len();
            if seq == 0 {
                out.extend(chunk.iter().cloned());
                continue;
            }
            let shape = vec![1_i64, seq as i64];
            let ids_tensor = Tensor::from_array((shape.clone(), ids))
                .map_err(|e| format!("build input_ids tensor: {e}"))?;
            let mask_tensor = Tensor::from_array((shape.clone(), mask))
                .map_err(|e| format!("build attention_mask tensor: {e}"))?;
            let types_tensor = Tensor::from_array((shape, types))
                .map_err(|e| format!("build token_type_ids tensor: {e}"))?;
            let outputs = if self.has_token_type_ids {
                self.session
                    .run(ort::inputs![
                        "input_ids" => &ids_tensor,
                        "attention_mask" => &mask_tensor,
                        "token_type_ids" => &types_tensor
                    ])
                    .map_err(|e| format!("punctuation model inference: {e}"))?
            } else {
                self.session
                    .run(ort::inputs![
                        "input_ids" => &ids_tensor,
                        "attention_mask" => &mask_tensor
                    ])
                    .map_err(|e| format!("punctuation model inference: {e}"))?
            };
            let logits_value = outputs
                .get("logits")
                .ok_or_else(|| "punctuation model has no logits output".to_string())?;
            let (_, logits) = logits_value
                .try_extract_tensor::<f32>()
                .map_err(|e| format!("extract punctuation logits: {e}"))?;
            let num_labels = self.labels.len();
            let mut seen = vec![false; chunk.len()];
            let mut word_labels: Vec<Option<WordLabel>> = vec![None; chunk.len()];
            for (position, word_id) in encoding.get_word_ids().iter().enumerate() {
                let Some(word_id) = *word_id else { continue };
                let word_index = word_id as usize;
                if word_index >= chunk.len() || seen[word_index] || position >= seq {
                    continue;
                }
                seen[word_index] = true;
                let base = position * num_labels;
                if base + num_labels > logits.len() {
                    break;
                }
                let mut best = 0usize;
                let mut best_value = f32::NEG_INFINITY;
                for label in 0..num_labels {
                    let value = logits[base + label];
                    if value > best_value {
                        best_value = value;
                        best = label;
                    }
                }
                word_labels[word_index] = Some(self.labels[best]);
            }
            for (index, word) in chunk.iter().enumerate() {
                let label = word_labels[index].unwrap_or(WordLabel {
                    case: Case::Lower,
                    punct: "",
                });
                let cased = match label.case {
                    Case::Upper => word.to_uppercase(),
                    Case::Cap => capitalize(word),
                    Case::Lower => word.clone(),
                };
                out.push(format!("{cased}{}", label.punct));
            }
        }
        Ok(out.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_label, Case};

    #[test]
    fn horizon_labels_parse() {
        let label = parse_label(".|Cap").expect("label");
        assert_eq!(label.case, Case::Cap);
        assert_eq!(label.punct, ".");
        assert_eq!(parse_label("0|lower").expect("label").punct, "");
        assert_eq!(parse_label("?|UPPER").expect("label").case, Case::Upper);
        assert_eq!(parse_label("-|lower").expect("label").punct, " -");
    }

    #[test]
    fn mmbert_labels_parse() {
        let label = parse_label("C_COMMA").expect("label");
        assert_eq!(label.case, Case::Cap);
        assert_eq!(label.punct, ",");
        assert_eq!(parse_label("L_O").expect("label").punct, "");
        assert_eq!(parse_label("U_DASH").expect("label").case, Case::Upper);
    }

    #[test]
    fn rupunct_labels_parse() {
        let label = parse_label("UPPER_PERIOD").expect("label");
        assert_eq!(label.case, Case::Cap);
        assert_eq!(label.punct, ".");
        assert_eq!(parse_label("LOWER_COMMA").expect("label").case, Case::Lower);
        let total = parse_label("UPPER_TOTAL_VOSKL").expect("label");
        assert_eq!(total.case, Case::Upper);
        assert_eq!(total.punct, "!");
        assert_eq!(
            parse_label("LOWER_QUESTIONVOSKL").expect("label").punct,
            "?!"
        );
        assert_eq!(parse_label("LOWER_TIRE").expect("label").punct, " —");
    }

    #[test]
    fn empiriolabs_labels_parse() {
        let label = parse_label("CAP.").expect("label");
        assert_eq!(label.case, Case::Cap);
        assert_eq!(label.punct, ".");
        assert_eq!(parse_label("O").expect("label").punct, "");
        assert_eq!(parse_label("CAP").expect("label").case, Case::Cap);
        assert_eq!(parse_label(",").expect("label").punct, ",");
        assert!(parse_label("Z_UNKNOWN").is_none());
    }
}
