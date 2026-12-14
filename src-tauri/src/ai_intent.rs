//! One deterministic intent layer for on-demand AI processing.
//!
//! Two parsers exist in the app (`command_mode::parse` and
//! `assistant::detect_command`). This module composes them and adds the
//! triggers the AI-processing feature needs: inline arithmetic, trailing
//! commands ("… переведи на английский") and an explicit `ассистент:` tail.

use crate::settings::Settings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    Leading,
    Trailing,
    Inline,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Calculate,
    Translate,
    Bilingual,
    TranslateLast,
    Letter,
    Shorten,
    Summary,
    Fix,
    Custom,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub kind: Kind,
    /// Text the action operates on. Empty for a "last dictation" command.
    pub source: String,
    pub target: Option<String>,
    pub instruction: Option<String>,
    /// Full text with the answer appended, only for `Calculate`.
    pub result: Option<String>,
    pub position: Position,
    pub trigger: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Requirement {
    Master,
    Llm,
    Translation,
}

impl Plan {
    pub fn requirement(&self) -> Requirement {
        match self.kind {
            Kind::Calculate => Requirement::Master,
            Kind::Letter | Kind::Shorten | Kind::Summary | Kind::Fix | Kind::Custom => {
                Requirement::Llm
            }
            Kind::Translate | Kind::Bilingual | Kind::TranslateLast => Requirement::Translation,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Readiness {
    pub master: bool,
    pub polish: bool,
    pub commands: bool,
    pub llm: bool,
    pub translation: bool,
    /// A remote provider is configured but consent does not allow the call.
    pub cloud_blocked: bool,
}

#[derive(serde::Serialize)]
pub struct AiStatus {
    pub master: bool,
    pub polish: bool,
    pub commands: bool,
    pub llm: bool,
    pub translation: bool,
    pub provider: String,
    pub model: String,
    pub cloud_remote: bool,
    pub cloud_consent: String,
    pub cloud_allowed: bool,
    pub missing: Vec<&'static str>,
}

pub fn status(app: &tauri::AppHandle, settings: &Settings) -> AiStatus {
    let ready = readiness(app, settings);
    let mut missing = Vec::new();
    if !ready.master {
        missing.push("master");
    }
    if ready.master && !ready.commands {
        missing.push("commands");
    }
    if ready.master && !ready.llm {
        missing.push("llm");
    }
    if ready.master && !ready.translation {
        missing.push("translation");
    }
    if ready.master && ready.cloud_blocked {
        missing.push("cloud_consent");
    }
    AiStatus {
        master: ready.master,
        polish: ready.polish,
        commands: ready.commands,
        llm: ready.llm,
        translation: ready.translation,
        provider: settings
            .postprocess_provider
            .clone()
            .unwrap_or_else(|| "custom".into()),
        model: settings
            .local_llm_model
            .clone()
            .or_else(|| settings.postprocess_model.clone())
            .unwrap_or_default(),
        cloud_remote: crate::postprocess::is_remote_endpoint(settings),
        cloud_consent: settings
            .cloud_consent
            .clone()
            .unwrap_or_else(|| "never".into()),
        cloud_allowed: !ready.cloud_blocked,
        missing,
    }
}

#[tauri::command]
pub fn get_ai_status(app: tauri::AppHandle) -> AiStatus {
    let settings = crate::settings::load(&app);
    status(&app, &settings)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blocked {
    pub reason: &'static str,
    pub tab: &'static str,
    pub focus: &'static str,
    pub model_category: Option<&'static str>,
}

pub fn readiness(app: &tauri::AppHandle, settings: &Settings) -> Readiness {
    let master = settings.ai_enabled();
    let provider = settings
        .postprocess_provider
        .clone()
        .unwrap_or_else(|| "custom".into());
    let local = provider == "voicedeck-local" || crate::postprocess::provider_needs_local(settings);
    let llm = if local {
        crate::local_llm::ready_for(settings)
    } else {
        true
    };
    let translation = crate::translation_mt::has_model()
        || llm
        || crate::models::select_installed_model(app, None, true, false).is_some();
    Readiness {
        master,
        polish: settings.ai_polish_enabled(),
        commands: settings.ai_commands_enabled(),
        llm,
        translation,
        cloud_blocked: crate::postprocess::is_remote_endpoint(settings)
            && !crate::llm::cloud_consent_allows_settings(settings),
    }
}

pub fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Calculate => "calculate",
        Kind::Translate => "translate",
        Kind::Bilingual => "bilingual",
        Kind::TranslateLast => "translate_last",
        Kind::Letter => "letter",
        Kind::Shorten => "shorten",
        Kind::Summary => "summary",
        Kind::Fix => "fix",
        Kind::Custom => "custom",
    }
}

/// Two labelled blocks, as shown for a bilingual request.
pub fn bilingual_text(
    source: &str,
    translation: &str,
    source_label: &str,
    target_label: &str,
) -> String {
    format!(
        "{}:\n{}\n\n{}:\n{}",
        source_label.to_uppercase(),
        source.trim(),
        target_label.to_uppercase(),
        translation.trim()
    )
}

pub fn blocked(plan: &Plan, ready: &Readiness) -> Option<Blocked> {
    if !ready.master {
        return Some(Blocked {
            reason: "master",
            tab: "rules",
            focus: "ai-master",
            model_category: None,
        });
    }
    if !matches!(plan.kind, Kind::Calculate) && !ready.commands {
        return Some(Blocked {
            reason: "commands",
            tab: "rules",
            focus: "ai-commands",
            model_category: None,
        });
    }
    match plan.requirement() {
        Requirement::Master => None,
        Requirement::Llm if ready.cloud_blocked => Some(Blocked {
            reason: "cloud_consent",
            tab: "rules",
            focus: "ai-cloud-consent",
            model_category: None,
        }),
        Requirement::Llm if !ready.llm => Some(Blocked {
            reason: "llm",
            tab: "slm",
            focus: "ai-models",
            model_category: Some("polish"),
        }),
        Requirement::Llm => None,
        Requirement::Translation if ready.cloud_blocked => Some(Blocked {
            reason: "cloud_consent",
            tab: "rules",
            focus: "ai-cloud-consent",
            model_category: None,
        }),
        Requirement::Translation if !ready.translation => Some(Blocked {
            reason: "translation",
            tab: "slm",
            focus: "ai-models",
            model_category: Some("translate"),
        }),
        Requirement::Translation => None,
    }
}

/// Bilingual requests can be a standalone instruction: "… и переведи на
/// английский", "дай мне расшифровку … на русском и переведи …". The source
/// is the previous transcript.
fn leading_bilingual(text: &str, settings: &Settings) -> Option<Plan> {
    let lower = text.trim().to_lowercase();
    let translate = lower.contains("перев") || lower.contains("translate");
    let two_languages = [
        "оригинал",
        "двух язык",
        "bilingual",
        "both languages",
        "original",
        "расшифровк",
    ]
    .iter()
    .any(|needle| lower.contains(needle));
    let starts = [
        "переведи",
        "translate",
        "дай мне",
        "покажи",
        "сделай",
        "give me",
        "show",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix));
    if !translate || !two_languages || !starts {
        return None;
    }
    Some(Plan {
        kind: Kind::Bilingual,
        source: String::new(),
        target: trailing_target(&lower, settings),
        instruction: None,
        result: None,
        position: Position::Leading,
        trigger: "bilingual".into(),
    })
}

/// Detect the first actionable intent in a transcript. `None` means ordinary
/// dictation.
pub fn detect(text: &str, settings: &Settings) -> Option<Plan> {
    if let Some(result) = crate::calc::apply(text) {
        return Some(Plan {
            kind: Kind::Calculate,
            source: text.to_string(),
            target: None,
            instruction: None,
            result: Some(result),
            position: Position::Inline,
            trigger: "calculate".into(),
        });
    }

    // A bilingual request can be the whole utterance: "переведи на
    // английский и покажи оригинал" or "дай мне расшифровку … и переведи …".
    if let Some(plan) = leading_bilingual(text, settings) {
        return Some(plan);
    }

    // Leading commands keep the historical behavior: the rest of the
    // utterance is the source, an empty rest means "the last dictation".
    if let Some((action, rest, target)) = crate::assistant::detect_command(text) {
        let (kind, trigger) = match action.as_str() {
            "letter" => (Kind::Letter, "letter"),
            "short" => (Kind::Shorten, "shorten"),
            "summary" => (Kind::Summary, "summary"),
            "fix" => (Kind::Fix, "fix"),
            "translate_last" => (Kind::TranslateLast, "translate"),
            "translate" => {
                if rest.trim().is_empty() {
                    (Kind::TranslateLast, "translate")
                } else {
                    (Kind::Translate, "translate")
                }
            }
            _ => (Kind::Fix, "fix"),
        };
        return Some(Plan {
            kind,
            source: rest,
            target,
            instruction: None,
            result: None,
            position: Position::Leading,
            trigger: trigger.into(),
        });
    }

    detect_trailing(text, settings)
}

fn detect_trailing(text: &str, settings: &Settings) -> Option<Plan> {
    let trimmed = text.trim_end_matches(['.', '!', '?', ';', ' ', '\n', '\r']);
    let lower_all = trimmed.to_lowercase();
    // Explicit marker for a free-form instruction: "… — ассистент: …".
    // Checked before split_tail because the marker contains its own colon.
    if let Some((marker_pos, marker)) = ["ассистент:", "assistant:"]
        .iter()
        .filter_map(|marker| lower_all.rfind(marker).map(|pos| (pos, *marker)))
        .max_by_key(|(pos, _)| *pos)
    {
        let prefix =
            trimmed[..marker_pos].trim_end_matches([' ', '.', ',', '—', '–', ':', '\n', '\r']);
        let instruction = trimmed[marker_pos + marker.len()..].trim();
        if !prefix.is_empty() && !instruction.is_empty() {
            return Some(Plan {
                kind: Kind::Custom,
                source: prefix.to_string(),
                target: None,
                instruction: Some(instruction.to_string()),
                result: None,
                position: Position::Trailing,
                trigger: "assistant".into(),
            });
        }
    }

    let (prefix, suffix) = split_tail(trimmed)?;
    let prefix = prefix
        .trim()
        .trim_end_matches([' ', '.', ',', '—', '–', ':', ';', '!', '?', '\n', '\r']);
    if prefix.is_empty() {
        return None;
    }
    let lower = suffix.to_lowercase();

    let bilingual = [
        "оригинал",
        "двух язык",
        "bilingual",
        "both languages",
        "original",
        "расшифровк",
    ]
    .iter()
    .any(|needle| lower.contains(needle));
    let translate = lower.contains("переведи") || lower.contains("translate");
    if translate {
        let target = trailing_target(&lower, settings);
        let (kind, trigger) = if bilingual {
            (Kind::Bilingual, "bilingual")
        } else if lower.contains("последн") || lower.contains("last dictation") {
            (Kind::TranslateLast, "translate")
        } else {
            (Kind::Translate, "translate")
        };
        return Some(Plan {
            kind,
            source: if matches!(kind, Kind::TranslateLast) {
                String::new()
            } else {
                prefix.to_string()
            },
            target,
            instruction: None,
            result: None,
            position: Position::Trailing,
            trigger: trigger.into(),
        });
    }

    let (kind, trigger) = if lower.contains("конспект") || lower.contains("summar") {
        (Kind::Summary, "summary")
    } else if lower.contains("сократи") || lower.contains("shorten") {
        (Kind::Shorten, "shorten")
    } else if lower.contains("исправь") || lower.contains("fix") {
        (Kind::Fix, "fix")
    } else if lower.contains("письм") || lower.contains("letter") {
        (Kind::Letter, "letter")
    } else {
        return None;
    };
    Some(Plan {
        kind,
        source: prefix.to_string(),
        target: None,
        instruction: None,
        result: None,
        position: Position::Trailing,
        trigger: trigger.into(),
    })
}

fn trailing_target(lower: &str, settings: &Settings) -> Option<String> {
    let (offset, marker_len) = if let Some(pos) = lower.find(" на ") {
        (pos, " на ".len())
    } else if let Some(pos) = lower.find(" to ") {
        (pos, " to ".len())
    } else if let Some(pos) = lower.find("на ") {
        (pos, "на ".len())
    } else {
        return settings.translate_to.clone().or_else(|| Some("en".into()));
    };
    let first = lower[offset + marker_len..]
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_matches(|c: char| !c.is_alphanumeric());
    crate::assistant::language_code(first)
        .map(str::to_string)
        .or_else(|| settings.translate_to.clone())
        .or_else(|| Some("en".into()))
}

/// Split `text` at the last clause boundary. `Some((prefix, suffix))` means
/// the suffix is a candidate trailing command; a plain sentence without a
/// punctuation boundary is never treated as one.
fn split_tail(text: &str) -> Option<(&str, &str)> {
    let mut cut = None;
    for (index, ch) in text.char_indices() {
        if matches!(ch, '.' | '!' | '?' | ';' | ':' | '\n' | '—' | '–') {
            cut = Some(index + ch.len_utf8());
        }
    }
    let start = cut?;
    let suffix = text[start..].trim();
    if suffix.is_empty() {
        return None;
    }
    Some((&text[..start], suffix))
}

#[cfg(test)]
mod tests {
    use super::{detect, Kind, Position, Readiness, Requirement};
    use crate::settings::Settings;

