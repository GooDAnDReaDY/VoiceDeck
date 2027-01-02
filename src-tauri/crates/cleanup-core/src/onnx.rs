//! ONNX Runtime wrapper for the cleanup model (dynamic library loading).
use crate::decoder::{cleanup_from_labels, extract_units, Label};
use crate::tokenizer::WordPieceTokenizer;
use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const DELETE_LABELS: [&str; 7] = [
    "KEEP",
    "FILLER_VOCAL",
    "REPEAT",
    "FILLER_DISCOURSE",
    "B-REPAIR",
    "I-REPAIR",
    "OPENER",
];
const PUNCT_LABELS: [&str; 10] = ["none", ",", ".", "?", "!", ":", ";", "—", "\n", "•"];
const LINE_LABELS: [&str; 3] = ["none", "newline", "bullet"];
const CASE_LABELS: [&str; 4] = ["keep", "capitalize", "lower", "upper"];
const QUOTE_LABELS: [&str; 3] = ["O", "B-QUOTE", "I-QUOTE"];

/// Minimum softmax probability for a punctuation mark to be applied; below it
/// the word keeps no mark. Picked on FLEURS-500 and the marks set: dash and
/// colon gain, comma and period stay.
const PUNCT_MIN_PROB: f32 = 0.6;

static ENVIRONMENT: OnceLock<Result<Environment, String>> = OnceLock::new();

/// Load (once) and return the ONNX Runtime environment from the given dynamic
/// library or the standard probes. Shared by the cleanup and punctuation
/// runtimes (#748).
pub(crate) fn init_environment(
    runtime_lib: Option<&Path>,
    model_path: &Path,
) -> Result<Environment, String> {
    let lib = resolve_runtime_library(runtime_lib, model_path);
    let lib = lib.ok_or_else(|| {
        "ONNX Runtime library not found (set VOICEDECK_ONNXRUNTIME_PATH)".to_string()
    })?;
    let env_result = ENVIRONMENT.get_or_init(|| {
        ort::init_from(&lib)
            .map_err(|e| format!("load ONNX Runtime {}: {e}", lib.display()))?
            .build()
            .map_err(|e| format!("init ONNX Runtime: {e}"))
    });
    env_result.as_ref().map_err(|e| e.clone()).cloned()
}

pub struct CleanupRuntime {
    tokenizer: WordPieceTokenizer,
    session: Session,
    _environment: Environment,
}

impl CleanupRuntime {
    /// Load the model, tokenizer and ONNX Runtime dynamic library.
    ///
    /// `runtime_lib` points to `onnxruntime.dll` / `libonnxruntime.so`; when
    /// omitted (debug/test builds) the standard file names next to the model
    /// or the `VOICEDECK_ONNXRUNTIME_PATH` environment variable are probed.
    /// Release callers must pass a verified explicit path.
    pub fn load(
        model_path: &Path,
        tokenizer_path: &Path,
        runtime_lib: Option<&Path>,
        intra_threads: usize,
    ) -> Result<Self, String> {
        if !model_path.is_file() {
            return Err(format!("cleanup model not found: {}", model_path.display()));
        }
        if !tokenizer_path.is_file() {
            return Err(format!(
                "cleanup tokenizer not found: {}",
                tokenizer_path.display()
            ));
        }
        let tokenizer = WordPieceTokenizer::from_file(tokenizer_path)?;
        let environment = init_environment(runtime_lib, model_path)?;
        let session = Session::builder(&environment)
            .map_err(|e| format!("create ONNX session builder: {e}"))?
            .with_intra_threads(intra_threads.max(1))
            .map_err(|e| format!("configure ONNX threads: {e}"))?
            .commit_from_file(model_path)
            .map_err(|e| format!("load cleanup ONNX model: {e}"))?;
        Ok(Self {
            tokenizer,
            session,
            _environment: environment,
        })
    }

    pub fn cleanup(&mut self, raw_text: &str) -> Result<String, String> {
        let labels = self.predict_labels(raw_text)?;
        if labels.is_empty() {
            return Ok(raw_text.trim().to_string());
        }
        cleanup_from_labels(raw_text, &labels)
    }

