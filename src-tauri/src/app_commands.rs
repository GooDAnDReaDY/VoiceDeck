//! Small app-level commands: autostart toggle, theme, audio, output, writing,
//! snippets, postprocess and diagnostics preferences.

use serde::Serialize;
use tauri::Emitter;
use tauri::Manager;

#[derive(Serialize, Clone)]
pub struct AudioPrefs {
    pub mic_device: Option<String>,
    pub mic_priority: Vec<String>,
    pub channel: Option<String>,
    pub source: Option<String>,
    pub input_gain: f32,
    /// Auto-tune the input gain after each dictation.
    pub input_gain_auto: bool,
    pub vad_sensitivity: String,
    pub audio_feedback: bool,
    pub audio_feedback_volume: u8,
    pub audio_feedback_theme: String,
    pub always_on_microphone: bool,
    pub mute_while_recording: bool,
    pub private_apps: Vec<String>,
    pub duck_volume: u8,
    pub hold_space_mute: bool,
    pub pause_media_while_recording: bool,
    pub output_device: Option<String>,
    pub extra_recording_buffer_ms: u32,
    /// Audio kept from before the hotkey press, ms (0..=3000, default 500).
    pub pre_roll_ms: u32,
    /// Silence auto-stop timeout in ms (0 = off); returned so the UI
    /// round-trips the stored value instead of the default.
    pub auto_stop_silence_ms: u32,
    pub vad_enabled: bool,
    pub vad_backend: String,
    pub model_unload_timeout_secs: u64,
    /// Never unload the speech model after idle time. Unset follows the
    /// machine's RAM.
    pub model_keep_loaded: bool,
    /// Preload the active model in the background at startup (#482).
    pub preload_model: bool,
    pub overlay_enabled: bool,
}

#[tauri::command]
pub fn get_audio_prefs(app: tauri::AppHandle) -> AudioPrefs {
    let s = crate::settings::load(&app);
    let pre_roll_ms = s.pre_roll_ms_value();
    let preload_model = s.preload_model_enabled();
    AudioPrefs {
        mic_device: s.mic_device,
        mic_priority: s.mic_priority.unwrap_or_default(),
        channel: s.channel,
        source: s.source,
        input_gain: s.input_gain.unwrap_or(1.0),
        input_gain_auto: s.input_gain_auto.unwrap_or(true),
        vad_sensitivity: s.vad_sensitivity.unwrap_or_else(|| "normal".into()),
        audio_feedback: s.audio_feedback.unwrap_or(false),
        audio_feedback_volume: s.audio_feedback_volume.unwrap_or(60).min(100),
        audio_feedback_theme: s.audio_feedback_theme.unwrap_or_else(|| "soft".into()),
        always_on_microphone: s.always_on_microphone.unwrap_or(false),
        mute_while_recording: s.mute_while_recording.unwrap_or(false),
        private_apps: s.private_apps.clone().unwrap_or_default(),
        duck_volume: s.duck_volume.unwrap_or(100).min(100),
        hold_space_mute: s.hold_space_mute.unwrap_or(true),
        pause_media_while_recording: s.pause_media_while_recording.unwrap_or(false),
        output_device: s.output_device,
        extra_recording_buffer_ms: s.extra_recording_buffer_ms.unwrap_or(0).min(2000),
        pre_roll_ms,
        auto_stop_silence_ms: s.auto_stop_silence_ms.unwrap_or(5_000),
        vad_enabled: s.vad_enabled.unwrap_or(true),
        vad_backend: s.vad_backend.unwrap_or_else(|| "auto".into()),
        model_unload_timeout_secs: s.model_unload_timeout_secs.unwrap_or(300).clamp(30, 3600),
        model_keep_loaded: s
            .model_keep_loaded
            .unwrap_or_else(keep_model_loaded_default),
        preload_model,
        overlay_enabled: s.overlay_enabled.unwrap_or(true),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub fn set_audio_prefs(
    app: tauri::AppHandle,
    mic_device: Option<String>,
    mic_priority: Option<Vec<String>>,
    channel: Option<String>,
    source: Option<String>,
    input_gain: Option<f32>,
    input_gain_auto: Option<bool>,
    vad_sensitivity: Option<String>,
    audio_feedback: Option<bool>,
    audio_feedback_volume: Option<u8>,
    audio_feedback_theme: Option<String>,
    always_on_microphone: Option<bool>,
    mute_while_recording: Option<bool>,
    private_apps: Option<Vec<String>>,
    duck_volume: Option<u8>,
    hold_space_mute: Option<bool>,
    pause_media_while_recording: Option<bool>,
    output_device: Option<String>,
    extra_recording_buffer_ms: Option<u32>,
    pre_roll_ms: Option<u32>,
    auto_stop_silence_ms: Option<u32>,
    vad_enabled: Option<bool>,
    vad_backend: Option<String>,
    model_unload_timeout_secs: Option<u64>,
    model_keep_loaded: Option<bool>,
    preload_model: Option<bool>,
    overlay_enabled: Option<bool>,
) -> Result<(), String> {
    crate::settings::update(&app, |s| {
        s.mic_device = mic_device;
        if let Some(v) = mic_priority {
            let list = crate::settings::normalize_mic_priority(v);
            s.mic_priority = (!list.is_empty()).then_some(list);
        }
        s.channel = channel;
        s.source = source;
        if let Some(v) = input_gain {
            s.input_gain = Some(v.clamp(0.1, 8.0));
        }
        if let Some(v) = input_gain_auto {
            s.input_gain_auto = Some(v);
        }
        if let Some(v) = vad_sensitivity {
            s.vad_sensitivity = Some(v);
        }
        if let Some(v) = audio_feedback {
            s.audio_feedback = Some(v);
        }
        if let Some(v) = audio_feedback_volume {
            s.audio_feedback_volume = Some(v.min(100));
        }
        if let Some(v) = audio_feedback_theme {
            s.audio_feedback_theme = Some(if v == "system" { v } else { "soft".into() });
        }
        if let Some(v) = always_on_microphone {
            s.always_on_microphone = Some(v);
        }
        if let Some(v) = mute_while_recording {
            s.mute_while_recording = Some(v);
        }
        if let Some(v) = private_apps {
            let list = crate::settings::normalize_private_apps(v);
            s.private_apps = (!list.is_empty()).then_some(list);
        }
        if let Some(v) = duck_volume {
            s.duck_volume = Some(v.min(100));
        }
        if let Some(v) = hold_space_mute {
            s.hold_space_mute = Some(v);
            crate::audio_manager::HOLD_SPACE_MUTE.store(v, std::sync::atomic::Ordering::Relaxed);
        }
        if let Some(v) = pause_media_while_recording {
            s.pause_media_while_recording = Some(v);
        }
        s.output_device = output_device.filter(|v| !v.trim().is_empty());
        if let Some(v) = extra_recording_buffer_ms {
            s.extra_recording_buffer_ms = Some(v.min(2000));
        }
        if let Some(v) = pre_roll_ms {
            s.pre_roll_ms = Some(v.min(3_000));
        }
        if let Some(v) = auto_stop_silence_ms {
            s.auto_stop_silence_ms = Some(v.min(30_000));
        }
        if let Some(v) = vad_enabled {
            s.vad_enabled = Some(v);
        }
        if let Some(v) = vad_backend {
            s.vad_backend = Some(v);
        }
        if let Some(v) = model_unload_timeout_secs {
            s.model_unload_timeout_secs = Some(v.clamp(30, 3600));
        }
        if let Some(v) = model_keep_loaded {
            s.model_keep_loaded = Some(v);
        }
        if let Some(v) = preload_model {
            s.preload_model = Some(v);
        }
        if let Some(v) = overlay_enabled {
            s.overlay_enabled = Some(v);
        }
    })?;
    let _ = app.emit("settings-changed", ());
    Ok(())
}

#[tauri::command]
pub async fn export_settings_bundle(
    app: tauri::AppHandle,
    window: tauri::Window,
    path: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let settings = crate::settings::load(&app);
    crate::settings::export_bundle(&settings, std::path::Path::new(&path))
}

#[tauri::command]
pub async fn import_settings_bundle(
    app: tauri::AppHandle,
    window: tauri::Window,
    path: String,
) -> Result<crate::settings::BundleImport, String> {
    crate::require_studio(&window)?;
    let before = crate::settings::load(&app);
    let result = crate::settings::import_bundle(&app, std::path::Path::new(&path))?;
    let skipped_live = apply_live_settings(&app, &before);
    let _ = app.emit("settings-changed", ());
    Ok(crate::settings::BundleImport {
        applied: result.applied,
        skipped: result.skipped,
        needs_restart: !skipped_live.is_empty(),
        restart_reason: skipped_live,
    })
}

/// Live side effects a settings command performs at save time; the import
/// replays them for every group that actually changed. Returns the names of
/// imported settings that cannot take effect until the app restarts.
fn apply_live_settings(app: &tauri::AppHandle, before: &crate::settings::Settings) -> Vec<String> {
    let after = crate::settings::load(app);
    let mut restart: Vec<String> = Vec::new();

    // App behaviour: log level, tray icon, status file.
    if before.log_level != after.log_level {
        apply_log_level(after.log_level.as_deref().unwrap_or("info"));
    }
    if before.show_tray_icon != after.show_tray_icon {
        crate::tray::apply_visibility(app);
    }
    if before.status_file != after.status_file {
        let previous = before
            .status_file
            .clone()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "auto".into());
        if previous != after.status_file.as_deref().unwrap_or("auto") {
            crate::status_file::retire(app, &previous);
        }
        crate::status_file::refresh(app);
    }

    // Appearance: theme and interface language reach the windows live.
    if before.theme != after.theme {
        crate::apply_titlebar_theme(app, after.theme.as_deref() != Some("light"));
        let _ = app.emit("theme-changed", after.theme.as_deref().unwrap_or("dark"));
    }
    if before.ui_language != after.ui_language {
        let effective = after
            .ui_language
            .and_then(|code| normalize_ui_language(&code))
            .unwrap_or_else(|| "auto".into());
        let _ = app.emit("ui-language-changed", &effective);
        crate::tray::refresh_menu(app);
    }

    // Hotkeys live in their own file and are not part of a settings bundle,
    // so no re-registration is needed here.
    // The Windows keyboard hook reads the hold-space flag from a live
    // atomic; a save updates it at once, so the import must too.
    if before.hold_space_mute != after.hold_space_mute {
        crate::audio_manager::HOLD_SPACE_MUTE.store(
            after.hold_space_mute.unwrap_or(true),
            std::sync::atomic::Ordering::Relaxed,
        );
    }
    // Autostart is registered with the OS, outside the bundle; the import
    // applies it right away. If the OS refuses, only a restart will do it.
    if before.autostart != after.autostart {
        if let Err(e) = crate::autostart::set(app, after.autostart.unwrap_or(false)) {
            log::warn!("settings import: autostart not applied ({e}); restart to apply it");
            restart.push("autostart".into());
        }
    }
    restart
}

#[derive(Serialize, Clone)]
pub struct AppBehaviorPrefs {
    pub show_tray_icon: bool,
    pub start_hidden: bool,
    pub log_level: String,
    pub status_file: String,
    pub experimental_enabled: bool,
    pub file_transcription_enabled: bool,
    pub file_save_txt: bool,
    pub file_copy_text: bool,
    pub diarize_files: bool,
    pub lazy_stream_close: bool,
    pub stream_preview: bool,
    pub update_checks_enabled: bool,
    pub show_whats_new_on_update: bool,
    pub crash_report_log_tail: bool,
    pub download_limit_kbps: u32,
}

/// Effective log level from settings; startup and the settings command share
/// this mapping (#141).
pub(crate) fn apply_log_level(level: &str) {
    let filter = match level {
        "debug" => log::LevelFilter::Debug,
        "warn" => log::LevelFilter::Warn,
        _ => log::LevelFilter::Info,
    };
    log::set_max_level(filter);
}

pub(crate) fn normalize_log_level(level: &str) -> &'static str {
    match level {
        "debug" => "debug",
        "warn" => "warn",
        _ => "info",
    }
}

