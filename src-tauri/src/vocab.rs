//! Vocabulary suggestions (#311): repeated terms from the user's own
//! dictations that the models keep missing, optionally ranked by the
//! cleanup model.

use std::collections::HashMap;
use std::time::Duration;

use serde::Serialize;

use crate::settings::Settings;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct VocabSuggestion {
    pub word: String,
    pub count: u32,
    pub reason: String,
}

const STOP_WORDS: &[&str] = &[
    "about",
    "after",
    "again",
    "against",
    "almost",
    "also",
    "always",
    "another",
    "around",
    "because",
    "been",
    "before",
    "being",
    "between",
    "both",
    "cannot",
    "could",
    "does",
    "done",
    "down",
    "during",
    "each",
    "even",
    "ever",
    "every",
    "from",
    "have",
    "here",
    "into",
    "just",
    "know",
    "like",
    "made",
    "make",
    "many",
    "more",
    "most",
    "much",
    "must",
    "need",
    "never",
    "only",
    "other",
    "over",
    "please",
    "should",
    "since",
    "some",
    "still",
    "such",
    "than",
    "thank",
    "thanks",
    "that",
    "their",
    "them",
    "then",
    "there",
    "these",
    "they",
    "thing",
    "think",
    "this",
    "those",
    "through",
    "time",
    "today",
    "tomorrow",
    "under",
    "until",
    "very",
    "want",
    "were",
    "what",
    "when",
    "where",
    "which",
    "while",
    "will",
    "with",
    "would",
    "your",
    "yesterday",
    "это",
    "этот",
    "эта",
    "эти",
    "этого",
    "этой",
    "этих",
    "как",
    "так",
    "что",
    "чтобы",
    "когда",
    "если",
    "есть",
    "был",
    "была",
    "были",
    "быть",
    "мне",
    "тебя",
    "вас",
    "они",
    "она",
    "оно",
    "его",
    "её",
    "их",
    "все",
    "всё",
    "уже",
    "ещё",
    "очень",
    "просто",
    "можно",
    "нужно",
    "надо",
    "будет",
    "будут",
    "который",
    "которая",
    "которое",
    "которые",
    "потому",
    "поэтому",
    "также",
    "только",
    "даже",
    "всегда",
    "никогда",
    "сейчас",
    "потом",
    "затем",
    "здесь",
    "там",
    "где",
    "почему",
    "какой",
    "такая",
    "такое",
    "такие",
    "меня",
    "нам",
    "вам",
    "них",
    "него",
    "нее",
    "этом",
    "тоже",
    "более",
    "менее",
    "после",
    "перед",
    "между",
    "через",
    "около",
    "сегодня",
    "завтра",
    "вчера",
];

fn is_stop(word: &str) -> bool {
    STOP_WORDS.contains(&word)
}

/// Repeated terms that look like names, products or acronyms and are not in
/// the dictionary yet. `known` and `ignored` are matched case-insensitively.
fn candidates(
    texts: &[String],
    known: &[String],
    ignored: &[String],
    limit: usize,
) -> Vec<VocabSuggestion> {
    let known: Vec<String> = known.iter().map(|w| w.trim().to_lowercase()).collect();
    let ignored: Vec<String> = ignored.iter().map(|w| w.trim().to_lowercase()).collect();
    // word -> (count, shape): acronym 3, mixed case 2, digits 1, plain 0.
    let mut counts: HashMap<String, (u32, u32, String)> = HashMap::new();
    for text in texts {
        for raw in text.split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_' || c == '.'))
        {
            let word = raw.trim_matches(|c: char| c == '.' || c == '-' || c == '_');
            if !word.chars().any(|c| c.is_alphabetic()) {
                continue;
            }
            let upper = word.chars().filter(|c| c.is_uppercase()).count();
            let lower_count = word.chars().filter(|c| c.is_lowercase()).count();
            let acronym = upper >= 2
                && word
                    .chars()
                    .all(|c| c.is_uppercase() || c.is_ascii_digit() || c == '.' || c == '-');
            // Short lowercase tokens are noise; short all-caps are terms
            // (GPU, API, CPU) and stay.
            if word.chars().count() < 4 && !acronym {
                continue;
            }
            let lower = word.to_lowercase();
            if is_stop(&lower) || known.iter().any(|k| k == &lower) || ignored.contains(&lower) {
                continue;
            }
            let digits = word.chars().any(|c| c.is_ascii_digit());
            let shape = if acronym {
                3
            } else if upper > 0 && lower_count > 0 {
                2
            } else if digits {
                1
            } else {
                0
            };
            let entry = counts
                .entry(lower.clone())
                .or_insert((0, 0, word.to_string()));
            entry.0 += 1;
            entry.1 = entry.1.max(shape);
        }
    }
    let mut out: Vec<(VocabSuggestion, u32)> = counts
        .into_iter()
        .filter(|(_, (count, _, _))| *count >= 2)
        .map(|(_, (count, shape, word))| {
            let reason = match shape {
                3 => "acronym",
                2 => "name",
                _ => "frequent",
            };
            (
                VocabSuggestion {
                    word,
                    count,
                    reason: reason.to_string(),
                },
                shape,
            )
        })
        .collect();
    out.sort_by(|a, b| {
        (b.1, b.0.count)
            .cmp(&(a.1, a.0.count))
            .then_with(|| a.0.word.cmp(&b.0.word))
    });
    out.into_iter().map(|(item, _)| item).take(limit).collect()
}

