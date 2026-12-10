//! Bilingual translation card: bottom-right, always-on-top window that shows
//! the source transcript and its translation after a dictation.

use std::sync::Mutex;

use serde::Serialize;
use tauri::{Emitter, Manager, PhysicalPosition};

#[derive(Serialize, Clone)]
pub struct TranslationPayload {
    pub source: String,
    pub translation: String,
}

#[derive(Default)]
pub struct TranslationState {
    last: Mutex<Option<TranslationPayload>>,
}

fn position_bottom_right(app: &tauri::AppHandle, win: &tauri::WebviewWindow) -> Result<(), String> {
    let cursor = app.cursor_position().ok();
    let monitors = app
        .available_monitors()
        .map_err(|e| format!("monitors: {e}"))?;
    let monitor = cursor
        .and_then(|cursor| {
            monitors.into_iter().find(|m| {
                let p = m.position();
                let s = m.size();
                cursor.x >= p.x as f64
                    && cursor.x < p.x as f64 + s.width as f64
                    && cursor.y >= p.y as f64
                    && cursor.y < p.y as f64 + s.height as f64
            })
        })
        .or_else(|| app.primary_monitor().ok().flatten())
        .ok_or("no monitor")?;
    let mpos = monitor.position();
    let msize = monitor.size();
    let win_size = win.outer_size().map_err(|e| format!("win size: {e}"))?;
    let x = mpos.x + msize.width as i32 - win_size.width as i32 - 24;
    let y = mpos.y + msize.height as i32 - win_size.height as i32 - 64;
    win.set_position(PhysicalPosition::new(x, y))
        .map_err(|e| format!("set position: {e}"))?;
    Ok(())
}

pub fn show(app: &tauri::AppHandle, source: &str, translation: &str) {
    let payload = TranslationPayload {
        source: source.to_string(),
        translation: translation.to_string(),
    };
    if let Ok(mut last) = app.state::<TranslationState>().last.lock() {
        *last = Some(payload.clone());
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let Some(win) = app.get_webview_window("translation") else {
            return;
        };
        let _ = position_bottom_right(&app, &win);
        let _ = win.set_focusable(false);
        let _ = win.show();
        let _ = win.set_focusable(true);
        let _ = app.emit("translation-display", payload);
    });
}

pub fn hide(app: &tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("translation") {
        let _ = win.hide();
    }
}

#[tauri::command]
pub fn translation_hide(app: tauri::AppHandle) {
    hide(&app);
}

#[tauri::command]
pub fn get_translation_display(
    state: tauri::State<'_, TranslationState>,
) -> Option<TranslationPayload> {
    state.last.lock().ok().and_then(|p| p.clone())
}