pub(crate) fn toggle_postprocess_cli(app: &tauri::AppHandle) {
    let enabled = !crate::settings::load(app)
        .postprocess_enabled
        .unwrap_or(false);
    if let Err(e) = crate::settings::update(app, |s| {
        s.ai_processing_enabled = Some(enabled);
        s.postprocess_enabled = Some(enabled);
    }) {
        log::error!("could not save post-processing toggle: {e}");
        return;
    }
    let _ = app.emit("settings-changed", ());
    log::info!("post-processing toggled from CLI: {enabled}");
}

pub(crate) fn startup_log_level(app: &tauri::AppHandle) -> String {
    let level = crate::settings::load(app)
        .log_level
        .unwrap_or_else(|| "info".into());
    normalize_log_level(&level).to_string()
}

#[tauri::command]
pub fn get_app_behavior(app: tauri::AppHandle) -> AppBehaviorPrefs {
    let s = crate::settings::load(&app);
    let download_limit_kbps = s.download_limit_kbps_value();
    AppBehaviorPrefs {
        show_tray_icon: s.show_tray_icon.unwrap_or(true),
        start_hidden: s.start_hidden.unwrap_or(true),
        log_level: normalize_log_level(s.log_level.as_deref().unwrap_or("info")).to_string(),
        status_file: s.status_file.unwrap_or_else(|| "auto".into()),
        experimental_enabled: s.experimental_enabled.unwrap_or(false),
        file_transcription_enabled: s.file_transcription_enabled.unwrap_or(true),
        file_save_txt: s.file_save_txt.unwrap_or(true),
        file_copy_text: s.file_copy_text.unwrap_or(true),
        diarize_files: s.diarize_files.unwrap_or(false),
        lazy_stream_close: s.lazy_stream_close.unwrap_or(true),
        stream_preview: s.stream_preview.unwrap_or(false),
        update_checks_enabled: s.update_checks_enabled.unwrap_or(true),
        show_whats_new_on_update: s.show_whats_new_on_update.unwrap_or(true),
        crash_report_log_tail: s.crash_report_log_tail.unwrap_or(false),
        download_limit_kbps,
    }
}

#[allow(clippy::too_many_arguments)]
#[tauri::command(rename_all = "snake_case")]
pub fn set_app_behavior(
    app: tauri::AppHandle,
    window: tauri::Window,
    show_tray_icon: bool,
    start_hidden: bool,
    log_level: String,
    status_file: String,
    experimental_enabled: bool,
    file_transcription_enabled: bool,
    file_save_txt: bool,
    file_copy_text: bool,
    diarize_files: bool,
    lazy_stream_close: bool,
    stream_preview: bool,
    update_checks_enabled: bool,
    show_whats_new_on_update: bool,
    crash_report_log_tail: bool,
    download_limit_kbps: Option<u32>,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let level = normalize_log_level(&log_level).to_string();
    let status_file = {
        let value = status_file.trim();
        if value.is_empty() {
            "auto".to_string()
        } else {
            value.to_string()
        }
    };
    let previous = crate::settings::load(&app)
        .status_file
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "auto".into());
    if status_file != previous {
        crate::status_file::validate(&app, &status_file)?;
    }
    crate::settings::update(&app, |s| {
        s.show_tray_icon = Some(show_tray_icon);
        s.start_hidden = Some(start_hidden);
        s.log_level = Some(level.clone());
        s.status_file = Some(status_file.clone());
        s.experimental_enabled = Some(experimental_enabled);
        s.file_transcription_enabled = Some(file_transcription_enabled);
        s.file_save_txt = Some(file_save_txt);
        s.file_copy_text = Some(file_copy_text);
        s.diarize_files = Some(diarize_files);
        s.lazy_stream_close = Some(lazy_stream_close);
        s.stream_preview = Some(stream_preview);
        s.update_checks_enabled = Some(update_checks_enabled);
        s.show_whats_new_on_update = Some(show_whats_new_on_update);
        s.crash_report_log_tail = Some(crash_report_log_tail);
        if let Some(limit) = download_limit_kbps {
            s.download_limit_kbps = Some(crate::settings::normalize_download_limit(Some(limit)));
        }
    })?;
    apply_log_level(&level);
    crate::crash::set_log_tail_enabled(crash_report_log_tail);
    crate::tray::apply_visibility(&app);
    if status_file != previous {
        crate::status_file::retire(&app, &previous);
    }
    crate::status_file::refresh(&app);
    let _ = app.emit("settings-changed", ());
    Ok(())
}

#[tauri::command]
pub fn autostart_status(app: tauri::AppHandle) -> bool {
    crate::autostart::status(&app)
}

#[tauri::command]
pub fn autostart_set(
    app: tauri::AppHandle,
    window: tauri::Window,
    enable: bool,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    crate::autostart::set(&app, enable)?;
    crate::settings::update(&app, |s| s.autostart = Some(enable))?;
    let _ = app.emit("settings-changed", ());
    Ok(())
}

const DEFAULT_INSERTION_WHITELIST: &str = "edit, richedit20w, richedit50w";

fn insertion_whitelist_display(s: &crate::settings::Settings) -> String {
    match s.insertion_whitelist.as_ref() {
        Some(list) if !list.is_empty() => list.join(", "),
        _ => DEFAULT_INSERTION_WHITELIST.to_string(),
    }
}

/// Parse the comma/semicolon separated list from Studio; empty resets to the
/// default whitelist represented by None in settings (#569).
fn parse_insertion_whitelist(raw: &str) -> Option<Vec<String>> {
    let mut list: Vec<String> = raw
        .split([',', ';', '\n'])
        .map(|item| item.trim().to_ascii_lowercase())
        .filter(|item| !item.is_empty())
        .collect();
    list.sort();
    list.dedup();
    if list.is_empty() {
        None
    } else {
        Some(list)
    }
}

fn normalize_on_unverifiable(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "panel" => "panel".into(),
        "block" => "block".into(),
        _ => "clipboard".into(),
    }
}

#[derive(serde::Serialize, Clone)]
pub struct OutputPrefs {
    pub paste_method: String,
    pub paste_fallback_app: String,
    pub auto_submit: bool,
    pub auto_submit_key: String,
    pub translate_to_english: bool,
    pub translate_to: String,
    pub translate_from: String,
    pub translate_style: String,
    pub translate_selection_replace: bool,
    pub dictation_language: String,
    pub allow_remote_translate_fallback: bool,
    pub paste_delay_ms: u32,
    pub paste_delay_after_ms: u32,
    pub clipboard_handling: String,
    pub terminal_direct: bool,
    pub streaming_dictation: bool,
    pub copy_only: bool,
    pub insertion_whitelist: String,
    pub insertion_verify_after_write: bool,
    pub insertion_on_unverifiable: String,
}

#[tauri::command]
pub fn get_output_prefs(app: tauri::AppHandle) -> OutputPrefs {
    let s = crate::settings::load(&app);
    let translate_selection_replace = s.translate_selection_mode_choice() == "replace";
    let insertion_whitelist = insertion_whitelist_display(&s);
    let insertion_verify_after_write = s.insertion_verify_after_write.unwrap_or(true);
    let insertion_on_unverifiable = normalize_on_unverifiable(
        s.insertion_on_unverifiable
            .as_deref()
            .unwrap_or("clipboard"),
    );
    OutputPrefs {
        paste_method: s.paste_method.unwrap_or_else(|| "clipboard".into()),
        paste_fallback_app: s.paste_fallback_app.clone().unwrap_or_default(),
        auto_submit: s.auto_submit.unwrap_or(false),
        auto_submit_key: s.auto_submit_key.unwrap_or_else(|| "enter".into()),
        translate_to_english: s.translate_to_english.unwrap_or(false),
        translate_to: s.translate_to.unwrap_or_else(|| "en".into()),
        translate_from: s.translate_from.unwrap_or_else(|| "auto".into()),
        translate_style: s.translate_style.unwrap_or_else(|| "neutral".into()),
        translate_selection_replace,
        dictation_language: s.dictation_language.unwrap_or_else(|| "auto".into()),
        allow_remote_translate_fallback: s.allow_remote_translate_fallback.unwrap_or(false),
        paste_delay_ms: s.paste_delay_ms.unwrap_or(0),
        paste_delay_after_ms: s.paste_delay_after_ms.unwrap_or(800).min(3_000),
        clipboard_handling: match s.clipboard_handling.as_deref() {
            Some("leave") => "leave".into(),
            _ => "restore".into(),
        },
        terminal_direct: s.terminal_direct.unwrap_or(true),
        streaming_dictation: s.streaming_dictation.unwrap_or(false),
        copy_only: s.copy_only.unwrap_or(false),
        insertion_whitelist,
        insertion_verify_after_write,
        insertion_on_unverifiable,
    }
}

/// The window whose label makes it Studio: only Studio may change the
/// sensitive output preferences (#654). Kept as a function so the rule itself
/// is under test, not only `studio_only` (#761).
fn window_is_studio(label: &str) -> bool {
    label == "studio"
}

/// An output preference only Studio may change. `None` means "leave it as
/// it is", so a flyout that echoes the current values changes nothing.
fn studio_only<T>(studio: bool, value: Option<T>) -> Option<T> {
    studio.then_some(value).flatten()
}

#[tauri::command(rename_all = "snake_case")]
pub fn set_output_prefs(
    app: tauri::AppHandle,
    window: tauri::Window,
    paste_method: String,
    auto_submit: bool,
    auto_submit_key: String,
    translate_to_english: Option<bool>,
    translate_to: Option<String>,
    translate_from: Option<String>,
    translate_style: Option<String>,
    translate_selection_replace: Option<bool>,
    dictation_language: Option<String>,
    allow_remote_translate_fallback: Option<bool>,
    paste_delay_ms: Option<u32>,
    paste_delay_after_ms: Option<u32>,
    clipboard_handling: Option<String>,
    terminal_direct: Option<bool>,
    streaming_dictation: Option<bool>,
    copy_only: Option<bool>,
    paste_fallback_app: Option<String>,
    insertion_whitelist: Option<String>,
    insertion_verify_after_write: Option<bool>,
    insertion_on_unverifiable: Option<String>,
) -> Result<(), String> {
    // The flyout switches translation from its own panel through the shared
    // UI hook, which always sends the whole preference set (#654). Output
    // preferences are plain settings, so both trusted surfaces may write
    // them. The fields that arm an executable, relax the insertion checks
    // or allow a remote fallback stay a Studio decision: from any other
    // window they are ignored, whatever the payload says.
    crate::require_desktop(&window)?;
    let studio = window_is_studio(window.label());
    let paste_fallback_app = studio_only(studio, paste_fallback_app);
    let insertion_whitelist = studio_only(studio, insertion_whitelist);
    let insertion_verify_after_write = studio_only(studio, insertion_verify_after_write);
    let insertion_on_unverifiable = studio_only(studio, insertion_on_unverifiable);
    let allow_remote_translate_fallback = studio_only(studio, allow_remote_translate_fallback);
    crate::settings::update(&app, |s| {
        s.paste_method = Some(paste_method);
        if let Some(app_name) = paste_fallback_app {
            let trimmed = app_name.trim();
            s.paste_fallback_app = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
        if let Some(raw) = insertion_whitelist {
            s.insertion_whitelist = parse_insertion_whitelist(&raw);
        }
        if let Some(verify) = insertion_verify_after_write {
            s.insertion_verify_after_write = Some(verify);
        }
        if let Some(mode) = insertion_on_unverifiable {
            s.insertion_on_unverifiable = Some(normalize_on_unverifiable(&mode));
        }
        s.auto_submit = Some(auto_submit);
        s.auto_submit_key = Some(auto_submit_key);
        if let Some(v) = translate_to_english {
            s.translate_to_english = Some(v);
        }
        if let Some(v) = translate_to {
            s.translate_to = Some(v);
        }
        if let Some(v) = translate_from {
            s.translate_from = Some(v);
        }
        if let Some(v) = translate_style {
            s.translate_style = Some(v);
        }
        if let Some(v) = translate_selection_replace {
            s.translate_selection_mode = Some(if v { "replace" } else { "window" }.into());
        }
        if let Some(v) = dictation_language {
            s.dictation_language = Some(v);
        }
        if let Some(v) = allow_remote_translate_fallback {
            s.allow_remote_translate_fallback = Some(v);
        }
        if let Some(v) = paste_delay_ms {
            s.paste_delay_ms = Some(v.min(1000));
        }
        if let Some(v) = paste_delay_after_ms {
            s.paste_delay_after_ms = Some(v.min(3_000));
        }
        if let Some(v) = clipboard_handling {
            s.clipboard_handling = Some(if v == "leave" { v } else { "restore".into() });
        }
        if let Some(v) = terminal_direct {
            s.terminal_direct = Some(v);
        }
        if let Some(v) = copy_only {
            s.copy_only = Some(v);
        }
        if let Some(v) = streaming_dictation {
            s.streaming_dictation = Some(v);
            if v {
                // Streaming inserts phrase by phrase and must never submit.
                s.auto_submit = Some(false);
            }
        }
    })?;
    let _ = app.emit("settings-changed", ());
    Ok(())
}

#[tauri::command]
pub fn get_model_language(app: tauri::AppHandle) -> Option<String> {
    crate::settings::load(&app).model_language
}

#[tauri::command(rename_all = "snake_case")]
pub fn set_model_language(app: tauri::AppHandle, language: String) -> Result<(), String> {
    let language = language.trim().to_ascii_lowercase();
    if !language.is_empty()
        && (language.len() > 16
            || !language
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-'))
    {
        return Err("invalid language code".into());
    }
    let value = if language.is_empty() {
        None
    } else {
        Some(language)
    };
    crate::settings::update(&app, |st| st.model_language = value)?;
    let _ = app.emit("settings-changed", ());
    Ok(())
}

#[derive(Serialize, Clone)]
pub struct LanguagePrefs {
    pub dictation_language: String,
    pub policy: String,
    pub window_secs: u32,
    pub spoken_languages: Vec<String>,
    pub chinese_script: String,
    pub detector_installed: bool,
}

fn clean_language_code(raw: &str) -> Option<String> {
    let code = raw.trim().to_ascii_lowercase();
    if code.is_empty()
        || code.len() > 16
        || !code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return None;
    }
    Some(code)
}

fn normalized_policy(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "off" => "off",
        "always" => "always",
        _ => "when_needed",
    }
}