    pub fn predict_labels(&mut self, raw_text: &str) -> Result<Vec<Label>, String> {
        let units = extract_units(raw_text);
        let size = units.len();
        if size == 0 {
            return Ok(Vec::new());
        }
        let mut del_acc = vec![[0f32; 7]; size];
        let mut punct_acc = vec![[0f32; 10]; size];
        let mut case_acc = vec![[0f32; 4]; size];
        let mut quote_acc = vec![[0f32; 3]; size];
        let mut line_acc = vec![[0f32; 3]; size];
        let mut counts = vec![0f32; size];
        let window = 96usize;
        let overlap = 16usize;
        let max_length = 192usize;
        let step = window - overlap;
        let mut start = 0usize;
        while start < size {
            let end = (start + window).min(size);
            let window_units: Vec<String> =
                units[start..end].iter().map(|u| u.text.clone()).collect();
            let window_len = window_units.len();
            let encoded = self.tokenizer.encode_units(&window_units, max_length);
            self.run_window(
                &encoded,
                start,
                window_len,
                size,
                &mut del_acc,
                &mut punct_acc,
                &mut case_acc,
                &mut quote_acc,
                &mut line_acc,
                &mut counts,
            )?;
            if end >= size {
                break;
            }
            start += step;
        }
        let mut labels = Vec::with_capacity(size);
        for index in 0..size {
            let denom = counts[index].max(1.0);
            let del_id = argmax_scaled(&del_acc[index], denom);
            // A mark the model is not sure about is left out: a missing comma
            // reads better than a confidently wrong one.
            let (punct_id, punct_prob) = best_scaled(&punct_acc[index], denom);
            let punct_id = if punct_id != 0 && punct_prob < PUNCT_MIN_PROB {
                0
            } else {
                punct_id
            };
            let case_id = argmax_scaled(&case_acc[index], denom);
            let quote_id = argmax_scaled(&quote_acc[index], denom);
            let line_id = argmax_scaled(&line_acc[index], denom);
            let mut label = Label {
                delete: DELETE_LABELS[del_id].to_string(),
                punct_after: PUNCT_LABELS[punct_id].to_string(),
                case: CASE_LABELS[case_id].to_string(),
                quote: QUOTE_LABELS[quote_id].to_string(),
                line_before: LINE_LABELS[line_id].to_string(),
            };
            if units[index].protected {
                label.delete = "KEEP".to_string();
                label.case = "keep".to_string();
            }
            labels.push(label);
        }
        Ok(labels)
    }

    #[allow(clippy::too_many_arguments)]
    fn run_window(
        &mut self,
        encoded: &crate::tokenizer::Encoded,
        unit_offset: usize,
        window_len: usize,
        total_units: usize,
        del_acc: &mut [[f32; 7]],
        punct_acc: &mut [[f32; 10]],
        case_acc: &mut [[f32; 4]],
        quote_acc: &mut [[f32; 3]],
        line_acc: &mut [[f32; 3]],
        counts: &mut [f32],
    ) -> Result<(), String> {
        let seq = encoded.input_ids.len();
        let shape = vec![1_i64, seq as i64];
        let ids_tensor = Tensor::from_array((shape.clone(), encoded.input_ids.clone()))
            .map_err(|e| format!("build input_ids tensor: {e}"))?;
        let mask_tensor = Tensor::from_array((shape.clone(), encoded.attention_mask.clone()))
            .map_err(|e| format!("build attention_mask tensor: {e}"))?;
        let types_tensor = Tensor::from_array((shape, encoded.token_type_ids.clone()))
            .map_err(|e| format!("build token_type_ids tensor: {e}"))?;
        let outputs = self
            .session
            .run(ort::inputs![
                "input_ids" => &ids_tensor,
                "attention_mask" => &mask_tensor,
                "token_type_ids" => &types_tensor
            ])
            .map_err(|e| format!("cleanup model inference: {e}"))?;
        let (_, del_logits) = outputs["delete_logits"]
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("extract delete logits: {e}"))?;
        let (_, punct_logits) = outputs["punct_logits"]
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("extract punct logits: {e}"))?;
        let (_, case_logits) = outputs["case_logits"]
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("extract case logits: {e}"))?;
        let (_, quote_logits) = outputs["quote_logits"]
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("extract quote logits: {e}"))?;
        let (_, line_logits) = outputs["line_logits"]
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("extract line logits: {e}"))?;
        if del_logits.len() < seq * 7
            || punct_logits.len() < seq * 10
            || case_logits.len() < seq * 4
            || quote_logits.len() < seq * 3
            || line_logits.len() < seq * 3
        {
            return Err("cleanup model returned truncated logits".to_string());
        }
        let mut seen = vec![false; window_len];
        for (position, word_id) in encoded.word_ids.iter().enumerate() {
            if position >= seq {
                break;
            }
            let Some(word_id) = *word_id else {
                continue;
            };
            if word_id >= window_len || seen[word_id] {
                continue;
            }
            seen[word_id] = true;
            let index = unit_offset + word_id;
            if index >= total_units {
                break;
            }
            let local = word_id.min(window_len.saturating_sub(1));
            let weight = (local + 1).min(window_len - local) as f32;
            let del = log_softmax_slice(&del_logits[position * 7..position * 7 + 7]);
            let punct = log_softmax_slice(&punct_logits[position * 10..position * 10 + 10]);
            let case = log_softmax_slice(&case_logits[position * 4..position * 4 + 4]);
            let quote = log_softmax_slice(&quote_logits[position * 3..position * 3 + 3]);
            let line = log_softmax_slice(&line_logits[position * 3..position * 3 + 3]);
            for i in 0..7 {
                del_acc[index][i] += del[i] * weight;
            }
            for i in 0..10 {
                punct_acc[index][i] += punct[i] * weight;
            }
            for i in 0..4 {
                case_acc[index][i] += case[i] * weight;
            }
            for i in 0..3 {
                quote_acc[index][i] += quote[i] * weight;
            }
            for i in 0..3 {
                line_acc[index][i] += line[i] * weight;
            }
            counts[index] += weight;
        }
        Ok(())
    }
}

