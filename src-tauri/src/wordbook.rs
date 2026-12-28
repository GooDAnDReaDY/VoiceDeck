//! Portable dictionary format (#358).
//!
//! Version 1 is a strict JSON document (`format: "voicedeck-dictionary"`,
//! `version: 1`) with terms (`term` + `soundsLike` aliases), `replacements`
//! (`heard` -> `write`, empty `write` deletes), plus the old dictionary bundle
//! assets (fillers, dismissed words, snippets, prompts). Limits, NFC
//! normalization and hidden-character checks reject bad files with a clear
//! reason instead of silently dropping data.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use unicode_normalization::UnicodeNormalization;

use crate::dictionary::{
    self, format_replacement_entry, format_term_entry, ParsedEntry, MAX_ALIAS_CHARS,
    MAX_ENTRY_CHARS, MAX_REPLACEMENT_HEARD_CHARS, MAX_REPLACEMENT_WRITE_CHARS, MAX_SOUNDS_LIKE,
    MAX_TERM_CHARS, SOUNDSLIKE_SEP,
};
use crate::settings::PostprocessPrompt;
use crate::snippets::Snippet;

pub const PORTABLE_FORMAT: &str = "voicedeck-dictionary";
pub const PORTABLE_VERSION: u32 = 1;
/// Maximum dictionary file size accepted by import (8 MiB).
pub const MAX_FILE_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_TERMS: usize = 500;
pub const MAX_REPLACEMENTS: usize = 1000;
const MAX_FILLERS: usize = 500;
const MAX_DISMISSED: usize = 2000;
const MAX_SNIPPETS: usize = 500;
const MAX_PROMPTS: usize = 200;
const MAX_SNIPPET_TRIGGER_CHARS: usize = 120;
const MAX_SNIPPET_REPLACEMENT_CHARS: usize = 4096;
const MAX_PROMPT_ID_CHARS: usize = 128;
const MAX_PROMPT_NAME_CHARS: usize = 200;
const MAX_PROMPT_TEXT_CHARS: usize = 8000;
const MAX_STORED_WORDS: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PortableDictionary {
    pub format: String,
    pub version: u32,
    #[serde(default)]
    pub terms: Vec<PortableTerm>,
    #[serde(default)]
    pub replacements: Vec<PortableReplacement>,
    #[serde(default)]
    pub fillers: Vec<String>,
    #[serde(default)]
    pub dismissed: Vec<String>,
    #[serde(default)]
    pub snippets: Vec<PortableSnippet>,
    #[serde(default)]
    pub prompts: Vec<PortablePrompt>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PortableTerm {
    pub term: String,
    #[serde(default)]
    pub sounds_like: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PortableReplacement {
    pub heard: String,
    #[serde(default)]
    pub write: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PortableSnippet {
    pub trigger: String,
    pub replacement: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PortablePrompt {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub prompt: String,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MergeWords {
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
}

#[derive(Deserialize, Default)]
struct LegacyDictionary {
    #[serde(default)]
    custom_words: Vec<String>,
    #[serde(default)]
    custom_filler_words: Vec<String>,
    #[serde(default)]
    dismissed_words: Vec<String>,
    #[serde(default)]
    snippets: Vec<Snippet>,
    #[serde(default)]
    postprocess_prompts: Vec<PostprocessPrompt>,
}

fn nfc(value: &str) -> String {
    value.nfc().collect()
}

/// Reject hidden/control characters that make a dictionary entry invisible
/// or ambiguous. Multi-line fields (snippets, prompts) keep `\n` and `\t`.
fn clean_text(label: &str, raw: &str, max_chars: usize, multiline: bool) -> Result<String, String> {
    let value = nfc(raw).trim().to_string();
    for c in value.chars() {
        let cp = c as u32;
        if multiline && matches!(c, '\n' | '\t') {
            continue;
        }
        let hidden = c.is_control()
            || matches!(
                cp,
                0x00AD
                    | 0x061C
                    | 0x180E
                    | 0x200B..=0x200F
                    | 0x202A..=0x202E
                    | 0x2060..=0x206F
                    | 0xFEFF
                    | 0xFE00..=0xFE0F
                    | 0xE0100..=0xE01EF
            );
        if hidden {
            return Err(format!("{label}: запрещённый скрытый символ U+{cp:04X}"));
        }
    }
    if value.chars().count() > max_chars {
        return Err(format!(
            "{label}: слишком длинное значение ({} символов, лимит {max_chars})",
            value.chars().count()
        ));
    }
    Ok(value)
}

fn validate(dict: &mut PortableDictionary) -> Result<(), String> {
    if dict.terms.len() > MAX_TERMS {
        return Err(format!(
            "terms: {} терминов, лимит {MAX_TERMS}",
            dict.terms.len()
        ));
    }
    if dict.replacements.len() > MAX_REPLACEMENTS {
        return Err(format!(
            "replacements: {} замен, лимит {MAX_REPLACEMENTS}",
            dict.replacements.len()
        ));
    }
    if dict.fillers.len() > MAX_FILLERS {
        return Err(format!(
            "fillers: {} слов, лимит {MAX_FILLERS}",
            dict.fillers.len()
        ));
    }
    if dict.dismissed.len() > MAX_DISMISSED {
        return Err(format!(
            "dismissed: {} слов, лимит {MAX_DISMISSED}",
            dict.dismissed.len()
        ));
    }
    if dict.snippets.len() > MAX_SNIPPETS {
        return Err(format!(
            "snippets: {} сниппетов, лимит {MAX_SNIPPETS}",
            dict.snippets.len()
        ));
    }
    if dict.prompts.len() > MAX_PROMPTS {
        return Err(format!(
            "prompts: {} промптов, лимит {MAX_PROMPTS}",
            dict.prompts.len()
        ));
    }

    let mut seen_terms: HashSet<String> = HashSet::new();
    for (i, item) in dict.terms.iter_mut().enumerate() {
        item.term = clean_text(
            &format!("terms[{i}].term"),
            &item.term,
            MAX_TERM_CHARS,
            false,
        )?;
        if item.term.is_empty() {
            return Err(format!("terms[{i}].term: пустой термин"));
        }
        if item.term.contains("=>") || item.term.contains(SOUNDSLIKE_SEP) {
            return Err(format!(
                "terms[{i}].term: термин не должен содержать «=>» или «{SOUNDSLIKE_SEP}»"
            ));
        }
        let lower = item.term.to_lowercase();
        if !seen_terms.insert(lower) {
            return Err(format!(
                "terms[{i}].term: термин «{}» повторяется",
                item.term
            ));
        }
        if item.sounds_like.len() > MAX_SOUNDS_LIKE {
            return Err(format!(
                "terms[{i}].soundsLike: вариантов {}, лимит {MAX_SOUNDS_LIKE}",
                item.sounds_like.len()
            ));
        }
        let mut seen_aliases: HashSet<String> = HashSet::new();
        for (j, alias) in item.sounds_like.iter_mut().enumerate() {
            *alias = clean_text(
                &format!("terms[{i}].soundsLike[{j}]"),
                alias,
                MAX_ALIAS_CHARS,
                false,
            )?;
            if alias.is_empty() {
                return Err(format!("terms[{i}].soundsLike[{j}]: пустой вариант"));
            }
            if alias.contains("=>") || alias.contains(SOUNDSLIKE_SEP) || alias.contains('|') {
                return Err(format!(
                    "terms[{i}].soundsLike[{j}]: недопустимый разделитель"
                ));
            }
            if !seen_aliases.insert(alias.to_lowercase()) {
                return Err(format!(
                    "terms[{i}].soundsLike[{j}]: вариант «{alias}» повторяется"
                ));
            }
        }
        let encoded = format_term_entry(&item.term, &item.sounds_like);
        if encoded.chars().count() > MAX_ENTRY_CHARS {
            return Err(format!(
                "terms[{i}]: запись словаря длиннее {MAX_ENTRY_CHARS} символов"
            ));
        }
    }

    let mut seen_heard: HashSet<String> = HashSet::new();
    for (i, item) in dict.replacements.iter_mut().enumerate() {
        item.heard = clean_text(
            &format!("replacements[{i}].heard"),
            &item.heard,
            MAX_REPLACEMENT_HEARD_CHARS,
            false,
        )?;
        if item.heard.is_empty() {
            return Err(format!("replacements[{i}].heard: пустая фраза"));
        }
        if item.heard.contains("=>") {
            return Err(format!(
                "replacements[{i}].heard: фраза не должна содержать «=>»"
            ));
        }
        if !seen_heard.insert(item.heard.to_lowercase()) {
            return Err(format!(
                "replacements[{i}].heard: фраза «{}» повторяется",
                item.heard
            ));
        }
        item.write = clean_text(
            &format!("replacements[{i}].write"),
            &item.write,
            MAX_REPLACEMENT_WRITE_CHARS,
            false,
        )?;
        if item.write.contains("=>") {
            return Err(format!(
                "replacements[{i}].write: замена не должна содержать «=>»"
            ));
        }
        let encoded = format_replacement_entry(&item.heard, &item.write);
        if encoded.chars().count() > MAX_ENTRY_CHARS {
            return Err(format!(
                "replacements[{i}]: запись словаря длиннее {MAX_ENTRY_CHARS} символов"
            ));
        }
    }

    for (i, item) in dict.fillers.iter_mut().enumerate() {
        *item = clean_text(&format!("fillers[{i}]"), item, MAX_TERM_CHARS, false)?;
        if item.is_empty() {
            return Err(format!("fillers[{i}]: пустое слово"));
        }
    }
    for (i, item) in dict.dismissed.iter_mut().enumerate() {
        *item = clean_text(&format!("dismissed[{i}]"), item, MAX_TERM_CHARS, false)?;
        if item.is_empty() {
            return Err(format!("dismissed[{i}]: пустое слово"));
        }
    }

    let mut seen_triggers: HashSet<String> = HashSet::new();
    for (i, item) in dict.snippets.iter_mut().enumerate() {
        item.trigger = clean_text(
            &format!("snippets[{i}].trigger"),
            &item.trigger,
            MAX_SNIPPET_TRIGGER_CHARS,
            false,
        )?;
        if item.trigger.is_empty() {
            return Err(format!("snippets[{i}].trigger: пустой триггер"));
        }
        if !seen_triggers.insert(item.trigger.to_lowercase()) {
            return Err(format!(
                "snippets[{i}].trigger: триггер «{}» повторяется",
                item.trigger
            ));
        }
        item.replacement = clean_text(
            &format!("snippets[{i}].replacement"),
            &item.replacement,
            MAX_SNIPPET_REPLACEMENT_CHARS,
            true,
        )?;
        if item.replacement.is_empty() {
            return Err(format!("snippets[{i}].replacement: пустая замена"));
        }
    }

    let mut seen_ids: HashSet<String> = HashSet::new();
    for (i, item) in dict.prompts.iter_mut().enumerate() {
        item.id = clean_text(
            &format!("prompts[{i}].id"),
            &item.id,
            MAX_PROMPT_ID_CHARS,
            false,
        )?;
        if item.id.is_empty() {
            return Err(format!("prompts[{i}].id: пустой идентификатор"));
        }
        if !seen_ids.insert(item.id.clone()) {
            return Err(format!(
                "prompts[{i}].id: идентификатор «{}» повторяется",
                item.id
            ));
        }
        item.name = clean_text(
            &format!("prompts[{i}].name"),
            &item.name,
            MAX_PROMPT_NAME_CHARS,
            false,
        )?;
        item.prompt = clean_text(
            &format!("prompts[{i}].prompt"),
            &item.prompt,
            MAX_PROMPT_TEXT_CHARS,
            true,
        )?;
        if item.prompt.is_empty() {
            return Err(format!("prompts[{i}].prompt: пустой промпт"));
        }
    }
    Ok(())
}

fn check_size(raw: &str) -> Result<(), String> {
    if raw.len() > MAX_FILE_BYTES {
        return Err(format!(
            "файл больше 8 МиБ ({} байт, лимит {MAX_FILE_BYTES})",
            raw.len()
        ));
    }
    Ok(())
}

fn json_error(error: serde_json::Error) -> String {
    format!(
        "некорректный JSON (строка {}, столбец {}): {error}",
        error.line(),
        error.column()
    )
}

/// Parse and validate a strict `.vdwords`-style portable dictionary file.
pub fn parse_portable(raw: &str) -> Result<PortableDictionary, String> {
    check_size(raw)?;
    let mut dict: PortableDictionary = serde_json::from_str(raw).map_err(json_error)?;
    if dict.format != PORTABLE_FORMAT {
        return Err(format!(
            "неподдерживаемый формат «{}»: ожидается {PORTABLE_FORMAT}",
            dict.format
        ));
    }
    if dict.version != PORTABLE_VERSION {
        return Err(format!(
            "неподдерживаемая версия {}: поддерживается {PORTABLE_VERSION}",
            dict.version
        ));
    }
    validate(&mut dict)?;
    Ok(dict)
}

fn legacy_to_portable(legacy: LegacyDictionary) -> Result<PortableDictionary, String> {
    let mut dict = PortableDictionary {
        format: PORTABLE_FORMAT.to_string(),
        version: PORTABLE_VERSION,
        terms: Vec::new(),
        replacements: Vec::new(),
        fillers: legacy
            .custom_filler_words
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .collect(),
        dismissed: legacy
            .dismissed_words
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .collect(),
        snippets: legacy
            .snippets
            .into_iter()
            .map(|s| PortableSnippet {
                trigger: s.trigger,
                replacement: s.replacement,
            })
            .collect(),
        prompts: legacy
            .postprocess_prompts
            .into_iter()
            .map(|p| PortablePrompt {
                id: p.id,
                name: p.name,
                prompt: p.prompt,
            })
            .collect(),
    };
    for entry in legacy.custom_words {
        match dictionary::parse_entry(&entry) {
            Some(ParsedEntry::Term { term, sounds_like }) => {
                if let Some(existing) = dict
                    .terms
                    .iter_mut()
                    .find(|t| t.term.eq_ignore_ascii_case(&term))
                {
                    for alias in sounds_like {
                        if existing.sounds_like.len() >= MAX_SOUNDS_LIKE {
                            break;
                        }
                        if alias.chars().count() <= MAX_ALIAS_CHARS
                            && !existing
                                .sounds_like
                                .iter()
                                .any(|a| a.eq_ignore_ascii_case(&alias))
                        {
                            existing.sounds_like.push(alias);
                        }
                    }
                } else {
                    dict.terms.push(PortableTerm { term, sounds_like });
                }
            }
            Some(ParsedEntry::Replacement { heard, write })
                if !dict
                    .replacements
                    .iter()
                    .any(|r| r.heard.eq_ignore_ascii_case(&heard)) =>
            {
                dict.replacements.push(PortableReplacement { heard, write });
            }
            Some(ParsedEntry::Replacement { .. }) => {}
            None => {}
        }
    }
    validate(&mut dict)?;
    Ok(dict)
}

/// Parse either the new portable format or a legacy `export_dict_bundle`
/// file (`app: "VoiceDeck"`, `custom_words`, ...).
pub fn parse_any(raw: &str) -> Result<PortableDictionary, String> {
    check_size(raw)?;
    let value: serde_json::Value = serde_json::from_str(raw).map_err(json_error)?;
    let Some(object) = value.as_object() else {
        return Err("это не файл словаря VoiceDeck".to_string());
    };
    if object.contains_key("format") {
        return parse_portable(raw);
    }
    let known = [
        "app",
        "custom_words",
        "custom_filler_words",
        "dismissed_words",
        "snippets",
        "postprocess_prompts",
    ];
    if !known.iter().any(|key| object.contains_key(*key)) {
        return Err("это не файл словаря VoiceDeck".to_string());
    }
    let legacy: LegacyDictionary =
        serde_json::from_value(value).map_err(|_| "это не файл словаря VoiceDeck".to_string())?;
    legacy_to_portable(legacy)
}

/// Validate and normalize a document built for export, so VoiceDeck never
/// writes a file its own strict importer would reject.
pub fn validate_document(mut dict: PortableDictionary) -> Result<PortableDictionary, String> {
    validate(&mut dict)?;
    Ok(dict)
}

/// Build an export document from the current settings fields.
pub fn from_settings_parts(
    custom_words: &[String],
    fillers: &[String],
    dismissed: &[String],
    snippets: &[Snippet],
    prompts: &[PostprocessPrompt],
) -> PortableDictionary {
    let mut dict = PortableDictionary {
        format: PORTABLE_FORMAT.to_string(),
        version: PORTABLE_VERSION,
        terms: Vec::new(),
        replacements: Vec::new(),
        fillers: fillers.to_vec(),
        dismissed: dismissed.to_vec(),
        snippets: snippets
            .iter()
            .map(|s| PortableSnippet {
                trigger: s.trigger.clone(),
                replacement: s.replacement.clone(),
            })
            .collect(),
        prompts: prompts
            .iter()
            .map(|p| PortablePrompt {
                id: p.id.clone(),
                name: p.name.clone(),
                prompt: p.prompt.clone(),
            })
            .collect(),
    };
    for entry in custom_words {
        match dictionary::parse_entry(entry) {
            Some(ParsedEntry::Term { term, sounds_like }) => {
                if let Some(existing) = dict
                    .terms
                    .iter_mut()
                    .find(|t| t.term.eq_ignore_ascii_case(&term))
                {
                    for alias in sounds_like {
                        if existing.sounds_like.len() >= MAX_SOUNDS_LIKE {
                            break;
                        }
                        if !existing
                            .sounds_like
                            .iter()
                            .any(|a| a.eq_ignore_ascii_case(&alias))
                        {
                            existing.sounds_like.push(alias);
                        }
                    }
                } else {
                    dict.terms.push(PortableTerm { term, sounds_like });
                }
            }
            Some(ParsedEntry::Replacement { heard, write })
                if !dict
                    .replacements
                    .iter()
                    .any(|r| r.heard.eq_ignore_ascii_case(&heard)) =>
            {
                dict.replacements.push(PortableReplacement { heard, write });
            }
            Some(ParsedEntry::Replacement { .. }) => {}
            None => {}
        }
    }
    dict
}

impl PortableDictionary {
    /// Encode terms and replacements into the settings `custom_words` list.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn to_custom_words(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(self.terms.len() + self.replacements.len());
        for term in &self.terms {
            out.push(format_term_entry(&term.term, &term.sounds_like));
        }
        for replacement in &self.replacements {
            out.push(format_replacement_entry(
                &replacement.heard,
                &replacement.write,
            ));
        }
        out
    }
}

/// Merge incoming dictionary terms/replacements into existing `custom_words`
/// without deleting anything. Existing rules win; an existing term only gains
/// missing `soundsLike` aliases.
pub fn merge_custom_words(current: &mut Vec<String>, incoming: &PortableDictionary) -> MergeWords {
    let mut result = MergeWords::default();
    for term in &incoming.terms {
        let existing_index = current.iter().position(|entry| {
            matches!(
                dictionary::parse_entry(entry),
                Some(ParsedEntry::Term { term: ref t, .. }) if t.eq_ignore_ascii_case(&term.term)
            )
        });
        if let Some(index) = existing_index {
            let Some(ParsedEntry::Term {
                term: existing_term,
                mut sounds_like,
            }) = dictionary::parse_entry(&current[index])
            else {
                unreachable!("matched a term entry above");
            };
            let before = sounds_like.len();
            for alias in &term.sounds_like {
                if sounds_like.len() >= MAX_SOUNDS_LIKE {
                    break;
                }
                if !sounds_like
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(alias))
                {
                    sounds_like.push(alias.clone());
                }
            }
            if sounds_like.len() != before {
                current[index] = format_term_entry(&existing_term, &sounds_like);
                result.updated += 1;
            } else {
                result.skipped += 1;
            }
            continue;
        }
        if current.len() >= MAX_STORED_WORDS {
            result.skipped += 1;
            continue;
        }
        current.push(format_term_entry(&term.term, &term.sounds_like));
        result.added += 1;
    }
    for replacement in &incoming.replacements {
        let exists = current.iter().any(|entry| {
            matches!(
                dictionary::parse_entry(entry),
                Some(ParsedEntry::Replacement { heard: ref h, .. })
                    if h.eq_ignore_ascii_case(&replacement.heard)
            )
        });
        if exists {
            result.skipped += 1;
            continue;
        }
        if current.len() >= MAX_STORED_WORDS {
            result.skipped += 1;
            continue;
        }
        current.push(format_replacement_entry(
            &replacement.heard,
            &replacement.write,
        ));
        result.added += 1;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dictionary::apply;

    fn valid() -> PortableDictionary {
        PortableDictionary {
            format: PORTABLE_FORMAT.to_string(),
            version: PORTABLE_VERSION,
            terms: vec![PortableTerm {
                term: "Docker".into(),
                sounds_like: vec!["докер".into(), "доккер".into()],
            }],
            replacements: vec![PortableReplacement {
                heard: "конфиг ямл".into(),
                write: "config.yaml".into(),
            }],
            fillers: vec!["э".into()],
            dismissed: vec!["слово".into()],
            snippets: vec![PortableSnippet {
                trigger: "подпись".into(),
                replacement: "С уважением,\n{{first_name}}".into(),
            }],
            prompts: vec![PortablePrompt {
                id: "p1".into(),
                name: "Письмо".into(),
                prompt: "Сделай письмо".into(),
            }],
        }
    }

    #[test]
    fn portable_roundtrip_and_strict_parse() {
        let dict = valid();
        let raw = serde_json::to_string_pretty(&dict).unwrap();
        let parsed = parse_portable(&raw).expect("valid portable file");
        assert_eq!(parsed, dict);
        assert_eq!(
            parsed.to_custom_words(),
            vec![
                "Docker <~ докер | доккер".to_string(),
                "конфиг ямл => config.yaml".to_string(),
            ]
        );
        let rebuilt = from_settings_parts(
            &parsed.to_custom_words(),
            &parsed.fillers,
            &parsed.dismissed,
            &[Snippet {
                trigger: "подпись".into(),
                replacement: "С уважением,\n{{first_name}}".into(),
            }],
            &[PostprocessPrompt {
                id: "p1".into(),
                name: "Письмо".into(),
                prompt: "Сделай письмо".into(),
            }],
        );
        assert_eq!(
            parse_portable(&serde_json::to_string(&rebuilt).unwrap()).unwrap(),
            dict
        );
    }

    #[test]
    fn nfc_normalizes_decomposed_input() {
        let raw = r#"{"format":"voicedeck-dictionary","version":1,"terms":[{"term":"и\u0306","soundsLike":[]}]}"#;
        let parsed = parse_portable(raw).expect("nfc input accepted");
        assert_eq!(parsed.terms[0].term, "й");
    }

    #[test]
    fn rejects_hidden_characters_with_reason() {
        let raw = "{\"format\":\"voicedeck-dictionary\",\"version\":1,\"terms\":[{\"term\":\"Doc\\u200bker\",\"soundsLike\":[]}]}";
        let err = parse_portable(raw).unwrap_err();
        assert!(err.contains("U+200B"), "{err}");
        assert!(err.contains("terms[0].term"), "{err}");
    }

    #[test]
    fn rejects_limits_unknown_fields_and_bad_header() {
        let mut dict = valid();
        dict.terms = (0..=MAX_TERMS)
            .map(|i| PortableTerm {
                term: format!("term{i}"),
                sounds_like: vec![],
            })
            .collect();
        let err = parse_portable(&serde_json::to_string(&dict).unwrap()).unwrap_err();
        assert!(err.contains("500"), "{err}");

        let mut dict = valid();
        dict.terms[0].sounds_like = (0..=MAX_SOUNDS_LIKE).map(|i| format!("alias{i}")).collect();
        let err = parse_portable(&serde_json::to_string(&dict).unwrap()).unwrap_err();
        assert!(err.contains("16"), "{err}");

        let mut dict = valid();
        dict.replacements = (0..=MAX_REPLACEMENTS)
            .map(|i| PortableReplacement {
                heard: format!("heard{i}"),
                write: "x".into(),
            })
            .collect();
        let err = parse_portable(&serde_json::to_string(&dict).unwrap()).unwrap_err();
        assert!(err.contains("1000"), "{err}");

        let raw = r#"{"format":"voicedeck-dictionary","version":1,"extra":true}"#;
        let err = parse_portable(raw).unwrap_err();
        assert!(err.contains("extra") || err.contains("unknown"), "{err}");

        let mut dict = valid();
        dict.format = "other".into();
        let err = parse_portable(&serde_json::to_string(&dict).unwrap()).unwrap_err();
        assert!(err.contains("формат"), "{err}");

        let mut dict = valid();
        dict.version = 2;
        let err = parse_portable(&serde_json::to_string(&dict).unwrap()).unwrap_err();
        assert!(err.contains("версия"), "{err}");

        let huge = " ".repeat(MAX_FILE_BYTES + 1);
        let err = parse_portable(&huge).unwrap_err();
        assert!(err.contains("8 МиБ"), "{err}");
    }

    #[test]
    fn rejects_duplicate_terms_aliases_and_replacements() {
        let mut dict = valid();
        dict.terms.push(PortableTerm {
            term: "docker".into(),
            sounds_like: vec![],
        });
        assert!(parse_portable(&serde_json::to_string(&dict).unwrap())
            .unwrap_err()
            .contains("повторяется"));

        let mut dict = valid();
        dict.terms[0].sounds_like.push("ДОКЕР".into());
        assert!(parse_portable(&serde_json::to_string(&dict).unwrap())
            .unwrap_err()
            .contains("повторяется"));

        let mut dict = valid();
        dict.replacements.push(PortableReplacement {
            heard: "КОНФИГ ЯМЛ".into(),
            write: "x".into(),
        });
        assert!(parse_portable(&serde_json::to_string(&dict).unwrap())
            .unwrap_err()
            .contains("повторяется"));
    }

    #[test]
    fn deletion_replacement_roundtrips() {
        let mut dict = valid();
        dict.replacements.push(PortableReplacement {
            heard: "мусор".into(),
            write: String::new(),
        });
        let raw = serde_json::to_string(&dict).unwrap();
        let parsed = parse_portable(&raw).unwrap();
        assert!(parsed
            .to_custom_words()
            .iter()
            .any(|entry| entry == "мусор =>"));
    }

    #[test]
    fn legacy_export_still_imports() {
        let legacy = r#"{
            "app": "VoiceDeck",
            "version": 1,
            "custom_words": ["Docker <~ докер", "конфиг => config.yaml"],
            "custom_filler_words": ["э"],
            "dismissed_words": [],
            "snippets": [],
            "postprocess_prompts": []
        }"#;
        let parsed = parse_any(legacy).expect("legacy export");
        assert_eq!(parsed.terms.len(), 1);
        assert_eq!(parsed.terms[0].sounds_like, vec!["докер"]);
        assert_eq!(parsed.replacements[0].write, "config.yaml");
        assert!(parse_any("{\"hello\":1}").is_err());
    }

    #[test]
    fn merge_keeps_existing_records_and_adds_missing_aliases() {
        let mut current = vec![
            "Docker <~ докер".to_string(),
            "мусор => старое".to_string(),
            "Мир".to_string(),
        ];
        let mutation = PortableDictionary {
            format: PORTABLE_FORMAT.into(),
            version: PORTABLE_VERSION,
            terms: vec![
                PortableTerm {
                    term: "DOCKER".into(),
                    sounds_like: vec!["докер".into(), "доккер".into()],
                },
                PortableTerm {
                    term: "Kubernetes".into(),
                    sounds_like: vec!["кубер".into()],
                },
            ],
            replacements: vec![
                PortableReplacement {
                    heard: "мусор".into(),
                    write: "новое".into(),
                },
                PortableReplacement {
                    heard: "шум".into(),
                    write: String::new(),
                },
            ],
            ..valid()
        };
        let outcome = merge_custom_words(&mut current, &mutation);
        assert_eq!(
            outcome,
            MergeWords {
                added: 2,
                updated: 1,
                skipped: 1
            }
        );
        assert!(current.contains(&"Docker <~ докер | доккер".to_string()));
        assert!(current.contains(&"мусор => старое".to_string()));
        assert!(current.contains(&"Мир".to_string()));
        assert!(current.contains(&"Kubernetes <~ кубер".to_string()));
        assert!(current.contains(&"шум =>".to_string()));
    }

    fn repo_file(relative: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join(relative);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }

    #[test]
    fn evaluation_fixtures_meet_recall_and_guard_targets() {
        #[derive(serde::Deserialize)]
        struct Fixture {
            #[allow(dead_code)]
            id: String,
            group: String,
            input: String,
            expected: String,
            #[serde(default)]
            terms: Vec<String>,
        }
        let dict_raw = repo_file("benchmarks/vocabulary/dictionary.json");
        let dict = parse_portable(&dict_raw).expect("fixture dictionary is valid");
        let words = dict.to_custom_words();
        let fixtures_raw = repo_file("benchmarks/vocabulary/fixtures.jsonl");
        let mut term_cases = 0usize;
        let mut term_recalled = 0usize;
        let mut guard_cases = 0usize;
        let mut guard_violations = 0usize;
        let mut total = 0usize;
        let mut exact = 0usize;
        for line in fixtures_raw.lines().filter(|l| !l.trim().is_empty()) {
            let fixture: Fixture = serde_json::from_str(line).expect("fixture line");
            let out = apply(&fixture.input, &words, 0.18).text;
            total += 1;
            if out == fixture.expected {
                exact += 1;
            }
            if fixture.group == "term" {
                term_cases += 1;
                if fixture.terms.iter().all(|term| out.contains(term)) {
                    term_recalled += 1;
                }
            }
            if fixture.group == "guard" {
                guard_cases += 1;
                if out != fixture.input {
                    guard_violations += 1;
                }
            }
        }
        assert!(term_cases >= 3, "need term fixtures");
        assert_eq!(term_recalled, term_cases, "all fixture terms recalled");
        assert!(guard_cases >= 2, "need guard fixtures");
        assert_eq!(guard_violations, 0, "guard words must stay untouched");
        assert_eq!(exact, total, "all fixtures exact");
    }
}