fn normalized_chinese_script(raw: &str) -> &'static str {
    if raw.trim().eq_ignore_ascii_case("traditional") {
        "traditional"
    } else {
        "simplified"
    }
}

fn normalized_window(raw: u32) -> u32 {
    raw.clamp(2, 30)
}

fn normalized_spoken_languages(raw: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for item in raw {
        let Some(code) = clean_language_code(item) else {
            continue;
        };
        if code == "auto" || out.iter().any(|c| c == &code) {
            continue;
        }
        out.push(code);
    }
    out
}

#[tauri::command]
pub fn get_language_prefs(app: tauri::AppHandle) -> LanguagePrefs {
    let s = crate::settings::load(&app);
    LanguagePrefs {
        dictation_language: s.dictation_language.unwrap_or_else(|| "auto".into()),
        policy: normalized_policy(
            &s.language_detection_policy
                .unwrap_or_else(|| "when_needed".into()),
        )
        .into(),
        window_secs: normalized_window(s.language_detection_window_secs.unwrap_or(5)),
        spoken_languages: normalized_spoken_languages(&s.spoken_languages.unwrap_or_default()),
        chinese_script: normalized_chinese_script(
            &s.chinese_script.unwrap_or_else(|| "simplified".into()),
        )
        .into(),
        detector_installed: crate::engine_manager::langid_model_path(&app).is_some(),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub fn set_language_prefs(
    app: tauri::AppHandle,
    dictation_language: String,
    policy: String,
    window_secs: u32,
    spoken_languages: Vec<String>,
    chinese_script: String,
) -> Result<(), String> {
    let language = if dictation_language.trim().eq_ignore_ascii_case("auto") {
        "auto".to_string()
    } else {
        clean_language_code(&dictation_language).ok_or("invalid dictation language")?
    };
    let languages = normalized_spoken_languages(&spoken_languages);
    let policy = normalized_policy(&policy).to_string();
    let script = normalized_chinese_script(&chinese_script).to_string();
    crate::settings::update(&app, |s| {
        s.dictation_language = Some(language);
        s.language_detection_policy = Some(policy);
        s.language_detection_window_secs = Some(normalized_window(window_secs));
        s.spoken_languages = Some(languages);
        s.chinese_script = Some(script);
    })?;
    let _ = app.emit("settings-changed", ());
    Ok(())
}

/// Launcher bridge: change only the dictation language.
pub(crate) fn set_dictation_language_cli(app: &tauri::AppHandle, code: &str) -> Result<(), String> {
    let language = if code.trim().eq_ignore_ascii_case("auto") {
        "auto".to_string()
    } else {
        clean_language_code(code).ok_or("invalid dictation language")?
    };
    crate::settings::update(app, |s| {
        s.dictation_language = Some(language);
    })?;
    let _ = app.emit("settings-changed", ());
    Ok(())
}

/// Launcher bridge: add one custom word/name to the speech-processing list.
pub(crate) fn add_custom_word_cli(app: &tauri::AppHandle, word: &str) -> Result<(), String> {
    let word = word.trim();
    if word.is_empty() || word.chars().count() > 80 {
        return Err("word must be 1..80 characters".into());
    }
    crate::settings::update(app, |s| {
        let mut words = s.custom_words.clone().unwrap_or_default();
        if !words.iter().any(|w| w.eq_ignore_ascii_case(word)) {
            words.push(word.to_string());
            s.custom_words = Some(words);
        }
    })?;
    let _ = app.emit("settings-changed", ());
    Ok(())
}

/// Trim, dedupe and bound the user's filler list (#138).
fn clean_filler_words(items: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in items {
        let word = item.trim();
        if word.is_empty() || word.chars().count() > 80 {
            continue;
        }
        if !out.iter().any(|w| w.eq_ignore_ascii_case(word)) {
            out.push(word.to_string());
        }
        if out.len() >= 200 {
            break;
        }
    }
    out
}

fn clean_context_roots(roots: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in roots {
        let value: String = raw.trim().chars().take(500).collect();
        if value.is_empty() || out.len() >= 8 {
            continue;
        }
        if !out
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&value))
        {
            out.push(value);
        }
    }
    out
}

#[derive(Serialize, Clone)]
pub struct WritingPrefs {
    pub custom_words: Vec<String>,
    pub profile_first_name: String,
    pub profile_email: String,
    pub remove_fillers: bool,
    pub stop_word: String,
    pub custom_filler_words: Vec<String>,
    pub word_correction_threshold: f32,
    pub vocabulary_bias: String,
    pub long_form_chunking: bool,
    pub chunk_overlap_secs: u32,
    pub trailing_space: bool,
    pub final_period: bool,
    pub sentence_newline: bool,
    pub auto_capitalize: bool,
    pub yo_to_e: bool,
    pub number_style: String,
    pub profanity_filter: bool,
    pub preview_before_insert: bool,
    pub live_editor: bool,
    pub reconcile_tail_words: u32,
    pub auto_route: bool,
    pub island_position: String,
    pub island_margin_px: u32,
    pub island_scale: String,
    pub context_enabled: bool,
    pub context_roots: Vec<String>,
    pub context_at_prefix: bool,
    pub voice_commands: bool,
    pub assistant_voice_commands: bool,
    pub post_transcript_hook: String,
    pub post_transcript_hook_timeout_ms: u32,
}

#[tauri::command]
pub fn get_writing_prefs(app: tauri::AppHandle) -> WritingPrefs {
    let s = crate::settings::load(&app);
    WritingPrefs {
        custom_words: s.custom_words.unwrap_or_default(),
        profile_first_name: s.profile_first_name.unwrap_or_default(),
        profile_email: s.profile_email.unwrap_or_default(),
        remove_fillers: s.remove_fillers.unwrap_or(true),
        stop_word: s.stop_word.clone().unwrap_or_default(),
        custom_filler_words: s.custom_filler_words.unwrap_or_default(),
        word_correction_threshold: s
            .word_correction_threshold
            .unwrap_or(crate::engine_manager::DEFAULT_WORD_CORRECTION_THRESHOLD)
            .clamp(0.05, 0.5),
        vocabulary_bias: crate::settings::normalize_vocabulary_bias(s.vocabulary_bias.as_deref())
            .to_string(),
        long_form_chunking: s.long_form_chunking.unwrap_or(true),
        chunk_overlap_secs: s.chunk_overlap_secs.unwrap_or(1).min(5),
        trailing_space: s.trailing_space.unwrap_or(false),
        final_period: s.final_period.unwrap_or(false),
        sentence_newline: s.sentence_newline.unwrap_or(false),
        auto_capitalize: s.auto_capitalize.unwrap_or(false),
        yo_to_e: s.yo_to_e.unwrap_or(false),
        number_style: crate::settings::normalize_number_style(s.number_style.as_deref())
            .to_string(),
        profanity_filter: s.profanity_filter.unwrap_or(false),
        preview_before_insert: s.preview_before_insert.unwrap_or(false),
        live_editor: s.live_editor.unwrap_or(false),
        reconcile_tail_words: s.reconcile_tail_words.unwrap_or(6).clamp(1, 12),
        auto_route: s.auto_route.unwrap_or(false),
        island_position: s.island_position.unwrap_or_else(|| "bottom".into()),
        island_margin_px: s.island_margin_px.unwrap_or(52).min(500),
        island_scale: crate::settings::normalize_island_scale(s.island_scale.as_deref())
            .to_string(),
        context_enabled: s.context_enabled.unwrap_or(false),
        context_roots: s.context_roots.unwrap_or_default(),
        context_at_prefix: s.context_at_prefix.unwrap_or(true),
        voice_commands: s.voice_commands.unwrap_or(true),
        assistant_voice_commands: s.assistant_voice_commands.unwrap_or(true),
        post_transcript_hook: s.post_transcript_hook.unwrap_or_default(),
        post_transcript_hook_timeout_ms: s
            .post_transcript_hook_timeout_ms
            .unwrap_or(5_000)
            .clamp(500, 30_000),
    }
}

/// Last dictionary import snapshot, kept in memory for one-step undo (#358).
#[derive(Clone)]
struct DictSnapshot {
    custom_words: Option<Vec<String>>,
    custom_word_meta: Option<std::collections::BTreeMap<String, crate::settings::WordMeta>>,
    custom_filler_words: Option<Vec<String>>,
    dismissed_words: Option<Vec<String>>,
    snippets: Option<Vec<crate::snippets::Snippet>>,
    postprocess_prompts: Option<Vec<crate::settings::PostprocessPrompt>>,
}

static LAST_DICT_IMPORT: std::sync::Mutex<Option<DictSnapshot>> = std::sync::Mutex::new(None);

fn dict_snapshot(s: &crate::settings::Settings) -> DictSnapshot {
    DictSnapshot {
        custom_words: s.custom_words.clone(),
        custom_word_meta: s.custom_word_meta.clone(),
        custom_filler_words: s.custom_filler_words.clone(),
        dismissed_words: s.dismissed_words.clone(),
        snippets: s.snippets.clone(),
        postprocess_prompts: s.postprocess_prompts.clone(),
    }
}

#[derive(Serialize, Default)]
pub struct DictImportPreview {
    pub terms: usize,
    pub replacements: usize,
    pub fillers: usize,
    pub dismissed: usize,
    pub snippets: usize,
    pub prompts: usize,
    pub total: usize,
    pub fresh: usize,
    pub conflicts: usize,
}

#[derive(Serialize, Default)]
pub struct DictImportSummary {
    pub words: usize,
    pub updated: usize,
    pub fillers: usize,
    pub dismissed: usize,
    pub snippets: usize,
    pub prompts: usize,
    pub skipped: usize,
}

fn load_portable_file(path: &str) -> Result<crate::wordbook::PortableDictionary, String> {
    use std::io::Read;
    let file =
        std::fs::File::open(path).map_err(|e| format!("не удалось прочитать файл словаря: {e}"))?;
    let mut bytes = Vec::new();
    file.take(crate::wordbook::MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("не удалось прочитать файл словаря: {e}"))?;
    if bytes.len() > crate::wordbook::MAX_FILE_BYTES {
        return Err(format!(
            "файл больше 8 МиБ (лимит {} байт)",
            crate::wordbook::MAX_FILE_BYTES
        ));
    }
    let raw =
        String::from_utf8(bytes).map_err(|_| "файл словаря не в кодировке UTF-8".to_string())?;
    crate::wordbook::parse_any(&raw)
}

