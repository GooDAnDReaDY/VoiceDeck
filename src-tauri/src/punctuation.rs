//! Optional punctuation and truecase stage after recognition (#748).
//!
//! Runs an ONNX token-classification model (RUPunct for Cyrillic, the
//! multilingual mmBERT models otherwise) over transcripts that carry no
//! punctuation at all. Installed from Components as runtime packages; a
//! missing component, a missing ONNX Runtime library or any model error
//! leaves the transcript unchanged.

use cleanup_core::punct::PunctuationRuntime;
use std::path::PathBuf;
use std::sync::Mutex;

struct Loaded {
    key: String,
    runtime: PunctuationRuntime,
}

static RUNTIME: Mutex<Option<Loaded>> = Mutex::new(None);

/// Candidates in preference order: (package id, model file, labels file).
fn candidates(cyrillic: bool) -> Vec<(&'static str, &'static str, &'static str)> {
    let mut list: Vec<(&'static str, &'static str, &'static str)> = Vec::new();
    if cyrillic {
        list.push(("punct-rupunct", "model.onnx", "id2label.json"));
    }
    list.push(("punct-mmbert-small", "model_quantized.onnx", "config.json"));
    list.push(("punct-mmbert-base", "model_quantized.onnx", "config.json"));
    list.push(("punct-empiriolabs", "model_quantized.onnx", "config.json"));
    list
}

/// True when the text has no sentence punctuation at all — the stage only
/// fills in unpunctuated transcripts and never rewrites existing marks.
pub(crate) fn needs_punctuation(text: &str) -> bool {
    !text
        .chars()
        .any(|c| matches!(c, '.' | ',' | '?' | '!' | ';' | ':' | '…'))
}

fn has_cyrillic(text: &str) -> bool {
    text.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c))
}

/// Restore punctuation and capitalization. Returns `None` when the text is
/// already punctuated, no model component is installed or inference fails.
pub(crate) fn restore(text: &str) -> Option<String> {
    if text.trim().is_empty() || !needs_punctuation(text) {
        return None;
    }
    let cyrillic = has_cyrillic(text);
    let mut chosen: Option<(String, PathBuf, &'static str, &'static str)> = None;
    for (id, model, labels) in candidates(cyrillic) {
        if let Some(dir) = crate::runtime_packages::punctuation_package_dir(id) {
            chosen = Some((id.to_string(), dir, model, labels));
            break;
        }
    }
    let (id, dir, model_name, labels_name) = chosen?;
    let runtime_lib = crate::cleanup_engine::runtime_library_path()?;
    let key = format!("{id}@{}", dir.display());
    let mut guard = RUNTIME.lock().ok()?;
    let reload = guard
        .as_ref()
        .map(|loaded| loaded.key != key)
        .unwrap_or(true);
    if reload {
        let runtime = PunctuationRuntime::load(
            &dir.join(model_name),
            &dir.join("tokenizer.json"),
            &dir.join(labels_name),
            Some(&runtime_lib),
            2,
        )
        .ok()?;
        *guard = Some(Loaded { key, runtime });
    }
    let loaded = guard.as_mut()?;
    let mut lines: Vec<String> = Vec::new();
    for line in text.split('\n') {
        if line.trim().is_empty() {
            lines.push(line.to_string());
        } else {
            lines.push(loaded.runtime.punctuate(line).ok()?);
        }
    }
    let restored = lines.join("\n");
    if restored.trim().is_empty() {
        None
    } else {
        Some(restored)
    }
}

#[cfg(test)]
mod tests {
    use super::needs_punctuation;

    #[test]
    fn only_unpunctuated_text_needs_restoration() {
        assert!(needs_punctuation("привет как дела"));
        assert!(needs_punctuation("hello how are you"));
        assert!(!needs_punctuation("Привет, как дела?"));
        assert!(!needs_punctuation("Hello."));
        assert!(!needs_punctuation("вопрос: ответ"));
    }
}
