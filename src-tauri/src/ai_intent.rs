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

fn model_label(settings: &Settings) -> String {
    let provider = settings
        .postprocess_provider
        .clone()
        .unwrap_or_else(|| "custom".into());
    let local = provider == "voicedeck-local"
        || crate::postprocess::provider_needs_local(settings)
        || crate::local_llm::is_live_endpoint(settings);
    if local {
        settings
            .local_llm_model
            .clone()
            .or_else(|| settings.postprocess_model.clone())
            .unwrap_or_default()
    } else {
        settings
            .postprocess_model
            .clone()
            .filter(|model| !model.trim().is_empty())
            .unwrap_or_else(|| crate::postprocess::preset(&provider).model.to_string())
    }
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
        model: model_label(settings),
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
    let local = provider == "voicedeck-local"
        || crate::postprocess::provider_needs_local(settings)
        || crate::local_llm::is_live_endpoint(settings);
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
/// The speaker says the translation is not wanted. Matching on the loose
/// "перев-/translate" stem would otherwise turn such a sentence into an
/// order (#449).
fn refuses_translation(lower: &str) -> bool {
    [
        "не перев",
        "не надо",
        "не нужно",
        "не нужен",
        "не нужна",
        "не необход",
        "перевод не",
        "переводить не",
        "переведи не",
        "no translation",
        "not translate",
        "don't translate",
        "do not translate",
        "without translat",
        "no need",
        "no thanks",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// Whether a detected leading command is really a refusal: "переведи не
/// надо". Only the start of the rest counts, because the text to translate
/// may itself talk about translations (#449).
pub fn is_refusal(action: &str, rest: &str) -> bool {
    if !matches!(action, "translate" | "translate_last") {
        return false;
    }
    let head = rest
        .to_lowercase()
        .split_whitespace()
        .take(2)
        .collect::<Vec<_>>()
        .join(" ");
    refuses_translation(&head)
}

fn leading_bilingual(text: &str, settings: &Settings) -> Option<Plan> {
    let lower = text.trim().to_lowercase();
    let translate = lower.contains("перев") || lower.contains("translate");
    if refuses_translation(&lower) {
        return None;
    }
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
    let starts_translate = lower.starts_with("переведи") || lower.starts_with("translate");
    let starts_request = ["дай мне", "покажи", "сделай", "give me", "show"]
        .iter()
        .any(|prefix| lower.starts_with(prefix));
    let explicit_bilingual = [
        "и покажи",
        "покажи оригинал",
        "both languages",
        "двух язык",
        "bilingual",
        "и переведи",
        "original and",
        "оригинал и",
        "расшифровк",
    ]
    .iter()
    .any(|needle| lower.contains(needle));
    if !translate || !two_languages || !(starts_request || (starts_translate && explicit_bilingual))
    {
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
        // "переведи не надо" and "переведи, не нужен перевод" are refusals,
        // not orders (#449).
        let refused = is_refusal(&action, &rest);
        if !refused {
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
    }

    detect_trailing(text, settings)
}

fn strip_command_lead(mut text: &str) -> &str {
    loop {
        let next = text.trim_start_matches(|c: char| {
            c.is_whitespace() || matches!(c, ',' | ':' | ';' | '—' | '–')
        });
        let mut stripped = false;
        for prefix in [
            "и ",
            "а ",
            "но ",
            "and ",
            "then ",
            "please ",
            "пожалуйста ",
            "теперь ",
            "now ",
        ] {
            if let Some(rest) = next.strip_prefix(prefix) {
                text = rest;
                stripped = true;
                break;
            }
        }
        if !stripped {
            return next;
        }
    }
}

fn starts_command(text: &str, command: &str) -> bool {
    text.strip_prefix(command)
        .map(|rest| {
            rest.chars()
                .next()
                .map(|c| !c.is_alphanumeric())
                .unwrap_or(true)
        })
        .unwrap_or(false)
}

/// A trailing bare noun is an order only when just a separator or a short
/// politeness word follows it: "…, конспект" or "…, конспект: …" asks for a
/// summary, "… Конспект готов" only states that one exists (#449).
fn trailing_bare_noun_is_order(after: &str) -> bool {
    let after = after.trim_start();
    let after = after.trim_start_matches([',', ':', '-', '—', '–']);
    let after = after.trim_start();
    if after.is_empty() || after.starts_with([':', '-', '—', '–']) {
        return true;
    }
    let after = after.to_lowercase();
    ["пожалуйста", "please", "делай", "сделай", "do it"]
        .iter()
        .any(|word| after.starts_with(word))
}

fn detect_trailing(text: &str, settings: &Settings) -> Option<Plan> {
    let trimmed = text.trim_end_matches(['.', '!', '?', ';', ' ', '\n', '\r']);
    // Explicit marker for a free-form instruction: "… — ассистент: …".
    // Checked before split_tail because the marker contains its own colon.
    if let Some((marker_pos, marker_end, _marker)) = ["ассистент:", "assistant:"]
        .iter()
        .filter_map(|marker| {
            crate::text_case::rfind_ci(trimmed, marker).map(|(start, end)| (start, end, *marker))
        })
        .max_by_key(|(start, _, _)| *start)
    {
        let prefix =
            trimmed[..marker_pos].trim_end_matches([' ', '.', ',', '—', '–', ':', '\n', '\r']);
        let instruction = trimmed[marker_end..].trim();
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
    let tail = strip_command_lead(&lower);

    let bilingual = [
        "оригинал",
        "двух язык",
        "bilingual",
        "both languages",
        "original",
        "расшифровк",
    ]
    .iter()
    .any(|needle| tail.contains(needle));
    let starts_translate = starts_command(tail, "переведи") || starts_command(tail, "translate");
    let starts_show = starts_command(tail, "покажи")
        || starts_command(tail, "show")
        || starts_command(tail, "дай")
        || starts_command(tail, "give");
    let translate = (starts_translate
        || (starts_show && (tail.contains("переведи") || tail.contains("translate"))))
        && !refuses_translation(tail);
    if translate {
        let target = trailing_target(tail, settings);
        let (kind, trigger) = if bilingual {
            (Kind::Bilingual, "bilingual")
        } else if tail.contains("последн") || tail.contains("last dictation") {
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

    let bare_summary = tail.strip_prefix("конспект").is_some_and(|after| {
        starts_command(tail, "конспект") && trailing_bare_noun_is_order(after)
    });
    let (kind, trigger) = if starts_command(tail, "сделай конспект")
        || bare_summary
        || starts_command(tail, "summarize")
    {
        (Kind::Summary, "summary")
    } else if starts_command(tail, "сократи")
        || starts_command(tail, "shorten")
        || starts_command(tail, "make it shorter")
    {
        (Kind::Shorten, "shorten")
    } else if starts_command(tail, "исправь") || starts_command(tail, "fix") {
        (Kind::Fix, "fix")
    } else if starts_command(tail, "перепиши как письмо")
        || starts_command(tail, "напиши письмом")
        || starts_command(tail, "напиши письмо")
        || starts_command(tail, "rewrite as a letter")
        || starts_command(tail, "write as an email")
    {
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
    let (offset, marker_len) = if let Some(pos) = lower.rfind(" на ") {
        (pos, " на ".len())
    } else if let Some(pos) = lower.rfind(" to ") {
        (pos, " to ".len())
    } else if let Some(pos) = lower.rfind("на ") {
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
    fn ordinary_sentences_after_a_clause_are_not_commands() {
        assert!(detect("Я проверил файл. The suffix is wrong.", &cfg()).is_none());
        assert!(detect("Вот числа. The summary is below.", &cfg()).is_none());
        assert!(detect("Это черновик. It is a newsletter.", &cfg()).is_none());
        let plan = detect("Это черновик. Переведи на немецкий", &cfg()).unwrap();
        assert_eq!(plan.kind, Kind::Translate);
    }

    #[test]
    fn everyday_phrases_do_not_become_orders() {
        // Statements about a summary or a translation are dictation (#449).
        for text in [
            "Конспект готов",
            "Я всё записал. Конспект готов",
            "Перевод не нужен",
            "покажи оригинал, перевод не нужен",
            "Вот числа. Перевод не нужен.",
            "переведи не надо, оставь как есть",
            "посчитай 10-15 минут",
        ] {
            assert!(detect(text, &cfg()).is_none(), "{text}");
        }
        // Real orders still work.
        assert!(detect("сделай конспект этого текста", &cfg()).is_some());
        let plan = detect("Я всё записал. Конспект", &cfg()).expect("bare order");
        assert_eq!(plan.kind, Kind::Summary);
        // A full sentence after the noun is a statement, not an order.
        assert!(detect("Я всё записал. Конспект вышел длинным", &cfg()).is_none());
        assert!(detect("Вот текст. Переведи на английский", &cfg()).is_some());
        assert!(detect("посчитай 2 + 2", &cfg()).is_some());
    }

    #[test]
    fn leading_bilingual_keeps_inline_source_and_uses_the_last_target() {
        let mut settings = cfg();
        settings.translate_to = Some("de".into());
        let plan = detect(
            "дай мне расшифровку на русском и переведи на английский",
            &settings,
        )
        .unwrap();
        assert_eq!(plan.kind, Kind::Bilingual);
        assert_eq!(plan.target.as_deref(), Some("en"));

        let plan = detect("переведи на английский оригинал текста", &settings).unwrap();
        assert_eq!(plan.kind, Kind::Translate);
        assert_eq!(plan.source, "оригинал текста");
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
    fn the_status_model_comes_from_the_configured_provider() {
        let mut settings = cfg();
        settings.postprocess_provider = Some("openai".into());
        settings.postprocess_model = Some("gpt-4o-mini".into());
        settings.local_llm_model = Some("local.gguf".into());
        assert_eq!(super::model_label(&settings), "gpt-4o-mini");

        settings.postprocess_provider = Some("voicedeck-local".into());
        assert_eq!(super::model_label(&settings), "local.gguf");
    }

    #[test]
    fn unicode_case_expansion_does_not_shift_the_assistant_marker() {
        let plan = detect("İİİİ ассистент: сократи это", &cfg()).expect("custom intent");
        assert_eq!(plan.kind, Kind::Custom);
        assert_eq!(plan.source, "İİİİ");
        assert_eq!(plan.instruction.as_deref(), Some("сократи это"));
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