fn current_portable(s: &crate::settings::Settings) -> crate::wordbook::PortableDictionary {
    crate::wordbook::from_settings_parts(
        &s.custom_words.clone().unwrap_or_default(),
        &s.custom_filler_words.clone().unwrap_or_default(),
        &s.dismissed_words.clone().unwrap_or_default(),
        &s.snippets.clone().unwrap_or_default(),
        &s.postprocess_prompts.clone().unwrap_or_default(),
    )
}

fn preview_counts(
    current: &crate::wordbook::PortableDictionary,
    incoming: &crate::wordbook::PortableDictionary,
) -> (usize, usize) {
    let mut fresh = 0usize;
    let mut conflicts = 0usize;
    let existing_terms: std::collections::HashSet<String> = current
        .terms
        .iter()
        .map(|t| t.term.to_lowercase())
        .collect();
    for term in &incoming.terms {
        if existing_terms.contains(&term.term.to_lowercase()) {
            conflicts += 1;
        } else {
            fresh += 1;
        }
    }
    let existing_heard: std::collections::HashSet<String> = current
        .replacements
        .iter()
        .map(|r| r.heard.to_lowercase())
        .collect();
    for replacement in &incoming.replacements {
        if existing_heard.contains(&replacement.heard.to_lowercase()) {
            conflicts += 1;
        } else {
            fresh += 1;
        }
    }
    let count_list = |existing: &[String], items: &[String]| -> (usize, usize) {
        let set: std::collections::HashSet<String> =
            existing.iter().map(|s| s.to_lowercase()).collect();
        let mut f = 0usize;
        let mut c = 0usize;
        for item in items {
            if set.contains(&item.to_lowercase()) {
                c += 1;
            } else {
                f += 1;
            }
        }
        (f, c)
    };
    let (f, c) = count_list(&current.fillers, &incoming.fillers);
    fresh += f;
    conflicts += c;
    let (f, c) = count_list(&current.dismissed, &incoming.dismissed);
    fresh += f;
    conflicts += c;
    let existing_triggers: std::collections::HashSet<String> = current
        .snippets
        .iter()
        .map(|s| s.trigger.to_lowercase())
        .collect();
    for snippet in &incoming.snippets {
        if existing_triggers.contains(&snippet.trigger.to_lowercase()) {
            conflicts += 1;
        } else {
            fresh += 1;
        }
    }
    let existing_ids: std::collections::HashSet<String> =
        current.prompts.iter().map(|p| p.id.clone()).collect();
    for prompt in &incoming.prompts {
        if existing_ids.contains(&prompt.id) {
            conflicts += 1;
        } else {
            fresh += 1;
        }
    }
    (fresh, conflicts)
}

#[tauri::command]
pub fn export_dict_bundle(
    app: tauri::AppHandle,
    window: tauri::Window,
    path: String,
) -> Result<usize, String> {
    crate::require_studio(&window)?;
    let s = crate::settings::load(&app);
    let dict = crate::wordbook::validate_document(crate::wordbook::from_settings_parts(
        &s.custom_words.clone().unwrap_or_default(),
        &s.custom_filler_words.clone().unwrap_or_default(),
        &s.dismissed_words.clone().unwrap_or_default(),
        &s.snippets.clone().unwrap_or_default(),
        &s.postprocess_prompts.clone().unwrap_or_default(),
    ))?;
    let total = dict.terms.len()
        + dict.replacements.len()
        + dict.fillers.len()
        + dict.dismissed.len()
        + dict.snippets.len()
        + dict.prompts.len();
    let body = serde_json::to_string_pretty(&dict).map_err(|e| e.to_string())?;
    crate::atomic_file::write_atomic(std::path::Path::new(&path), body.as_bytes())
        .map_err(|e| e.to_string())?;
    Ok(total)
}

/// Validate a dictionary file and report what an import would add (#358).
#[tauri::command]
pub fn preview_dict_import(
    app: tauri::AppHandle,
    window: tauri::Window,
    path: String,
) -> Result<DictImportPreview, String> {
    crate::require_studio(&window)?;
    let incoming = load_portable_file(&path)?;
    let current = current_portable(&crate::settings::load(&app));
    let (fresh, conflicts) = preview_counts(&current, &incoming);
    let total = incoming.terms.len()
        + incoming.replacements.len()
        + incoming.fillers.len()
        + incoming.dismissed.len()
        + incoming.snippets.len()
        + incoming.prompts.len();
    Ok(DictImportPreview {
        terms: incoming.terms.len(),
        replacements: incoming.replacements.len(),
        fillers: incoming.fillers.len(),
        dismissed: incoming.dismissed.len(),
        snippets: incoming.snippets.len(),
        prompts: incoming.prompts.len(),
        total,
        fresh,
        conflicts,
    })
}

/// Merge a portable dictionary into the current settings. Existing entries
/// win; an existing term only gains missing `soundsLike` aliases.
#[tauri::command]
pub fn import_dict_bundle(
    app: tauri::AppHandle,
    window: tauri::Window,
    path: String,
) -> Result<DictImportSummary, String> {
    crate::require_studio(&window)?;
    let incoming = load_portable_file(&path)?;
    let snapshot = dict_snapshot(&crate::settings::load(&app));
    let mut summary = DictImportSummary::default();
    crate::settings::update(&app, |s| {
        fn merge_list(
            current: &mut Option<Vec<String>>,
            incoming: &[String],
            summary_conflicts: &mut usize,
        ) -> usize {
            let list = current.get_or_insert_with(Vec::new);
            let mut added = 0usize;
            for item in incoming {
                let lower = item.to_lowercase();
                if list.iter().any(|existing| existing.to_lowercase() == lower) {
                    *summary_conflicts += 1;
                } else if list.len() < 2000 {
                    list.push(item.clone());
                    added += 1;
                } else {
                    *summary_conflicts += 1;
                }
            }
            added
        }
        let mut words = s.custom_words.take().unwrap_or_default();
        let merged = crate::wordbook::merge_custom_words(&mut words, &incoming);
        summary.words = merged.added;
        summary.updated = merged.updated;
        summary.skipped += merged.skipped;
        s.custom_words = Some(words);
        summary.fillers = merge_list(
            &mut s.custom_filler_words,
            &incoming.fillers,
            &mut summary.skipped,
        );
        summary.dismissed = merge_list(
            &mut s.dismissed_words,
            &incoming.dismissed,
            &mut summary.skipped,
        );
        let snippets = s.snippets.get_or_insert_with(Vec::new);
        for snippet in &incoming.snippets {
            if snippets
                .iter()
                .any(|x| x.trigger.eq_ignore_ascii_case(&snippet.trigger))
            {
                summary.skipped += 1;
            } else {
                snippets.push(crate::snippets::Snippet {
                    trigger: snippet.trigger.clone(),
                    replacement: snippet.replacement.clone(),
                });
                summary.snippets += 1;
            }
        }
        let prompts = s.postprocess_prompts.get_or_insert_with(Vec::new);
        for prompt in &incoming.prompts {
            if prompts.iter().any(|x| x.id == prompt.id) {
                summary.skipped += 1;
            } else {
                prompts.push(crate::settings::PostprocessPrompt {
                    id: prompt.id.clone(),
                    name: prompt.name.clone(),
                    prompt: prompt.prompt.clone(),
                });
                summary.prompts += 1;
            }
        }
    })?;
    if let Ok(mut last) = LAST_DICT_IMPORT.lock() {
        *last = Some(snapshot);
    }
    let _ = app.emit("settings-changed", ());
    Ok(summary)
}

/// Undo the most recent dictionary import in this process (#358).
#[tauri::command]
pub fn undo_dict_import(app: tauri::AppHandle, window: tauri::Window) -> Result<bool, String> {
    crate::require_studio(&window)?;
    let snapshot = LAST_DICT_IMPORT
        .lock()
        .map_err(|_| "dictionary undo lock poisoned")?
        .take();
    let Some(snap) = snapshot else {
        return Ok(false);
    };
    crate::settings::update(&app, |s| {
        s.custom_words = snap.custom_words;
        s.custom_word_meta = snap.custom_word_meta;
        s.custom_filler_words = snap.custom_filler_words;
        s.dismissed_words = snap.dismissed_words;
        s.snippets = snap.snippets;
        s.postprocess_prompts = snap.postprocess_prompts;
    })?;
    let _ = app.emit("settings-changed", ());
    Ok(true)
}

#[tauri::command(rename_all = "snake_case")]
pub fn set_writing_prefs(
    app: tauri::AppHandle,
    window: tauri::Window,
    custom_words: Vec<String>,
    profile_first_name: String,
    profile_email: String,
    remove_fillers: bool,
    stop_word: String,
    custom_filler_words: Vec<String>,
    word_correction_threshold: f32,
    vocabulary_bias: String,
    long_form_chunking: bool,
    chunk_overlap_secs: u32,
    trailing_space: bool,
    final_period: bool,
    sentence_newline: bool,
    auto_capitalize: bool,
    yo_to_e: bool,
    number_style: String,
    profanity_filter: bool,
    preview_before_insert: bool,
    live_editor: Option<bool>,
    reconcile_tail_words: Option<u32>,
    auto_route: bool,
    island_position: String,
    island_margin_px: u32,
    island_scale: String,
    context_enabled: bool,
    context_roots: Vec<String>,
    context_at_prefix: bool,
    voice_commands: bool,
    assistant_voice_commands: bool,
    post_transcript_hook: String,
    post_transcript_hook_timeout_ms: u32,
) -> Result<(), String> {
    let allow_hook = window.label() == "studio";
    crate::settings::update(&app, |s| {
        let mut words: Vec<String> = Vec::new();
        for item in custom_words {
            let word = item.trim();
            if word.is_empty()
                || word.chars().count() > crate::dictionary::MAX_ENTRY_CHARS
                || crate::dictionary::parse_entry(word).is_none()
            {
                continue;
            }
            if words.len() >= 2000 {
                break;
            }
            let lower = word.to_lowercase();
            if !words
                .iter()
                .any(|existing| existing.to_lowercase() == lower)
            {
                words.push(word.to_string());
            }
        }
        s.custom_words = Some(words);
        let first_name = profile_first_name
            .trim()
            .chars()
            .take(64)
            .collect::<String>();
        s.profile_first_name = if first_name.is_empty() {
            None
        } else {
            Some(first_name)
        };
        let email = profile_email.trim().chars().take(128).collect::<String>();
        s.profile_email = if email.is_empty() { None } else { Some(email) };
        s.remove_fillers = Some(remove_fillers);
        let stop = stop_word.trim().chars().take(64).collect::<String>();
        s.stop_word = if stop.is_empty() { None } else { Some(stop) };
        s.custom_filler_words = Some(clean_filler_words(custom_filler_words));
        s.word_correction_threshold = Some(word_correction_threshold.clamp(0.05, 0.5));
        s.vocabulary_bias =
            Some(crate::settings::normalize_vocabulary_bias(Some(&vocabulary_bias)).to_string());
        s.long_form_chunking = Some(long_form_chunking);
        s.chunk_overlap_secs = Some(chunk_overlap_secs.min(5));
        s.trailing_space = Some(trailing_space);
        s.final_period = Some(final_period);
        s.sentence_newline = Some(sentence_newline);
        s.auto_capitalize = Some(auto_capitalize);
        s.yo_to_e = Some(yo_to_e);
        s.number_style =
            Some(crate::settings::normalize_number_style(Some(&number_style)).to_string());
        s.profanity_filter = Some(profanity_filter);
        s.preview_before_insert = Some(preview_before_insert);
        if let Some(live_editor) = live_editor {
            s.live_editor = Some(live_editor);
        }
        if let Some(tail_words) = reconcile_tail_words {
            s.reconcile_tail_words = Some(tail_words.clamp(1, 12));
        }
        s.auto_route = Some(auto_route);
        s.island_position = Some(island_position);
        s.island_margin_px = Some(island_margin_px.min(500));
        s.island_scale =
            Some(crate::settings::normalize_island_scale(Some(&island_scale)).to_string());
        s.context_enabled = Some(context_enabled);
        s.context_roots = Some(clean_context_roots(context_roots));
        s.context_at_prefix = Some(context_at_prefix);
        s.voice_commands = Some(voice_commands);
        s.assistant_voice_commands = Some(assistant_voice_commands);
        s.ai_commands = Some(assistant_voice_commands);
        let hook = post_transcript_hook.trim().to_string();
        if allow_hook {
            s.post_transcript_hook = if hook.is_empty() { None } else { Some(hook) };
            s.post_transcript_hook_timeout_ms =
                Some(post_transcript_hook_timeout_ms.clamp(500, 30_000));
        }
    })?;
    let _ = app.emit("settings-changed", ());
    Ok(())
}

