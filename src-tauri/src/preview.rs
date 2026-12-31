//! Preview before insertion (#459): when cleanup or AI changed the
//! transcript, a small always-on-top window shows the corrected text and the
//! original, with "Insert corrected" (also the default on timeout) and
//! "Insert original". The dictation worker waits on a channel for the choice.

use std::sync::mpsc::{self, Sender};
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{Emitter, LogicalSize, Manager, PhysicalPosition};

pub(crate) const PREVIEW_TIMEOUT_MS: u64 = 8_000;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct PreviewPayload {
    pub original: String,
    pub corrected: String,
    pub timeout_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PreviewChoice {
    Corrected,
    Original,
    Cancel,
}

#[derive(Default)]
pub struct PreviewState {
    pending: Mutex<Option<Sender<PreviewChoice>>>,
    last: Mutex<Option<PreviewPayload>>,
}

fn parse_choice(raw: &str) -> Result<PreviewChoice, String> {
    match raw {
        "corrected" => Ok(PreviewChoice::Corrected),
        "original" => Ok(PreviewChoice::Original),
        "cancel" => Ok(PreviewChoice::Cancel),
        other => Err(format!("unknown preview choice: {other}")),
    }
}

pub(crate) fn position_bottom_right(
    app: &tauri::AppHandle,
    win: &tauri::WebviewWindow,
) -> Result<(), String> {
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

/// Ask the user which text to insert. Blocks the calling worker for at most
/// `PREVIEW_TIMEOUT_MS`; no answer inserts the corrected text.
pub(crate) fn request(app: &tauri::AppHandle, original: &str, corrected: &str) -> PreviewChoice {
    let payload = PreviewPayload {
        original: original.to_string(),
        corrected: corrected.to_string(),
        timeout_ms: PREVIEW_TIMEOUT_MS,
    };
    let (tx, rx) = mpsc::channel();
    {
        let state = app.state::<PreviewState>();
        if let Ok(mut pending) = state.pending.lock() {
            *pending = Some(tx);
        };
        if let Ok(mut last) = state.last.lock() {
            *last = Some(payload.clone());
        };
    }
    if let Some(win) = app.get_webview_window("preview") {
        let _ = win.set_size(LogicalSize::new(520.0, 260.0));
        let _ = position_bottom_right(app, &win);
        let _ = win.show();
        let _ = win.set_focus();
        let _ = app.emit("preview-show", payload);
    }
    let choice = rx
        .recv_timeout(Duration::from_millis(PREVIEW_TIMEOUT_MS))
        .unwrap_or(PreviewChoice::Corrected);
    {
        let state = app.state::<PreviewState>();
        if let Ok(mut pending) = state.pending.lock() {
            *pending = None;
        };
    }
    if let Some(win) = app.get_webview_window("preview") {
        let _ = win.hide();
    }
    choice
}

#[tauri::command]
pub fn preview_choose(
    window: tauri::Window,
    state: tauri::State<'_, PreviewState>,
    choice: String,
) -> Result<(), String> {
    if window.label() != "preview" {
        return Err("preview_choose is only available to the preview window".into());
    }
    let choice = parse_choice(&choice)?;
    let sender = state
        .pending
        .lock()
        .map_err(|_| "preview state poisoned".to_string())?
        .take();
    if let Some(tx) = sender {
        let _ = tx.send(choice);
    }
    Ok(())
}

#[tauri::command]
pub fn get_preview_display(state: tauri::State<'_, PreviewState>) -> Option<PreviewPayload> {
    state.last.lock().ok().and_then(|last| last.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choice_strings_map_to_the_three_outcomes() {
        assert_eq!(parse_choice("corrected"), Ok(PreviewChoice::Corrected));
        assert_eq!(parse_choice("original"), Ok(PreviewChoice::Original));
        assert_eq!(parse_choice("cancel"), Ok(PreviewChoice::Cancel));
        assert!(parse_choice("other").is_err());
    }
}