    fn cfg() -> Settings {
        Settings::default()
    }

    #[test]
    fn inline_calculation_is_detected() {
        let plan = detect("А теперь посчитаем: 2 + 3 + 5 + 9.", &cfg()).unwrap();
        assert_eq!(plan.kind, Kind::Calculate);
        assert_eq!(plan.position, Position::Inline);
        assert_eq!(
            plan.result.as_deref(),
            Some("А теперь посчитаем: 2 + 3 + 5 + 9 = 19.")
        );
        assert_eq!(plan.requirement(), Requirement::Master);
    }

    #[test]
    fn leading_commands_keep_the_existing_parser() {
        let plan = detect("переведи на немецкий привет", &cfg()).unwrap();
        assert_eq!(plan.kind, Kind::Translate);
        assert_eq!(plan.source, "привет");
        assert_eq!(plan.target.as_deref(), Some("de"));
        let plan = detect("сократи это длинный текст", &cfg()).unwrap();
        assert_eq!(plan.kind, Kind::Shorten);
        assert_eq!(plan.source, "длинный текст");
    }

    #[test]
    fn trailing_translation_needs_a_clause_boundary() {
        assert!(detect("я говорил и переведи на английский", &cfg()).is_none());
        let plan = detect("я говорил. Переведи на английский", &cfg()).unwrap();
        assert_eq!(plan.kind, Kind::Translate);
        assert_eq!(plan.source, "я говорил");
        assert_eq!(plan.target.as_deref(), Some("en"));
    }