#[derive(Serialize)]
pub struct OutputStepPreview {
    pub id: String,
    pub output: String,
}

#[derive(Serialize)]
pub struct OutputPreview {
    pub original: String,
    pub output: String,
    pub steps: Vec<OutputStepPreview>,
}

#[tauri::command]
pub fn get_output_pipeline(app: tauri::AppHandle) -> Vec<crate::output_pipeline::PipelineStep> {
    crate::output_pipeline::resolved_steps(crate::settings::load(&app).output_steps.as_deref())
}

#[tauri::command]
pub fn set_output_pipeline(
    app: tauri::AppHandle,
    window: tauri::Window,
    steps: Vec<crate::output_pipeline::PipelineStep>,
) -> Result<Vec<crate::output_pipeline::PipelineStep>, String> {
    crate::require_studio(&window)?;
    let normalized = crate::output_pipeline::normalize_steps(&steps);
    crate::settings::update(&app, |s| s.output_steps = Some(normalized.clone()))?;
    Ok(normalized)
}

/// Deterministic Try preview: run the selected output steps on arbitrary text
/// without touching History or the clipboard (#359).
#[tauri::command]
pub fn preview_output_pipeline(
    app: tauri::AppHandle,
    window: tauri::Window,
    text: String,
    steps: Option<Vec<crate::output_pipeline::PipelineStep>>,
) -> Result<OutputPreview, String> {
    crate::require_studio(&window)?;
    if text.chars().count() > 20_000 {
        return Err("preview text is limited to 20000 characters".into());
    }
    let settings = crate::settings::load(&app);
    let steps = match steps {
        Some(steps) if !steps.is_empty() => crate::output_pipeline::normalize_steps(&steps),
        _ => crate::output_pipeline::resolved_steps(settings.output_steps.as_deref()),
    };
    let words = settings.custom_words.clone().unwrap_or_default();
    let fillers = settings.custom_filler_words.clone().unwrap_or_default();
    let learned_fixes = settings.learned_fixes.clone().unwrap_or_default();
    let snippets = settings.snippets.clone().unwrap_or_default();
    let punct_rules = crate::punct_rules::load_for_language(&app, None);
    let date = crate::history::now_rfc3339();
    let date = date.get(..10).unwrap_or("").to_string();
    let snippet_vars = crate::snippets::Variables {
        clipboard: None,
        date: &date,
        first_name: settings.profile_first_name.as_deref().unwrap_or(""),
        email: settings.profile_email.as_deref().unwrap_or(""),
    };
    let opts = crate::engine_manager::CleanupOptions {
        custom_words: &words,
        custom_filler_words: &fillers,
        word_correction_threshold: settings
            .word_correction_threshold
            .unwrap_or(crate::engine_manager::DEFAULT_WORD_CORRECTION_THRESHOLD),
        remove_fillers: settings.remove_fillers.unwrap_or(true),
        trailing_space: settings.trailing_space.unwrap_or(false),
        voice_commands: settings.voice_commands.unwrap_or(true),
        snippets: &snippets,
        snippet_vars: &snippet_vars,
        punct_rules: &punct_rules,
        keep_paragraphs: settings.keep_paragraphs(),
        keep_bullets: settings.keep_bullets(),
        learned_fixes: &learned_fixes,
        numbers: crate::sentence_shape::NumberStyle::from_settings(&settings),
    };
    let mut model = crate::cleanup_engine::cleanup_text;
    let preview = crate::engine_manager::preview_pipeline(&text, &opts, Some(&steps), &mut model);
    let output = preview
        .last()
        .map(|(_, text)| text.clone())
        .unwrap_or_else(|| text.clone());
    Ok(OutputPreview {
        original: text,
        output,
        steps: preview
            .into_iter()
            .map(|(id, output)| OutputStepPreview { id, output })
            .collect(),
    })
}

#[tauri::command]
pub fn get_app_modes(app: tauri::AppHandle) -> Vec<crate::app_modes::AppMode> {
    crate::settings::load(&app).app_modes.unwrap_or_default()
}

#[tauri::command(rename_all = "snake_case")]
pub fn set_app_modes(
    app: tauri::AppHandle,
    window: tauri::Window,
    modes: Vec<crate::app_modes::AppMode>,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let modes = crate::app_modes::sanitize_modes(modes);
    crate::settings::update(&app, |st| st.app_modes = Some(modes))?;
    let _ = app.emit("settings-changed", ());
    Ok(())
}

#[tauri::command]
pub fn get_update_silent(app: tauri::AppHandle) -> bool {
    crate::settings::load(&app).update_silent.unwrap_or(false)
}

#[tauri::command(rename_all = "snake_case")]
pub fn set_update_silent(app: tauri::AppHandle, silent: bool) -> Result<(), String> {
    crate::settings::update(&app, |s| {
        s.update_silent = Some(silent);
        if silent {
            // Automatic updates require the periodic check.
            s.update_checks_enabled = Some(true);
        }
    })?;
    if silent {
        crate::update_worker::check_now(app.clone());
    } else {
        crate::update_worker::clear_pending(&app);
    }
    let _ = app.emit("settings-changed", ());
    Ok(())
}

#[tauri::command]
pub fn get_snippets(app: tauri::AppHandle) -> Vec<crate::snippets::Snippet> {
    crate::settings::load(&app).snippets.unwrap_or_default()
}

#[tauri::command(rename_all = "snake_case")]
pub fn set_snippets(
    app: tauri::AppHandle,
    window: tauri::Window,
    snippets: Vec<crate::snippets::Snippet>,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    crate::settings::update(&app, |st| st.snippets = Some(snippets))?;
    let _ = app.emit("settings-changed", ());
    Ok(())
}

#[derive(Serialize, Clone)]
pub struct Diagnostics {
    pub version: String,
    pub logs_dir: String,
    pub log_tail: String,
    pub model: Option<String>,
    pub worker_alive: bool,
    pub llm_cached_tokens: u64,
}

fn read_log_tail(path: &std::path::Path, max_bytes: u64) -> Result<String, String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).map_err(|e| format!("open log: {e}"))?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let start = len.saturating_sub(max_bytes);
    f.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)
        .map_err(|e| format!("read log: {e}"))?;
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<&str> = text.lines().collect();
    if start > 0 && !lines.is_empty() {
        lines.remove(0); // first line is likely partial
    }
    let tail: Vec<&str> = lines.into_iter().rev().take(40).collect();
    Ok(tail.into_iter().rev().collect::<Vec<_>>().join("\n"))
}

/// Total physical RAM, when the OS reports it. Used by the model
/// recommendation heuristics in the Studio model list and by the
/// keep-model-loaded default.
#[cfg(windows)]
pub(crate) fn total_ram_bytes() -> Option<u64> {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    unsafe {
        let mut ms = MEMORYSTATUSEX::default();
        ms.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut ms).is_ok() {
            return Some(ms.ullTotalPhys);
        }
    }
    None
}

#[cfg(target_os = "macos")]
pub(crate) fn total_ram_bytes() -> Option<u64> {
    let out = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "hw.memsize"])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

#[cfg(all(not(windows), not(target_os = "macos")))]
pub(crate) fn total_ram_bytes() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = s.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kb: u64 = line["MemTotal:".len()..]
        .trim()
        .trim_end_matches(" kB")
        .replace(' ', "")
        .parse()
        .ok()?;
    Some(kb * 1024)
}

/// Machines with at least this much RAM keep the speech model loaded by
/// default; smaller machines free the memory after idle time.
pub(crate) const KEEP_MODEL_LOADED_MIN_RAM_BYTES: u64 = 8 << 30;

pub(crate) fn keep_model_loaded_default_for(total_ram_bytes: Option<u64>) -> bool {
    total_ram_bytes.is_some_and(|bytes| bytes >= KEEP_MODEL_LOADED_MIN_RAM_BYTES)
}

/// Unset `model_keep_loaded` follows the machine's RAM. The total never
/// changes at runtime, so it is read once.
pub(crate) fn keep_model_loaded_default() -> bool {
    static DEFAULT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *DEFAULT.get_or_init(|| keep_model_loaded_default_for(total_ram_bytes()))
}

#[derive(serde::Serialize)]
pub struct GpuInfo {
    pub name: String,
    pub kind: String,
    pub vram_total_bytes: u64,
    pub vram_free_bytes: u64,
}

#[derive(serde::Serialize)]
pub struct MachineInfo {
    pub total_ram_bytes: Option<u64>,
    pub cpu_cores: Option<usize>,
    pub disk_free_bytes: Option<u64>,
    pub gpus: Vec<GpuInfo>,
}

pub(crate) fn disk_free_bytes(path: &std::path::Path) -> Option<u64> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut free_to_caller = 0u64;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR::from_raw(wide.as_ptr()),
                None,
                None,
                Some(&mut free_to_caller),
            )
        };
        ok.ok().map(|_| free_to_caller)
    }
    #[cfg(not(windows))]
    {
        crate::paths::disk_free_bytes(path)
    }
}

pub(crate) fn machine_info_inner() -> MachineInfo {
    let gpus: Vec<GpuInfo> = crate::enumerate_devices()
        .into_iter()
        .filter(|d| matches!(d.kind.as_str(), "cuda" | "vulkan" | "metal" | "rocm"))
        .map(|d| GpuInfo {
            name: d.description.clone(),
            kind: d.kind.clone(),
            vram_total_bytes: d.memory_total,
            vram_free_bytes: d.memory_free,
        })
        .collect();
    let disk_free = crate::paths::voicedeck_dir().and_then(|dir| disk_free_bytes(&dir));
    MachineInfo {
        total_ram_bytes: total_ram_bytes(),
        cpu_cores: std::thread::available_parallelism().ok().map(|n| n.get()),
        disk_free_bytes: disk_free,
        gpus,
    }
}

#[tauri::command]
pub async fn machine_info() -> MachineInfo {
    tauri::async_runtime::spawn_blocking(machine_info_inner)
        .await
        .unwrap_or(MachineInfo {
            total_ram_bytes: None,
            cpu_cores: None,
            disk_free_bytes: None,
            gpus: Vec::new(),
        })
}

#[tauri::command]
pub fn get_diagnostics(
    app: tauri::AppHandle,
    window: tauri::Window,
    em: tauri::State<'_, crate::engine_manager::EngineManager>,
) -> Result<Diagnostics, String> {
    crate::require_studio(&window)?;
    let (model, worker_alive) = em
        .inner
        .lock()
        .map(|g| (g.model_path.clone(), g.child.is_some()))
        .unwrap_or((None, false));
    let dir = crate::logs_dir();
    let tail = read_log_tail(&dir.join("voice.log"), 64 * 1024)
        .unwrap_or_else(|e| format!("diagnostics: {e}"));
    Ok(Diagnostics {
        version: app.package_info().version.to_string(),
        logs_dir: dir.to_string_lossy().to_string(),
        log_tail: tail,
        model,
        worker_alive,
        llm_cached_tokens: crate::llm::session_cached_tokens(),
    })
}

#[tauri::command]
pub fn get_hf_endpoint(app: tauri::AppHandle) -> String {
    crate::settings::load(&app).hf_endpoint.unwrap_or_default()
}

#[tauri::command]
pub fn set_hf_endpoint(
    app: tauri::AppHandle,
    window: tauri::Window,
    url: String,
) -> Result<String, String> {
    crate::require_studio(&window)?;
    let normalized = if url.trim().is_empty() {
        String::new()
    } else {
        crate::settings::valid_hf_endpoint(&url)
            .ok_or("mirror must be an https URL without credentials or query")?
    };
    crate::settings::update(&app, |s| {
        s.hf_endpoint = if normalized.is_empty() {
            None
        } else {
            Some(normalized.clone())
        };
    })?;
    Ok(normalized)
}

