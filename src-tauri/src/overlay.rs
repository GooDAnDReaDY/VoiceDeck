//! Overlay "island" controller: positions the transparent window on the
//! monitor under the cursor and drives its visibility from state events.
//! The window is click-through and never takes focus (DESIGN.md); cancel
//! is Esc / hotkey during a session.

use serde::Serialize;
use tauri::{Emitter, LogicalSize, Manager, PhysicalPosition};

/// Localized island text for backend-driven states: the overlay window
/// has no i18n runtime, so the backend resolves the language.
pub fn localized_message(app: &tauri::AppHandle, ru: &str, en: &str) -> String {
    let lang = crate::settings::load(app).ui_language.unwrap_or_else(|| {
        sys_locale::get_locale()
            .unwrap_or_else(|| "en".into())
            .to_ascii_lowercase()
            .split(['-', '_'])
            .next()
            .unwrap_or("en")
            .to_string()
    });
    if lang == "ru" {
        ru.to_string()
    } else {
        en.to_string()
    }
}

/// The known causes behind a backend error, as (RU, EN). `None` means the
/// technical message is all there is.
pub(crate) fn error_cause(error: &str) -> Option<(&'static str, &'static str)> {
    let lower = error.to_lowercase();
    if lower.contains("no model loaded") {
        Some((
            "Модель не загружена — выберите её в Studio",
            "No model loaded — choose one in Studio",
        ))
    } else if lower.contains("decoder_stalled") || lower.contains("stopped responding") {
        Some((
            "Распознаватель перестал отвечать — движок перезапущен, повторите",
            "The recognizer stopped responding — the engine was restarted, try again",
        ))
    } else if lower.contains("model load")
        || lower.contains("failed to load")
        || lower.contains("load model")
    {
        Some((
            "Не удалось загрузить модель распознавания",
            "The speech model could not be loaded",
        ))
    } else if lower.contains("microphone")
        || lower.contains("no capture device")
        || lower.contains("device in use")
        || (lower.contains("device") && lower.contains("fail"))
    {
        Some((
            "Не удалось начать запись с микрофона",
            "Could not start recording from the microphone",
        ))
    } else if lower.contains("timed out") || lower.contains("timeout") {
        Some((
            "Распознавание заняло слишком много времени",
            "Recognition took too long",
        ))
    } else if lower.contains("only part of the text") {
        Some((
            "Вставлена только часть текста",
            "Only part of the text was inserted",
        ))
    } else if lower.contains("нет недавних диктовок") || lower.contains("no recent dictations")
    {
        Some(("Нет недавних диктовок", "No recent dictations"))
    } else if lower.contains("ctrl+v") {
        Some((
            "Не удалось вставить текст — скопируйте его из окна вставки",
            "Could not insert the text — copy it from the paste window",
        ))
    } else if lower.contains("clipboard is busy") {
        Some((
            "Буфер обмена занят другим приложением — повторите",
            "The clipboard is busy with another app — try again",
        ))
    } else {
        None
    }
}

/// A backend error as the island shows it (#441): a known cause is named
/// in the UI language, anything else stays as it is. The log keeps the
/// technical detail either way.
pub fn localized_error(app: &tauri::AppHandle, error: &str) -> String {
    match error_cause(error) {
        Some((ru, en)) => localized_message(app, ru, en),
        None => error.to_string(),
    }
}

#[derive(Serialize, Clone)]
pub struct OverlayState {
    pub state: String,
    pub chars: Option<u64>,
    pub msg: Option<String>,
    /// Normalized island scale key (#401); the overlay mirrors it in CSS.
    pub island_scale: String,
    /// Transcription progress in percent (0..=99) while transcribing (#470).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<u8>,
}