/// Ask the cleanup model which candidates are user-specific terms. Any
/// failure falls back to the local ranking.
fn refine_with_model(
    candidates: &[VocabSuggestion],
    settings: &Settings,
) -> Option<Vec<VocabSuggestion>> {
    let list = candidates
        .iter()
        .map(|s| format!("{} ({})", s.word, s.count))
        .collect::<Vec<_>>()
        .join(", ");
    let system = "You pick vocabulary terms for a dictation app. From the candidate list, \
                  choose terms that are specific to this user: names, products, acronyms and \
                  technical terms. Reply with one term per line, at most 12 lines, no \
                  explanations. Only terms from the list.";
    let reply =
        crate::llm::complete(system, &list, settings, Duration::from_secs(120), 0.1).ok()?;
    let mut out: Vec<VocabSuggestion> = Vec::new();
    for line in reply.text.lines() {
        let word = line.trim().trim_start_matches("- ").trim();
        let Some(hit) = candidates
            .iter()
            .find(|c| c.word.eq_ignore_ascii_case(word))
        else {
            continue;
        };
        if out.iter().any(|c| c.word.eq_ignore_ascii_case(&hit.word)) {
            continue;
        }
        let mut hit = hit.clone();
        hit.reason = "ai".into();
        out.push(hit);
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

#[tauri::command]
pub async fn suggest_vocabulary(
    app: tauri::AppHandle,
    window: tauri::Window,
    ai: bool,
) -> Result<Vec<VocabSuggestion>, String> {
    crate::require_studio(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        let settings = crate::settings::load(&app);
        let texts = crate::history::recent_texts(&app, 300);
        let known = settings.custom_words.clone().unwrap_or_default();
        let ignored = settings.vocab_ignored.clone().unwrap_or_default();
        let candidates = candidates(&texts, &known, &ignored, 40);
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        if !ai {
            return Ok(candidates.into_iter().take(12).collect());
        }
        match refine_with_model(&candidates, &settings) {
            Some(mut ranked) => {
                log::info!("vocab: model ranked {} term(s)", ranked.len());
                ranked.truncate(12);
                Ok(ranked)
            }
            None => {
                log::info!("vocab: model ranking unavailable; keeping local candidates");
                Ok(candidates.into_iter().take(12).collect())
            }
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn ignore_vocabulary_word(
    app: tauri::AppHandle,
    window: tauri::Window,
    word: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let word = word.trim();
    if word.is_empty() || word.chars().count() > 64 {
        return Err("invalid word".into());
    }
    crate::settings::update(&app, |s| {
        let mut list = s.vocab_ignored.clone().unwrap_or_default();
        if !list.iter().any(|w| w.eq_ignore_ascii_case(word)) {
            list.push(word.to_string());
            if list.len() > 500 {
                list.drain(..list.len() - 500);
            }
        }
        s.vocab_ignored = Some(list);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_terms_are_suggested() {
        let texts = vec![
            "Deploy the Kubernetes cluster".to_string(),
            "the Kubernetes cluster is ready".to_string(),
            "We ship with Kubernetes".to_string(),
        ];
        let found = candidates(&texts, &[], &[], 10);
        let kube = found
            .iter()
            .find(|s| s.word == "Kubernetes")
            .expect("Kubernetes should be a candidate");
        assert_eq!(kube.count, 3);
        assert_eq!(kube.reason, "name");
    }

    #[test]
    fn dictionary_and_ignored_words_are_skipped() {
        let texts = vec![
            "Kubernetes again".to_string(),
            "Kubernetes again".to_string(),
        ];
        assert!(candidates(&texts, &["kubernetes".to_string()], &[], 10).is_empty());
        assert!(candidates(&texts, &[], &["KUBERNETES".to_string()], 10).is_empty());
    }

    #[test]
    fn acronyms_outrank_plain_words() {
        let texts = vec![
            "The GPU is busy".to_string(),
            "another GPU".to_string(),
            "кластер готов".to_string(),
            "кластер упал".to_string(),
        ];
        let found = candidates(&texts, &[], &[], 10);
        assert_eq!(found[0].word, "GPU");
        assert_eq!(found[0].reason, "acronym");
        let ru = found
            .iter()
            .find(|s| s.word == "кластер")
            .expect("кластер should be a candidate");
        assert_eq!(ru.reason, "frequent");
    }

    #[test]
    fn stop_words_and_short_tokens_are_skipped() {
        let texts = vec!["that this with".to_string(), "that this with".to_string()];
        assert!(candidates(&texts, &[], &[], 10).is_empty());
    }
}