#[tauri::command]
pub fn open_logs() {
    let dir = crate::logs_dir();
    let _ = std::fs::create_dir_all(&dir);
    let _ = crate::paths::open_path(&dir);
}

/// Undo the last insertion with Ctrl+Z in the window where it happened (#324).
#[tauri::command]
pub fn undo_last_dictation(app: tauri::AppHandle, window: tauri::Window) -> Result<(), String> {
    crate::require_studio(&window)?;
    match crate::paste::undo_last_dictation() {
        Ok(()) => {
            log::info!("undo: last dictation undone");
            Ok(())
        }
        Err(e) => {
            log::warn!("undo: {e}");
            let msg = crate::overlay::localized_message(&app, "Нечего отменять", "Nothing to undo");
            crate::overlay::set_state(&app, "error", Some(0), Some(&msg));
            Ok(())
        }
    }
}

/// Insert the pre-cleanup transcript of a History entry (#324).
#[tauri::command]
pub fn restore_raw_transcript(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let entry = crate::history::get_entry(&app, &id).ok_or("history entry not found")?;
    let raw = entry.raw_text.or(entry.original_text).unwrap_or_default();
    if raw.trim().is_empty() {
        return Err("this entry has no raw transcript".into());
    }
    if let Err(e) = crate::paste::copy_to_clipboard(&raw) {
        let msg = crate::overlay::localized_message(
            &app,
            "Не удалось скопировать исходный текст",
            "Could not copy the raw transcript",
        );
        crate::overlay::set_state(&app, "error", None, Some(&msg));
        return Err(format!("could not copy the raw transcript: {e}"));
    }
    let msg = crate::overlay::localized_message(
        &app,
        "Исходный текст скопирован",
        "Raw transcript copied",
    );
    crate::overlay::set_state(&app, "done", None, Some(&msg));
    Ok(())
}

#[tauri::command]
pub async fn restart_engine(app: tauri::AppHandle, window: tauri::Window) -> Result<(), String> {
    crate::require_studio(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Manager;
        let em = app.state::<crate::engine_manager::EngineManager>();
        let path = crate::settings::load(&app)
            .active_model
            .clone()
            .ok_or("no active model")?;
        // The engine restart reloads the model: a swap of the worker's model
        // takes the exclusive gate so it cannot happen under a dictation
        // (#669).
        let _exclusive = em.take_worker_exclusive()?;
        crate::engine_manager::restart_worker(&em)?;
        crate::engine_manager::ensure_model(&app, &em, path)
    })
    .await
    .map_err(|e| format!("join: {e}"))?
}

/// Whether a Punto Switcher process is running: it rewrites words typed with
/// `SendInput` into the "right" keyboard layout, so the Studio settings warn
/// about it and the typing method goes through the clipboard (#683).
#[tauri::command]
pub fn punto_switcher_detected(window: tauri::Window) -> Result<bool, String> {
    crate::require_studio(&window)?;
    Ok(crate::paste::punto_switcher_running())
}

#[derive(Serialize, Clone)]
pub struct OnboardingState {
    pub onboarded: bool,
    pub last_seen_version: String,
    pub version: String,
    pub show_whats_new: bool,
}