/// Show the island centered horizontally on the cursor's monitor,
/// bottom-aligned with a taskbar clearance.
fn show_centered(app: &tauri::AppHandle) -> Result<(), String> {
    let win = app
        .get_webview_window("overlay")
        .ok_or("overlay window missing")?;
    // Native live input and the experimental preview need a wider pill with
    // room for one line of tentative text.
    let settings = crate::settings::load(app);
    let native_live = settings.streaming_dictation.unwrap_or(false)
        && settings
            .active_model
            .as_deref()
            .map(crate::engine_manager::model_supports_streaming)
            .unwrap_or(false);
    let preview = native_live
        || (settings.experimental_enabled.unwrap_or(false)
            && settings.stream_preview.unwrap_or(false));
    // Scale the pill for low vision and RSI setups (#401): the window and the
    // CSS inside it both follow the same multiplier.
    let scale = crate::settings::island_scale_factor(settings.island_scale.as_deref());
    let size = if preview {
        LogicalSize::new(360.0 * scale, 64.0 * scale)
    } else {
        LogicalSize::new(142.0 * scale, 52.0 * scale)
    };
    let _ = win.set_size(size);
    let cursor = app
        .cursor_position()
        .map_err(|e| format!("cursor pos: {e}"))?;
    let monitors = app
        .available_monitors()
        .map_err(|e| format!("monitors: {e}"))?;
    let monitor = monitors
        .into_iter()
        .find(|m| {
            let pos = m.position();
            let size = m.size();
            cursor.x >= pos.x as f64
                && cursor.x < pos.x as f64 + size.width as f64
                && cursor.y >= pos.y as f64
                && cursor.y < pos.y as f64 + size.height as f64
        })
        .or_else(|| app.primary_monitor().ok().flatten())
        .ok_or("no monitor")?;
    let mpos = monitor.position();
    let msize = monitor.size();
    let win_size = win.outer_size().map_err(|e| format!("win size: {e}"))?;
    let x = mpos.x as f64 + (msize.width as f64 - win_size.width as f64) / 2.0;
    let top = settings.island_position.as_deref() == Some("top");
    let margin = settings.island_margin_px.unwrap_or(52).min(500) as f64;
    let y = if top {
        mpos.y as f64 + margin
    } else {
        mpos.y as f64 + msize.height as f64 - win_size.height as f64 - margin
    };
    win.set_position(PhysicalPosition::new(x as i32, y as i32))
        .map_err(|e| format!("set position: {e}"))?;
    // Show without stealing focus (MeetThink pattern): the user must keep
    // typing into their app while the island is visible. The island stays
    // non-focusable and click-through for its whole lifetime: a click on it
    // would otherwise move focus away from the dictation target and the next
    // paste would land in the webview.
    let _ = win.set_focusable(false);
    let _ = win.set_ignore_cursor_events(true);
    win.show().map_err(|e| format!("show: {e}"))?;
    Ok(())
}

fn hide(app: &tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("overlay") {
        let _ = win.hide();
    }
}

/// Drive island visibility from lifecycle events; payload mirrors the
/// frontend state machine (recording | transcribing | done | error | hidden).
///
/// Window operations dispatch to the main thread and block until it
/// processes them. Callers include the global-hotkey handler which runs ON
/// the main thread - calling this synchronously there would deadlock, so
/// every state change is applied on a short-lived worker thread instead.
pub fn set_state(app: &tauri::AppHandle, state: &str, chars: Option<u64>, msg: Option<&str>) {
    emit_state(app, state, chars, msg, None);
}

/// Update the transcribing island with a chunk-progress percentage (#470).
pub fn set_transcribing_progress(app: &tauri::AppHandle, percent: u8) {
    emit_state(app, "transcribing", None, None, Some(percent.min(99)));
}

fn emit_state(
    app: &tauri::AppHandle,
    state: &str,
    chars: Option<u64>,
    msg: Option<&str>,
    progress: Option<u8>,
) {
    // Island display is enabled by default. It can be disabled in settings or
    // at runtime with VOICEDECK_ISLAND=0 (e.g. while diagnosing WebView2).
    let settings = crate::settings::load(app);
    let configured = settings.overlay_enabled.unwrap_or(true);
    let island_scale =
        crate::settings::normalize_island_scale(settings.island_scale.as_deref()).to_string();
    let enabled = configured
        && crate::wayland::island_enabled()
        && std::env::var("VOICEDECK_ISLAND")
            .map(|v| v != "0")
            .unwrap_or(true);
    if configured && !enabled && crate::wayland::is_wayland() {
        log::debug!(
            "overlay: island is hidden on Wayland; set VOICEDECK_WAYLAND_ISLAND=1 to opt in"
        );
    }
    if !enabled {
        let _ = app.emit(
            "overlay-state",
            OverlayState {
                state: state.to_string(),
                chars,
                msg: msg.map(|m| m.to_string()),
                island_scale,
                progress,
            },
        );
        return;
    }
    let app = app.clone();
    let state = state.to_string();
    let msg = msg.map(|m| m.to_string());
    std::thread::spawn(move || {
        let payload = OverlayState {
            state: state.clone(),
            chars,
            msg: msg.clone(),
            island_scale,
            progress,
        };
        match state.as_str() {
            "recording" => {
                crate::translation::hide(&app);
                if show_centered(&app).is_err() {
                    log::warn!("overlay positioning failed; showing at default position");
                    if let Some(win) = app.get_webview_window("overlay") {
                        let _ = win.set_focusable(false);
                        let _ = win.set_ignore_cursor_events(true);
                        let _ = win.show();
                    }
                }
            }
            "hidden" => hide(&app),
            _ => {}
        }
        if let Some(win) = app.get_webview_window("overlay") {
            log::info!(
                "overlay state={} visible={:?}",
                state,
                win.is_visible().unwrap_or(false)
            );
        }
        let _ = app.emit("overlay-state", payload);
    });
}

#[tauri::command]
pub fn overlay_hide(app: tauri::AppHandle) {
    hide(&app);
}
