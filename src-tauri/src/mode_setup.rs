//! Automatic readiness setup for the app's feature modes.
//!
//! A user who turns on Live captions, Meetings, dictation/streaming, file
//! transcription or translation should not have to hunt for prerequisite
//! settings first. Each mode start fills only missing/invalid prerequisites;
//! explicit user choices are kept.

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::settings::Settings;

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct ModeSetupResult {
    pub mode: String,
    pub applied: Vec<String>,
    pub model: Option<String>,
}

fn canonical_mode(mode: &str) -> Option<&'static str> {
    match mode.trim().to_ascii_lowercase().as_str() {
        "dictation" | "wizard" => Some("dictation"),
        "streaming" | "streaming_dictation" => Some("streaming"),
        "live_captions" | "live-captions" | "captions" => Some("live_captions"),
        "meeting" | "meetings" => Some("meeting"),
        "file_transcription" | "file" | "files" => Some("file_transcription"),
        "translation" | "translate" => Some("translation"),
        _ => None,
    }
}

fn needs_speech_model(mode: &str) -> bool {
    matches!(
        mode,
        "dictation" | "streaming" | "live_captions" | "meeting" | "file_transcription"
    )
}

fn valid_language(value: Option<&str>, allow_auto: bool) -> bool {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return false;
    };
    if value.eq_ignore_ascii_case("auto") {
        return allow_auto;
    }
    crate::live_captions::normalize_language_code(value).is_some()
}

/// Fill only missing or invalid prerequisite preferences for a mode. Returns
/// the names of changed fields so callers/tests can report what was enabled.
fn apply_preferences(settings: &mut Settings, mode: &str) -> Vec<&'static str> {
    let mut applied = Vec::new();
    match mode {
        "live_captions" => {
            if !matches!(
                settings.live_captions_source.as_deref(),
                Some("mic" | "system")
            ) {
                settings.live_captions_source = Some("mic".into());
                applied.push("live_captions_source");
            }
            if !valid_language(settings.live_captions_from.as_deref(), true) {
                settings.live_captions_from = Some("auto".into());
                applied.push("live_captions_from");
            }
            if !valid_language(settings.live_captions_to.as_deref(), false) {
                settings.live_captions_to = Some("ru".into());
                applied.push("live_captions_to");
            }
            if settings.live_captions_show_original.is_none() {
                settings.live_captions_show_original = Some(true);
                applied.push("live_captions_show_original");
            }
        }
        "meeting" => {
            if settings.meeting_auto_confirm.is_none() {
                settings.meeting_auto_confirm = Some(true);
                applied.push("meeting_auto_confirm");
            }
        }
        "dictation" | "streaming" => {
            if !matches!(settings.source.as_deref(), Some("mic" | "system")) {
                settings.source = Some("mic".into());
                applied.push("source");
            }
            if settings.dictation_language.is_none() {
                settings.dictation_language = Some("auto".into());
                applied.push("dictation_language");
            }
            if mode == "streaming" && settings.streaming_dictation != Some(true) {
                settings.streaming_dictation = Some(true);
                applied.push("streaming_dictation");
            }
        }
        "file_transcription" => {
            // Only fill a missing preference. An explicit `false` is the
            // user's Labs opt-out and must never be flipped by mode setup.
            if settings.file_transcription_enabled.is_none() {
                settings.file_transcription_enabled = Some(true);
                applied.push("file_transcription_enabled");
            }
        }
        "translation" => {
            if !valid_language(settings.translate_from.as_deref(), true) {
                settings.translate_from = Some("auto".into());
                applied.push("translate_from");
            }
            if !valid_language(settings.translate_to.as_deref(), false) {
                settings.translate_to = Some("en".into());
                applied.push("translate_to");
            }
        }
        _ => {}
    }
    applied
}

pub(crate) fn prepare(app: &AppHandle, requested: &str) -> Result<ModeSetupResult, String> {
    let mode = canonical_mode(requested).ok_or_else(|| format!("unknown mode: {requested}"))?;
    let before = crate::settings::load(app);
    let prefer_streaming =
        mode == "streaming" || (mode == "dictation" && before.streaming_dictation.unwrap_or(false));
    let language = before
        .dictation_language
        .clone()
        .or_else(|| before.model_language.clone())
        .filter(|value| valid_language(Some(value.as_str()), false));
    let mut applied: Vec<String> = Vec::new();
    let mut model = None;
    if needs_speech_model(mode) {
        let path =
            crate::models::ensure_model_selected(app, prefer_streaming, language.as_deref())?;
        if before.active_model.as_deref() != Some(path.as_str()) {
            applied.push("active_model".into());
        }
        model = Some(path);
    }
    let mut preview = before.clone();
    if !apply_preferences(&mut preview, mode).is_empty() {
        let mut pref_changes = Vec::new();
        crate::settings::update(app, |settings| {
            pref_changes = apply_preferences(settings, mode);
        })?;
        applied.extend(pref_changes.into_iter().map(str::to_string));
    }
    if !applied.is_empty() {
        log::info!(
            "mode setup: {} enabled {} setting(s): {}",
            mode,
            applied.len(),
            applied.join(", ")
        );
        let _ = app.emit("settings-changed", ());
    }
    Ok(ModeSetupResult {
        mode: mode.into(),
        applied,
        model,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_captions_fills_missing_prerequisites_only() {
        let mut settings = Settings::default();
        let applied = apply_preferences(&mut settings, "live_captions");
        assert_eq!(settings.live_captions_source.as_deref(), Some("mic"));
        assert_eq!(settings.live_captions_from.as_deref(), Some("auto"));
        assert_eq!(settings.live_captions_to.as_deref(), Some("ru"));
        assert_eq!(settings.live_captions_show_original, Some(true));
        assert!(applied.contains(&"live_captions_source"));
        assert!(applied.contains(&"live_captions_from"));

        let mut explicit = Settings {
            live_captions_source: Some("system".into()),
            live_captions_from: Some("en".into()),
            live_captions_to: Some("de".into()),
            live_captions_show_original: Some(false),
            ..Default::default()
        };
        let applied = apply_preferences(&mut explicit, "live_captions");
        assert!(applied.is_empty(), "explicit choices must be preserved");
        assert_eq!(explicit.live_captions_source.as_deref(), Some("system"));
        assert_eq!(explicit.live_captions_from.as_deref(), Some("en"));
        assert_eq!(explicit.live_captions_to.as_deref(), Some("de"));
        assert_eq!(explicit.live_captions_show_original, Some(false));
    }

    #[test]
    fn each_mode_enables_its_own_required_switches() {
        let mut dictation = Settings::default();
        apply_preferences(&mut dictation, "dictation");
        assert_eq!(dictation.source.as_deref(), Some("mic"));
        assert_eq!(dictation.dictation_language.as_deref(), Some("auto"));

        let mut streaming = Settings::default();
        apply_preferences(&mut streaming, "streaming");
        assert_eq!(streaming.streaming_dictation, Some(true));

        let mut files = Settings::default();
        apply_preferences(&mut files, "file_transcription");
        assert_eq!(files.file_transcription_enabled, Some(true));

        let mut disabled = Settings {
            file_transcription_enabled: Some(false),
            ..Default::default()
        };
        assert!(apply_preferences(&mut disabled, "file_transcription").is_empty());
        assert_eq!(disabled.file_transcription_enabled, Some(false));

        let mut translation = Settings::default();
        apply_preferences(&mut translation, "translation");
        assert_eq!(translation.translate_from.as_deref(), Some("auto"));
        assert_eq!(translation.translate_to.as_deref(), Some("en"));
    }
}