#[tauri::command]
pub fn get_onboarding_state(app: tauri::AppHandle) -> OnboardingState {
    let s = crate::settings::load(&app);
    OnboardingState {
        onboarded: s.onboarded.unwrap_or(false),
        last_seen_version: s.last_seen_version.unwrap_or_default(),
        version: app.package_info().version.to_string(),
        show_whats_new: s.show_whats_new_on_update.unwrap_or(true),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub fn set_onboarding_done(app: tauri::AppHandle, version: String) -> Result<(), String> {
    crate::settings::update(&app, |s| {
        s.onboarded = Some(true);
        s.last_seen_version = Some(version);
    })
}

#[derive(Serialize, Clone)]
pub struct PostprocessPrefs {
    pub enabled: bool,
    pub provider: String,
    pub url: String,
    pub model: String,
    pub style: String,
    pub profiles: Vec<crate::settings::PostprocessProfile>,
    pub prompts: Vec<crate::settings::PostprocessPrompt>,
    /// Always empty: the real key lives in Credential Manager and is never
    /// returned to the WebView. Kept for UI compatibility.
    pub api_key: String,
    pub has_api_key: bool,
    pub fallback_enabled: bool,
    pub fallback_provider: String,
    pub fallback_url: String,
    pub fallback_model: String,
    pub fallback_has_api_key: bool,
    pub cleanup_skip_enabled: bool,
    pub cleanup_skip_max_chars: u32,
    pub cleanup_keep_paragraphs: bool,
    pub cleanup_keep_bullets: bool,
    pub cleanup_budget_dictation_ms: u32,
    pub cleanup_budget_command_ms: u32,
    pub cleanup_budget_long_ms: u32,
    pub cleanup_warmup: bool,
}

#[tauri::command]
pub fn postprocess_providers() -> Vec<crate::postprocess::ProviderPreset> {
    crate::postprocess::providers().to_vec()
}

#[tauri::command]
pub fn compose_prompt(
    tone: String,
    length: String,
    format: String,
    language: String,
    ui: String,
) -> String {
    crate::postprocess::compose_prompt(&tone, &length, &format, &language, &ui)
}

#[tauri::command]
pub fn get_postprocess_prefs(app: tauri::AppHandle) -> PostprocessPrefs {
    let s = crate::settings::load(&app);
    let has_api_key =
        crate::secrets::llm_key(&s).is_some() || crate::local_llm::live_server().is_some();
    PostprocessPrefs {
        enabled: s.postprocess_enabled.unwrap_or(false),
        provider: s
            .postprocess_provider
            .clone()
            .unwrap_or_else(|| "custom".into()),
        url: s.postprocess_url.clone().unwrap_or_default(),
        model: s.postprocess_model.clone().unwrap_or_default(),
        style: s
            .postprocess_style
            .clone()
            .unwrap_or_else(|| "clean".into()),
        profiles: s.postprocess_profiles.clone().unwrap_or_default(),
        prompts: s.postprocess_prompts.clone().unwrap_or_default(),
        api_key: String::new(),
        has_api_key,
        fallback_enabled: s.llm_fallback_enabled.unwrap_or(false),
        fallback_provider: s
            .llm_fallback_provider
            .clone()
            .unwrap_or_else(|| "openai".into()),
        fallback_url: s.llm_fallback_url.clone().unwrap_or_default(),
        fallback_model: s.llm_fallback_model.clone().unwrap_or_default(),
        fallback_has_api_key: crate::secrets::get_llm_key_for(
            s.llm_fallback_provider.as_deref().unwrap_or("openai"),
        )
        .is_some(),
        cleanup_skip_enabled: s.cleanup_skip_enabled(),
        cleanup_skip_max_chars: s.cleanup_skip_max_chars() as u32,
        cleanup_keep_paragraphs: s.keep_paragraphs(),
        cleanup_keep_bullets: s.keep_bullets(),
        cleanup_budget_dictation_ms: crate::budgets::OpKind::Dictation.timeout_ms(&s),
        cleanup_budget_command_ms: crate::budgets::OpKind::Command.timeout_ms(&s),
        cleanup_budget_long_ms: crate::budgets::OpKind::Long.timeout_ms(&s),
        cleanup_warmup: s.cleanup_warmup_enabled(),
    }
}

/// One-tap polish mode from the flyout and the Overview card: enables
/// the LLM polish for every dictation and points it at the built-in SLM
/// server unless a real provider is already configured. Not Studio-gated,
/// like the other quick toggles.
#[tauri::command]
pub fn set_polish_mode(
    app: tauri::AppHandle,
    enabled: bool,
    style: Option<String>,
) -> Result<(), String> {
    let style = match style {
        Some(v) => {
            let v = v.trim().to_string();
            if v.is_empty() || v.len() > 64 {
                return Err("invalid polish style".into());
            }
            Some(v)
        }
        None => None,
    };
    crate::settings::update(&app, |s| {
        s.ai_processing_enabled = Some(enabled);
        s.postprocess_enabled = Some(enabled);
        if let Some(style) = &style {
            s.postprocess_style = Some(style.clone());
        }
        if enabled && crate::postprocess::provider_needs_local(s) {
            s.postprocess_provider = Some("voicedeck-local".into());
            s.postprocess_url = None;
            s.postprocess_model = None;
        }
        if enabled && s.local_llm_model.is_none() {
            // First enable with no model selected: take the smallest
            // installed one so the switch works immediately.
            if let Some(smallest) = crate::local_llm::smallest_installed_model() {
                s.local_llm_model = Some(smallest);
            }
        }
    })?;
    let _ = app.emit("settings-changed", ());
    if enabled {
        crate::local_llm::warm_start(&app);
    }
    Ok(())
}

/// Save the AI-processing master and its sub-switches from Studio.
/// Set the cloud-processing consent scope: never | session | always.
#[tauri::command]
pub fn get_end_words(
    app: tauri::AppHandle,
    window: tauri::Window,
) -> Result<std::collections::BTreeMap<String, Vec<String>>, String> {
    crate::require_studio(&window)?;
    Ok(crate::settings::sanitize_end_words(
        crate::settings::load(&app).end_words.unwrap_or_default(),
    ))
}

/// Save per-language live end words (#348). Returns the sanitized map the
/// editor should display so dropped/merged entries are visible immediately.
#[tauri::command]
pub fn set_end_words(
    app: tauri::AppHandle,
    window: tauri::Window,
    end_words: std::collections::BTreeMap<String, Vec<String>>,
) -> Result<std::collections::BTreeMap<String, Vec<String>>, String> {
    crate::require_studio(&window)?;
    let clean = crate::settings::sanitize_end_words(end_words);
    crate::settings::update(&app, |s| s.end_words = Some(clean.clone()))?;
    let _ = app.emit("settings-changed", ());
    Ok(clean)
}

/// Save the cleanup-skip rule for short punctuated dictations (#323).
#[tauri::command]
pub fn set_cleanup_skip(
    app: tauri::AppHandle,
    window: tauri::Window,
    enabled: bool,
    max_chars: u32,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    crate::settings::update(&app, |s| {
        s.cleanup_skip_enabled = Some(enabled);
        s.cleanup_skip_max_chars = Some(max_chars.clamp(10, 2000));
    })?;
    let _ = app.emit("settings-changed", ());
    Ok(())
}

#[tauri::command]
pub fn set_cloud_consent(
    app: tauri::AppHandle,
    window: tauri::Window,
    scope: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let scope = match scope.as_str() {
        "never" | "session" | "always" => scope,
        _ => return Err("invalid cloud consent scope".into()),
    };
    crate::settings::update(&app, |s| s.cloud_consent = Some(scope.clone()))?;
    crate::llm::set_session_cloud_consent(scope == "session");
    let _ = app.emit("settings-changed", ());
    Ok(())
}

#[tauri::command]
pub fn set_ai_prefs(
    app: tauri::AppHandle,
    window: tauri::Window,
    enabled: bool,
    polish: bool,
    commands: bool,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    crate::settings::update(&app, |s| {
        s.ai_processing_enabled = Some(enabled);
        s.postprocess_enabled = Some(enabled);
        s.ai_polish = Some(polish);
        s.ai_commands = Some(commands);
        s.assistant_voice_commands = Some(commands);
        if enabled && crate::postprocess::provider_needs_local(s) {
            s.postprocess_provider = Some("voicedeck-local".into());
            s.postprocess_url = None;
            s.postprocess_model = None;
        }
    })?;
    let _ = app.emit("settings-changed", ());
    if enabled {
        crate::local_llm::warm_start(&app);
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn set_postprocess_prefs(
    app: tauri::AppHandle,
    window: tauri::Window,
    enabled: bool,
    provider: String,
    url: String,
    model: String,
    style: String,
    profiles: Vec<crate::settings::PostprocessProfile>,
    prompts: Vec<crate::settings::PostprocessPrompt>,
    api_key: Option<String>,
    fallback_enabled: Option<bool>,
    fallback_provider: Option<String>,
    fallback_url: Option<String>,
    fallback_model: Option<String>,
    fallback_api_key: Option<String>,
    cleanup_skip_enabled: Option<bool>,
    cleanup_skip_max_chars: Option<u32>,
    cleanup_keep_paragraphs: Option<bool>,
    cleanup_keep_bullets: Option<bool>,
    cleanup_budget_dictation_ms: Option<u32>,
    cleanup_budget_command_ms: Option<u32>,
    cleanup_budget_long_ms: Option<u32>,
    cleanup_warmup: Option<bool>,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let provider = provider.trim().to_ascii_lowercase();
    if provider.is_empty() || provider.len() > 32 {
        return Err("invalid provider".into());
    }
    let url = url.trim().to_string();
    let key_present = api_key
        .as_ref()
        .map(|k| !k.trim().is_empty())
        .unwrap_or(false)
        || crate::secrets::llm_key(&crate::settings::load(&app)).is_some()
        || crate::local_llm::live_server().is_some();
    if key_present && !url.is_empty() && !crate::postprocess::endpoint_allows_key(&url) {
        return Err(
            "API keys require HTTPS or a loopback endpoint; use https:// for remote providers"
                .into(),
        );
    }
    crate::settings::update(&app, |s| {
        s.ai_processing_enabled = Some(enabled);
        s.postprocess_enabled = Some(enabled);
        s.postprocess_provider = Some(provider.clone());
        s.postprocess_url = Some(url);
        s.postprocess_model = Some(model);
        s.postprocess_style = Some(style);
        s.postprocess_profiles = Some(profiles);
        s.postprocess_prompts = Some(prompts);
        if let Some(value) = fallback_enabled {
            s.llm_fallback_enabled = Some(value);
        }
        if let Some(value) = fallback_provider.clone() {
            s.llm_fallback_provider = Some(value);
        }
        if let Some(value) = fallback_url.clone() {
            s.llm_fallback_url = Some(value);
        }
        if let Some(value) = fallback_model.clone() {
            s.llm_fallback_model = Some(value);
        }
        if let Some(value) = cleanup_skip_enabled {
            s.cleanup_skip_enabled = Some(value);
        }
        if let Some(value) = cleanup_skip_max_chars {
            s.cleanup_skip_max_chars = Some(value.clamp(10, 2000));
        }
        if let Some(value) = cleanup_keep_paragraphs {
            s.cleanup_keep_paragraphs = Some(value);
        }
        if let Some(value) = cleanup_keep_bullets {
            s.cleanup_keep_bullets = Some(value);
        }
        if let Some(value) = cleanup_budget_dictation_ms {
            s.cleanup_budget_dictation_ms =
                Some(value.clamp(crate::budgets::MIN_MS, crate::budgets::MAX_MS));
        }
        if let Some(value) = cleanup_budget_command_ms {
            s.cleanup_budget_command_ms =
                Some(value.clamp(crate::budgets::MIN_MS, crate::budgets::MAX_MS));
        }
        if let Some(value) = cleanup_budget_long_ms {
            s.cleanup_budget_long_ms =
                Some(value.clamp(crate::budgets::MIN_MS, crate::budgets::MAX_MS));
        }
        if let Some(value) = cleanup_warmup {
            s.cleanup_warmup = Some(value);
        }
    })?;
    if let Some(key) = api_key.filter(|k| !k.trim().is_empty()) {
        crate::secrets::set_llm_key_for(&provider, Some(&key))?;
        // A new key supersedes any legacy plaintext value; a failed write
        // must surface instead of leaving the old key in the file (#687).
        crate::settings::update(&app, |s| s.postprocess_api_key = None)?;
    }
    if let Some(key) = fallback_api_key.filter(|k| !k.trim().is_empty()) {
        let fb_provider = fallback_provider
            .as_deref()
            .unwrap_or("openai")
            .trim()
            .to_ascii_lowercase();
        crate::secrets::set_llm_key_for(&fb_provider, Some(&key))?;
    }
    let _ = app.emit("settings-changed", ());
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn clear_llm_key(
    app: tauri::AppHandle,
    window: tauri::Window,
    provider: Option<String>,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let provider = provider
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| "custom".into());
    crate::secrets::set_llm_key_for(&provider, None)?;
    crate::settings::update(&app, |s| s.postprocess_api_key = None)?;
    let _ = app.emit("settings-changed", ());
    Ok(())
}

#[tauri::command]
pub fn get_theme(app: tauri::AppHandle) -> String {
    match crate::settings::load(&app).theme.as_deref() {
        Some("light") => "light".into(),
        _ => "dark".into(),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub fn set_theme(app: tauri::AppHandle, theme: String) -> Result<String, String> {
    let normalized = if theme == "light" { "light" } else { "dark" }.to_string();
    crate::settings::update(&app, |s| s.theme = Some(normalized.clone()))?;
    crate::apply_titlebar_theme(&app, normalized == "dark");
    let _ = app.emit("theme-changed", &normalized);
    Ok(normalized)
}

#[tauri::command]
pub fn get_ui_mode(app: tauri::AppHandle) -> String {
    match crate::settings::load(&app).ui_mode.as_deref() {
        Some("expert") => "expert".into(),
        _ => "simple".into(),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub fn set_ui_mode(app: tauri::AppHandle, mode: String) -> Result<String, String> {
    let normalized = if mode == "expert" { "expert" } else { "simple" }.to_string();
    crate::settings::update(&app, |s| s.ui_mode = Some(normalized.clone()))?;
    let _ = app.emit("ui-mode-changed", &normalized);
    Ok(normalized)
}

/// Interface locales shipped with the app (#137).
pub(crate) const UI_LANGUAGES: &[&str] =
    &["en", "ru", "zh", "hi", "es", "fr", "ar", "pt", "de", "ja"];

pub(crate) fn normalize_ui_language(code: &str) -> Option<String> {
    let lower = code.trim().to_ascii_lowercase();
    let base = lower.split(['-', '_']).next().unwrap_or_default();
    UI_LANGUAGES.contains(&base).then(|| base.to_string())
}

#[tauri::command]
pub fn get_ui_language(app: tauri::AppHandle) -> String {
    crate::settings::load(&app)
        .ui_language
        .and_then(|code| normalize_ui_language(&code))
        .unwrap_or_else(|| "auto".into())
}

/// Persist the interface language (None = follow the system) and notify every
/// open window plus the tray menu (#137 / #131).
pub(crate) fn apply_ui_language(
    app: &tauri::AppHandle,
    language: Option<String>,
) -> Result<(), String> {
    let normalized = match language {
        Some(code) => Some(normalize_ui_language(&code).ok_or("unsupported ui language")?),
        None => None,
    };
    let stored = normalized.clone();
    crate::settings::update(app, |s| s.ui_language = stored)?;
    let effective = normalized.unwrap_or_else(|| "auto".into());
    let _ = app.emit("ui-language-changed", &effective);
    crate::tray::refresh_menu(app);
    log::info!("ui language: {effective}");
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn set_ui_language(app: tauri::AppHandle, language: Option<String>) -> Result<(), String> {
    apply_ui_language(&app, language)
}

#[derive(Serialize, Clone)]
pub struct VocabSuggestion {
    pub word: String,
    pub count: u32,
}

const STOPWORDS: &[&str] = &[
    "и",
    "в",
    "во",
    "не",
    "что",
    "он",
    "на",
    "я",
    "с",
    "со",
    "как",
    "а",
    "то",
    "все",
    "она",
    "так",
    "его",
    "но",
    "да",
    "ты",
    "к",
    "у",
    "же",
    "вы",
    "за",
    "бы",
    "по",
    "только",
    "ее",
    "мне",
    "было",
    "вот",
    "от",
    "меня",
    "еще",
    "нет",
    "о",
    "из",
    "ему",
    "теперь",
    "когда",
    "даже",
    "ну",
    "вдруг",
    "ли",
    "если",
    "уже",
    "или",
    "ни",
    "быть",
    "был",
    "него",
    "до",
    "вас",
    "нибудь",
    "опять",
    "уж",
    "вам",
    "ведь",
    "там",
    "потом",
    "себя",
    "ничего",
    "ей",
    "может",
    "они",
    "тут",
    "где",
    "есть",
    "надо",
    "ней",
    "для",
    "мы",
    "тебя",
    "их",
    "чем",
    "была",
    "сам",
    "чтоб",
    "без",
    "будто",
    "чего",
    "раз",
    "тоже",
    "себе",
    "под",
    "будет",
    "ж",
    "тогда",
    "кто",
    "этот",
    "того",
    "потому",
    "этого",
    "какой",
    "совсем",
    "ним",
    "здесь",
    "этом",
    "один",
    "почти",
    "мой",
    "тем",
    "чтобы",
    "нее",
    "сейчас",
    "были",
    "куда",
    "зачем",
    "сказать",
    "всех",
    "никогда",
    "сегодня",
    "можно",
    "при",
    "наконец",
    "два",
    "об",
    "другой",
    "хоть",
    "после",
    "над",
    "больше",
    "тот",
    "через",
    "эти",
    "нас",
    "про",
    "всего",
    "них",
    "какая",
    "много",
    "разве",
    "три",
    "эту",
    "моя",
    "впрочем",
    "хорошо",
    "свою",
    "этой",
    "перед",
    "иногда",
    "лучше",
    "чуть",
    "том",
    "нельзя",
    "такой",
    "им",
    "более",
    "всегда",
    "конечно",
    "всю",
    "между",
    "the",
    "a",
    "an",
    "and",
    "or",
    "but",
    "if",
    "then",
    "than",
    "that",
    "this",
    "these",
    "those",
    "is",
    "are",
    "was",
    "were",
    "be",
    "been",
    "being",
    "have",
    "has",
    "had",
    "do",
    "does",
    "did",
    "will",
    "would",
    "can",
    "could",
    "should",
    "may",
    "might",
    "must",
    "i",
    "you",
    "he",
    "she",
    "it",
    "we",
    "they",
    "me",
    "him",
    "her",
    "us",
    "them",
    "my",
    "your",
    "his",
    "their",
    "our",
    "its",
    "of",
    "to",
    "in",
    "on",
    "at",
    "for",
    "with",
    "by",
    "from",
    "as",
    "not",
    "no",
    "yes",
    "so",
    "just",
    "very",
    "too",
    "also",
    "there",
    "here",
    "what",
    "which",
    "who",
    "whom",
    "when",
    "where",
    "why",
    "how",
    "all",
    "any",
    "some",
    "more",
    "most",
    "other",
    "into",
];

#[tauri::command]
pub async fn get_vocabulary_suggestions(
    app: tauri::AppHandle,
    limit: usize,
) -> Vec<VocabSuggestion> {
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || vocabulary_suggestions_impl(app2, limit))
        .await
        .unwrap_or_default()
}

fn vocabulary_suggestions_impl(app: tauri::AppHandle, limit: usize) -> Vec<VocabSuggestion> {
    use std::collections::{HashMap, HashSet};
    let Ok(dir) = app.path().app_data_dir() else {
        return Vec::new();
    };
    // Scan off the main thread and read at most the tail budget of the
    // history file (audit 0.1.112). The shared reader skips a malformed line
    // or invalid UTF-8 in the tail instead of hiding every suggestion (#720).
    const SCAN_BUDGET: u64 = 8 * 1024 * 1024;
    let recent = crate::history::read_recent_entries(&dir.join("history.jsonl"), SCAN_BUDGET);
    let s = crate::settings::load(&app);
    let mut known: HashSet<String> = HashSet::new();
    for w in s.custom_words.unwrap_or_default() {
        known.insert(w.to_lowercase());
    }
    for w in s.dismissed_words.unwrap_or_default() {
        known.insert(w.to_lowercase());
    }
    let mut counts: HashMap<String, u32> = HashMap::new();
    let mut proper: HashMap<String, u32> = HashMap::new();
    for entry in &recent {
        let text = entry.text.as_str();
        let mut sentence_start = true;
        for raw in text.split_whitespace() {
            let core = raw.trim_matches(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'));
            let ends_sentence = raw.ends_with('.')
                || raw.ends_with('!')
                || raw.ends_with('?')
                || raw.ends_with('…');
            let len = core.chars().count();
            if !(3..=32).contains(&len) || core.chars().all(|c| c.is_ascii_digit()) {
                sentence_start = ends_sentence;
                continue;
            }
            let lower = core.to_lowercase();
            let start = sentence_start;
            sentence_start = ends_sentence;
            if known.contains(&lower) || STOPWORDS.contains(&lower.as_str()) {
                continue;
            }
            *counts.entry(core.to_string()).or_insert(0) += 1;
            let first = core.chars().next().unwrap_or(' ');
            let has_upper = core.chars().any(|c| c.is_ascii_uppercase());
            let has_lower = core.chars().any(|c| c.is_ascii_lowercase());
            let mixed_latin = has_upper && has_lower;
            if (!start && first.is_uppercase()) || mixed_latin {
                *proper.entry(core.to_string()).or_insert(0) += 1;
            }
        }
    }
    let mut out: Vec<VocabSuggestion> = counts
        .into_iter()
        .filter_map(|(word, count)| {
            let p = *proper.get(&word).unwrap_or(&0);
            if count >= 2 && p >= 2 && p * 2 >= count {
                Some(VocabSuggestion { word, count })
            } else {
                None
            }
        })
        .collect();
    out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.word.cmp(&b.word)));
    out.truncate(limit.min(50));
    out
}

#[tauri::command(rename_all = "snake_case")]
pub fn dismiss_vocabulary_suggestion(app: tauri::AppHandle, word: String) -> Result<(), String> {
    let w = word.trim().to_string();
    crate::settings::update(&app, |s| {
        let mut list = s.dismissed_words.take().unwrap_or_default();
        if !w.is_empty() && !list.iter().any(|x| x.eq_ignore_ascii_case(&w)) {
            list.push(w);
        }
        s.dismissed_words = Some(list);
    })
}

/// Run the cleanup "fix" assistant over the latest dictation and store
/// the corrected text back in History. Used by the tray menu.
pub fn fix_last_dictation_impl(app: &tauri::AppHandle) -> Result<String, String> {
    let Some((id, text)) = crate::history::latest_source_entry(app) else {
        return Err(crate::command_mode::no_recent_dictations(app));
    };
    crate::local_llm::ensure_started(app)?;
    let s = crate::settings::load(app);
    let target = s.translate_to.clone().unwrap_or_else(|| "en".into());
    let fixed = crate::assistant::transform(&text, "fix", &target, 0, &s)?;
    crate::history::apply_assistant_text(app, &id, &fixed, "fix")?;
    let _ = app.emit("history-updated", ());
    Ok(fixed)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn assistant_transform(
    app: tauri::AppHandle,
    text: String,
    action: String,
    target_language: Option<String>,
    variant: Option<u32>,
) -> Result<String, String> {
    let s = crate::settings::load(&app);
    let target = target_language
        .filter(|t| !t.trim().is_empty())
        .or_else(|| s.translate_to.clone())
        .unwrap_or_else(|| "en".into());
    let variant = variant.unwrap_or(0);
    tauri::async_runtime::spawn_blocking(move || {
        crate::assistant::transform(&text, &action, &target, variant, &s)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn assistant_insert(app: tauri::AppHandle, text: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.hide();
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
        crate::paste::paste_transcript(&app, &text, 0);
    })
    .await
    .map_err(|e| format!("join: {e}"))?;
    Ok(())
}

#[tauri::command]
pub async fn get_compute_info(app: tauri::AppHandle) -> serde_json::Value {
    use transcribe_cpp::Backend;
    let s = crate::settings::load(&app);
    let registered = crate::enumerate_devices();
    let selected = s.compute_device.clone();
    let device_available = selected
        .as_deref()
        .map(|key| {
            registered
                .iter()
                .any(|d| crate::compute::device_key(d) == key)
        })
        .unwrap_or(true);
    let devices: Vec<serde_json::Value> = registered
        .iter()
        .map(|d| {
            serde_json::json!({
                "key": crate::compute::device_key(d),
                "name": d.name,
                "kind": d.kind,
                "description": d.description,
                "device_type": format!("{:?}", d.device_type),
                "memory_total": d.memory_total,
                "memory_free": d.memory_free,
                "selectable": crate::compute::backend_name_for_kind(&d.kind)
                    .map(|name| name != "cpu")
                    .unwrap_or(false),
            })
        })
        .collect();
    let cuda_blocked_reason = crate::cuda_compat::backend_block_reason();
    serde_json::json!({
        "backend": s.compute_backend.unwrap_or_else(|| "auto".into()),
        "device": selected,
        "device_available": device_available,
        "devices": devices,
        "cuda_blocked_reason": cuda_blocked_reason,
        "available": {
            "cpu": transcribe_cpp::backend_available(Backend::Cpu),
            "vulkan": transcribe_cpp::backend_available(Backend::Vulkan),
            "cuda": transcribe_cpp::backend_available(Backend::Cuda),
            "metal": transcribe_cpp::backend_available(Backend::Metal),
            "rocm": transcribe_cpp::backend_available(Backend::Rocm),
        }
    })
}

#[tauri::command(rename_all = "snake_case")]
pub fn set_compute_backend(app: tauri::AppHandle, backend: String) -> Result<(), String> {
    let normalized = match backend.as_str() {
        "cpu" => "cpu",
        "vulkan" => "vulkan",
        "cuda" => "cuda",
        "metal" => "metal",
        "rocm" => "rocm",
        _ => "auto",
    };
    if normalized == "cuda" {
        if let Some(reason) = crate::cuda_compat::backend_block_reason() {
            return Err(reason);
        }
    }
    crate::settings::update(&app, |s| {
        s.compute_backend = Some(normalized.to_string());
        // An exact device is only meaningful for its own backend; "auto" and
        // "cpu" revert to the backend policy (#139).
        if normalized == "auto" || normalized == "cpu" {
            s.compute_device = None;
        } else if let Some(key) = s.compute_device.as_deref() {
            let matches = crate::compute::resolve_device(key)
                .and_then(|d| {
                    crate::compute::backend_name_for_kind(&d.kind).map(|b| b == normalized)
                })
                .unwrap_or(false);
            if !matches {
                s.compute_device = None;
            }
        }
    })?;
    let _ = app.emit("settings-changed", ());
    Ok(())
}

/// Pin inference to an exact GPU by its stable device key (#139). Passing
/// `None` returns to the backend's automatic device policy.
#[tauri::command(rename_all = "snake_case")]
pub fn set_compute_device(app: tauri::AppHandle, device: Option<String>) -> Result<(), String> {
    let key = device.filter(|v| !v.trim().is_empty());
    if let Some(key) = key.as_deref() {
        crate::init_backends_safe();
        let found = crate::compute::resolve_device(key).ok_or("compute device not found")?;
        let backend = crate::compute::backend_name_for_kind(&found.kind)
            .ok_or("compute device is not selectable")?;
        if backend == "cuda" {
            if let Some(reason) = crate::cuda_compat::backend_block_reason() {
                return Err(reason);
            }
        }
        crate::settings::update(&app, |s| {
            s.compute_device = Some(crate::compute::device_key(&found));
            s.compute_backend = Some(backend.to_string());
        })?;
    } else {
        crate::settings::update(&app, |s| s.compute_device = None)?;
    }
    let _ = app.emit("settings-changed", ());
    Ok(())
}

/// Studio action: clear the GPU quarantine so the next model load tries the
/// GPU backend again (#405).
#[tauri::command(rename_all = "snake_case")]
pub fn reset_gpu_quarantine(window: tauri::Window) -> Result<(), String> {
    crate::require_studio(&window)?;
    crate::gpu_quarantine::clear();
    Ok(())
}

/// Open the folder holding `path` with the file selected on Windows and macOS;
/// on Linux the folder itself opens (#399). Studio-gated: the path always
/// comes from a finished file job, and a stray JS call must not spawn Explorer.
#[tauri::command(rename_all = "snake_case")]
pub fn reveal_path(window: tauri::Window, path: String) -> Result<(), String> {
    crate::require_studio(&window)?;
    let mut file = std::path::PathBuf::from(&path);
    if let Ok(canonical) = file.canonicalize() {
        file = canonical;
    }
    if !file.is_file() {
        return Err("path is not a file".into());
    }
    crate::paths::reveal_path(&file).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::{
        insertion_whitelist_display, keep_model_loaded_default_for, normalize_on_unverifiable,
        parse_insertion_whitelist, preview_counts, studio_only, window_is_studio,
        KEEP_MODEL_LOADED_MIN_RAM_BYTES,
    };
    use crate::wordbook::{
        PortableDictionary, PortableReplacement, PortableSnippet, PortableTerm, PORTABLE_FORMAT,
        PORTABLE_VERSION,
    };

    #[test]
    fn the_flyout_cannot_change_studio_only_output_fields() {
        // #654 opened set_output_prefs to the flyout for its translation
        // toggle. The hook sends every field, so the sensitive ones must be
        // dropped there rather than refused: a payload cannot arm a fallback
        // program or relax the insertion checks from the flyout.
        // The rule "which window is Studio" is tested here as well (#761),
        // so a change to the label check cannot pass silently.
        assert!(window_is_studio("studio"));
        assert!(!window_is_studio("flyout"));
        assert!(!window_is_studio("picker"));
        assert!(!window_is_studio("Studio"));
        assert_eq!(
            studio_only(window_is_studio("flyout"), Some("cmd.exe")),
            None
        );
        assert_eq!(
            studio_only(window_is_studio("studio"), Some("cmd.exe")),
            Some("cmd.exe")
        );
        assert_eq!(studio_only(false, Some("cmd.exe")), None);
        assert_eq!(studio_only(false, Some(false)), None);
        assert_eq!(studio_only(true, Some("cmd.exe")), Some("cmd.exe"));
        assert_eq!(studio_only(true, None::<String>), None);
    }

    #[test]
    fn preview_counts_splits_new_and_existing_items() {
        let current = PortableDictionary {
            format: PORTABLE_FORMAT.into(),
            version: PORTABLE_VERSION,
            terms: vec![PortableTerm {
                term: "Docker".into(),
                sounds_like: vec!["докер".into()],
            }],
            replacements: vec![],
            fillers: vec!["э".into()],
            dismissed: vec![],
            snippets: vec![PortableSnippet {
                trigger: "подпись".into(),
                replacement: "С уважением".into(),
            }],
            prompts: vec![],
        };
        let incoming = PortableDictionary {
            format: PORTABLE_FORMAT.into(),
            version: PORTABLE_VERSION,
            terms: vec![
                PortableTerm {
                    term: "docker".into(),
                    sounds_like: vec!["доккер".into()],
                },
                PortableTerm {
                    term: "Kubernetes".into(),
                    sounds_like: vec![],
                },
            ],
            replacements: vec![PortableReplacement {
                heard: "конфиг".into(),
                write: "config.yaml".into(),
            }],
            fillers: vec!["э".into(), "ну".into()],
            dismissed: vec![],
            snippets: vec![PortableSnippet {
                trigger: "ПОДПИСЬ".into(),
                replacement: "Другое".into(),
            }],
            prompts: vec![],
        };
        assert_eq!(preview_counts(&current, &incoming), (3, 3));
    }

    #[test]
    fn keep_model_loaded_default_follows_ram() {
        let gib = 1u64 << 30;
        assert!(keep_model_loaded_default_for(Some(8 * gib)));
        assert!(keep_model_loaded_default_for(Some(64 * gib)));
        assert!(!keep_model_loaded_default_for(Some(8 * gib - 1)));
        assert!(!keep_model_loaded_default_for(Some(4 * gib)));
        // Unknown RAM falls back to freeing the memory after idle time.
        assert!(!keep_model_loaded_default_for(None));
        assert_eq!(KEEP_MODEL_LOADED_MIN_RAM_BYTES, 8 << 30);
    }

    #[test]
    fn insertion_prefs_parse_whitelist_and_fallback() {
        assert_eq!(
            parse_insertion_whitelist(" Edit, RichEdit20W;edit "),
            Some(vec!["edit".to_string(), "richedit20w".to_string()])
        );
        assert_eq!(parse_insertion_whitelist("  "), None);
        assert_eq!(normalize_on_unverifiable("Panel"), "panel");
        assert_eq!(normalize_on_unverifiable("block"), "block");
        assert_eq!(normalize_on_unverifiable("bogus"), "clipboard");
        let settings = crate::settings::Settings::default();
        assert_eq!(
            insertion_whitelist_display(&settings),
            "edit, richedit20w, richedit50w"
        );
    }
}
