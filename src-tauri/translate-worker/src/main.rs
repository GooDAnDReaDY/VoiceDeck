//! VoiceDeck local translation worker.
//!
//! Runs a CTranslate2 model (OPUS-MT, M2M100 or NLLB) in a separate process so
//! the main app stays small and can install the engine on demand.
//!
//! Protocol: one JSON object per line on stdin, one JSON object per line on
//! stdout. `{"ready":true}` is emitted after the model is loaded.

use std::io::{BufRead, Write};
use std::process::ExitCode;

use ct2rs::{Config, Tokenizer, Translator};
use serde_json::{json, Value};

fn nllb_code(code: &str) -> Option<&'static str> {
    Some(match code.to_ascii_lowercase().as_str() {
        "ru" => "rus_Cyrl",
        "en" => "eng_Latn",
        "de" => "deu_Latn",
        "fr" => "fra_Latn",
        "es" => "spa_Latn",
        "it" => "ita_Latn",
        "pt" => "por_Latn",
        "nl" => "nld_Latn",
        "pl" => "pol_Latn",
        "uk" => "ukr_Cyrl",
        "tr" => "tur_Latn",
        "ar" => "arb_Arab",
        "hi" => "hin_Deva",
        "ja" => "jpn_Jpan",
        "ko" => "kor_Hang",
        "zh" => "zho_Hans",
        _ => return None,
    })
}

fn translate<T: Tokenizer>(
    translator: &Translator<T>,
    engine: &str,
    text: &str,
    source: &str,
    target: &str,
) -> Result<String, String> {
    let result = match engine {
        "m2m100" => translator
            .translate_batch_with_source_and_target_prefix(
                &[text],
                &[vec![format!("__{source}__")]],
                &[vec![format!("__{target}__")]],
                &Default::default(),
                None,
            )
            .map_err(|e| e.to_string())?,
        "nllb" => {
            let src =
                nllb_code(source).ok_or_else(|| format!("unsupported NLLB source: {source}"))?;
            let tgt =
                nllb_code(target).ok_or_else(|| format!("unsupported NLLB target: {target}"))?;
            translator
                .translate_batch_with_source_and_target_prefix(
                    &[text],
                    &[vec![src.to_string()]],
                    &[vec![tgt.to_string()]],
                    &Default::default(),
                    None,
                )
                .map_err(|e| e.to_string())?
        }
        _ => translator
            .translate_batch(&[text], &Default::default(), None)
            .map_err(|e| e.to_string())?,
    };
    result
        .into_iter()
        .next()
        .map(|(text, _)| text)
        .ok_or_else(|| "empty translation".to_string())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: translate-worker <model-dir> <opus|m2m100|nllb>");
        return ExitCode::from(2);
    }
    let model_dir = &args[1];
    let engine = args[2].to_ascii_lowercase();
    let translator = match Translator::new(model_dir, &Config::default()) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("model load failed: {e}");
            return ExitCode::from(3);
        }
    };
    println!("{{\"ready\":true}}");
    let _ = std::io::stdout().flush();

    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(e) => {
                eprintln!("stdin: {e}");
                break;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                println!(
                    "{}",
                    json!({"ok": false, "error": format!("bad json: {e}")})
                );
                let _ = std::io::stdout().flush();
                continue;
            }
        };
        let text = req["text"].as_str().unwrap_or("");
        let source = req["source"].as_str().unwrap_or("");
        let target = req["target"].as_str().unwrap_or("");
        let response = match translate(&translator, &engine, text, source, target) {
            Ok(t) => json!({"ok": true, "text": t}),
            Err(e) => json!({"ok": false, "error": e}),
        };
        println!("{response}");
        let _ = std::io::stdout().flush();
    }
    ExitCode::SUCCESS
}