    #[test]
    fn explicit_assistant_marker_is_a_custom_instruction() {
        let plan = detect(
            "готовый текст. Ассистент: сделай его короче и вежливее",
            &cfg(),
        )
        .unwrap();
        assert_eq!(plan.kind, Kind::Custom);
        assert_eq!(plan.source, "готовый текст");
        assert_eq!(
            plan.instruction.as_deref(),
            Some("сделай его короче и вежливее")
        );
    }

    #[test]
    fn bilingual_tail_is_recognized() {
        let plan = detect(
            "это готовый текст. Переведи на английский и покажи оригинал",
            &cfg(),
        )
        .unwrap();
        assert_eq!(plan.kind, Kind::Bilingual);
        assert_eq!(plan.source, "это готовый текст");
        assert_eq!(plan.target.as_deref(), Some("en"));
        assert_eq!(
            crate::ai_intent::bilingual_text("привет", "hello", "ru", "en"),
            "RU:
привет

EN:
hello"
        );
    }

    #[test]
    fn standalone_bilingual_request_uses_the_previous_transcript() {
        let plan = detect(
            "дай мне расшифровку этого на русском и переведи на английский",
            &cfg(),
        )
        .unwrap();
        assert_eq!(plan.kind, Kind::Bilingual);
        assert_eq!(plan.position, Position::Leading);
        assert!(plan.source.is_empty());
        assert_eq!(plan.target.as_deref(), Some("en"));
    }

    #[test]
    fn blocked_reasons_name_the_missing_capability() {
        let calc = detect("посчитай 2+2", &cfg()).unwrap();
        let off = Readiness {
            master: false,
            ..Default::default()
        };
        assert_eq!(super::blocked(&calc, &off).unwrap().reason, "master");
        let on = Readiness {
            master: true,
            commands: true,
            ..Default::default()
        };
        assert!(super::blocked(&calc, &on).is_none());
        let translate = detect("переведи на английский привет", &cfg()).unwrap();
        assert_eq!(
            super::blocked(&translate, &on).unwrap().reason,
            "translation"
        );
        let cloud = Readiness {
            master: true,
            commands: true,
            llm: true,
            translation: true,
            cloud_blocked: true,
            ..Default::default()
        };
        assert_eq!(
            super::blocked(&translate, &cloud).unwrap().reason,
            "cloud_consent"
        );
    }

    #[test]
    fn plain_text_has_no_intent() {
        assert!(detect("просто диктую обычный текст", &cfg()).is_none());
    }
}