fn resolve_runtime_library(explicit: Option<&Path>, model_path: &Path) -> Option<PathBuf> {
    if let Some(path) = explicit {
        if path.is_file() {
            return Some(path.to_path_buf());
        }
        return None;
    }
    #[cfg(any(test, debug_assertions))]
    if let Some(env_path) = std::env::var_os("VOICEDECK_ONNXRUNTIME_PATH") {
        let path = PathBuf::from(env_path);
        if path.is_file() {
            return Some(path);
        }
    }
    let names: &[&str] = if cfg!(target_os = "windows") {
        &["onnxruntime.dll"]
    } else if cfg!(target_os = "macos") {
        &["libonnxruntime.dylib"]
    } else {
        &["libonnxruntime.so", "libonnxruntime.so.1"]
    };
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(parent) = model_path.parent() {
        dirs.push(parent.to_path_buf());
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.to_path_buf());
        }
    }
    for dir in dirs {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn log_softmax_slice(logits: &[f32]) -> Vec<f32> {
    let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let sum: f32 = logits.iter().map(|v| (v - max).exp()).sum();
    let log_sum = sum.ln();
    logits.iter().map(|v| v - max - log_sum).collect()
}

fn argmax_scaled(values: &[f32], denom: f32) -> usize {
    let mut best = 0usize;
    let mut best_value = f32::NEG_INFINITY;
    for (index, value) in values.iter().enumerate() {
        let scaled = *value / denom;
        if scaled > best_value {
            best_value = scaled;
            best = index;
        }
    }
    best
}

/// Best class and its softmax probability over the averaged window logits.
fn best_scaled(values: &[f32], denom: f32) -> (usize, f32) {
    let mut best = 0usize;
    let mut best_value = f32::NEG_INFINITY;
    for (index, value) in values.iter().enumerate() {
        let scaled = *value / denom;
        if scaled > best_value {
            best_value = scaled;
            best = index;
        }
    }
    let sum: f32 = values
        .iter()
        .map(|value| (value / denom - best_value).exp())
        .sum();
    let prob = if sum > 0.0 { 1.0 / sum } else { 0.0 };
    (best, prob)
}

#[cfg(test)]
mod tests {
    use super::best_scaled;

    #[test]
    fn a_confident_logit_gives_a_high_probability() {
        let (best, prob) = best_scaled(&[0.0, 4.0, 0.0], 1.0);
        assert_eq!(best, 1);
        assert!(prob > 0.9, "prob {prob}");
    }

    #[test]
    fn an_uncertain_split_stays_below_the_threshold() {
        let (best, prob) = best_scaled(&[1.0, 1.1], 1.0);
        assert_eq!(best, 1);
        assert!(prob < 0.6, "prob {prob}");
    }
}
