//! Live editable streaming panel (#568).
//!
//! When `live_editor` is enabled, streaming dictation does not type directly
//! into the target field. It shows the draft in the preview window, keeps
//! manual edits pinned through `reconcile::Manuscript`, and delivers the
//! final edited text when the user confirms. Ambiguous ASR revisions switch
//! to a review prompt instead of overwriting the user's text.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, LogicalSize, Manager};

use crate::reconcile::Manuscript;

const WAIT_TIMEOUT: Duration = Duration::from_secs(120);
const EDITOR_WIDTH: f64 = 620.0;
const EDITOR_HEIGHT: f64 = 360.0;

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct LiveEditorPayload {
    pub text: String,
    /// recording | done
    pub status: String,
    pub review: bool,
    pub suggestion: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LiveEditorAction {
    Insert,
    Cancel,
}

struct Buffer {
    text: String,
    pending_edit: Option<String>,
    final_text: Option<String>,
    status: String,
    review: bool,
    suggestion: Option<String>,
    tx: Option<Sender<LiveEditorAction>>,
}

#[derive(Default)]
pub struct LiveEditorState {
    buffer: Mutex<Option<Buffer>>,
    last: Mutex<Option<LiveEditorPayload>>,
}

fn publish_show(app: &AppHandle, payload: LiveEditorPayload) {
    let state = app.state::<LiveEditorState>();
    if let Ok(mut last) = state.last.lock() {
        *last = Some(payload.clone());
    }
    if let Some(win) = app.get_webview_window("preview") {
        let _ = win.set_size(LogicalSize::new(EDITOR_WIDTH, EDITOR_HEIGHT));
        let _ = crate::preview::position_bottom_right(app, &win);
        let _ = win.show();
        let _ = win.set_focus();
    }
    let _ = app.emit("live-editor-show", payload);
}

fn publish_update(
    app: &AppHandle,
    text: String,
    status: &str,
    review: bool,
    suggestion: Option<String>,
) -> bool {
    let state = app.state::<LiveEditorState>();
    let payload = {
        let Ok(mut guard) = state.buffer.lock() else {
            return false;
        };
        let Some(buffer) = guard.as_mut() else {
            return false;
        };
        // A user edit that arrived while we were computing must win; it will
        // be reconciled on the next loop iteration instead of being clobbered.
        if buffer.pending_edit.is_some() {
            return false;
        }
        buffer.text = text.clone();
        buffer.status = status.to_string();
        buffer.review = review;
        buffer.suggestion = suggestion.clone();
        LiveEditorPayload {
            text,
            status: status.to_string(),
            review,
            suggestion,
        }
    };
    if let Ok(mut last) = state.last.lock() {
        *last = Some(payload.clone());
    }
    let _ = app.emit("live-editor-update", payload);
    true
}

/// Abort a waiting editor session from a global cancel hotkey / watchdog.
pub(crate) fn cancel_active(app: &AppHandle) {
    let state = app.state::<LiveEditorState>();
    let Ok(guard) = state.buffer.lock() else {
        return;
    };
    if let Some(buffer) = guard.as_ref() {
        if let Some(tx) = buffer.tx.as_ref() {
            let _ = tx.send(LiveEditorAction::Cancel);
        }
    }
}

/// Hidden/cleared editor window on abort or after delivery.
pub(crate) fn close(app: &AppHandle) {
    let state = app.state::<LiveEditorState>();
    if let Ok(mut guard) = state.buffer.lock() {
        *guard = None;
    }
    if let Some(win) = app.get_webview_window("preview") {
        let _ = win.hide();
        let _ = win.set_size(LogicalSize::new(520.0, 260.0));
    }
}

/// One streaming session's editor state. The streaming worker owns this; the
/// UI sends edits through the shared `LiveEditorState`.
pub(crate) struct EditorSession {
    app: AppHandle,
    manuscript: Manuscript,
    rx: Receiver<LiveEditorAction>,
    active: bool,
}

impl EditorSession {
    pub(crate) fn start(app: &AppHandle, tail_words: usize) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let state = app.state::<LiveEditorState>();
        {
            let mut guard = state
                .buffer
                .lock()
                .map_err(|_| "live editor state poisoned".to_string())?;
            *guard = Some(Buffer {
                text: String::new(),
                pending_edit: None,
                final_text: None,
                status: "recording".into(),
                review: false,
                suggestion: None,
                tx: Some(tx),
            });
        }
        publish_show(
            app,
            LiveEditorPayload {
                text: String::new(),
                status: "recording".into(),
                review: false,
                suggestion: None,
            },
        );
        Ok(Self {
            app: app.clone(),
            manuscript: Manuscript::with_tail_words(tail_words),
            rx,
            active: true,
        })
    }

    fn sync_pending_edit(&mut self, app: &AppHandle) {
        let pending = {
            let state = app.state::<LiveEditorState>();
            let Ok(mut guard) = state.buffer.lock() else {
                return;
            };
            guard.as_mut().and_then(|buffer| buffer.pending_edit.take())
        };
        if let Some(edit) = pending {
            self.manuscript.edit(&edit);
        }
    }

    /// Feed a new raw streaming hypothesis; the reconciled draft is published
    /// to the editor panel.
    pub(crate) fn update(&mut self, app: &AppHandle, raw: &str) {
        self.sync_pending_edit(app);
        let display = self.manuscript.accept(raw);
        let review = self.manuscript.review();
        let suggestion = review.then(|| self.manuscript.raw().to_string());
        publish_update(app, display, "recording", review, suggestion);
    }

    /// Show the final draft and wait for Insert/Cancel from the panel.
    /// Returns the edited text to deliver, or None when cancelled. The preview
    /// window is hidden before this returns so focus can return to the target.
    pub(crate) fn finish(&mut self, app: &AppHandle, raw_final: &str) -> Option<String> {
        loop {
            self.sync_pending_edit(app);
            let display = self.manuscript.accept(raw_final);
            let review = self.manuscript.review();
            let suggestion = review.then(|| self.manuscript.raw().to_string());
            if publish_update(app, display, "done", review, suggestion) {
                break;
            }
        }
        let action = self
            .rx
            .recv_timeout(WAIT_TIMEOUT)
            .unwrap_or(LiveEditorAction::Insert);
        let result = match action {
            LiveEditorAction::Insert => {
                let state = app.state::<LiveEditorState>();
                let text = state
                    .buffer
                    .lock()
                    .ok()
                    .and_then(|guard| {
                        guard.as_ref().map(|buffer| {
                            buffer
                                .final_text
                                .clone()
                                .or_else(|| buffer.pending_edit.clone())
                                .unwrap_or_else(|| buffer.text.clone())
                        })
                    })
                    .unwrap_or_default();
                Some(text)
            }
            LiveEditorAction::Cancel => None,
        };
        self.active = false;
        close(app);
        result
    }

    pub(crate) fn abort(&mut self, app: &AppHandle) {
        self.active = false;
        close(app);
    }
}

impl Drop for EditorSession {
    fn drop(&mut self) {
        if self.active {
            // Panic/early return in the streaming worker: never leave the
            // editable window on screen without an owner.
            close(&self.app);
        }
    }
}

#[tauri::command]
pub fn live_editor_edit(
    window: tauri::Window,
    state: tauri::State<'_, LiveEditorState>,
    text: String,
) -> Result<(), String> {
    if window.label() != "preview" {
        return Err("live_editor_edit is only available to the preview window".into());
    }
    let mut guard = state
        .buffer
        .lock()
        .map_err(|_| "live editor state poisoned".to_string())?;
    if let Some(buffer) = guard.as_mut() {
        buffer.pending_edit = Some(text);
    }
    Ok(())
}

#[tauri::command]
pub fn live_editor_finish(
    window: tauri::Window,
    state: tauri::State<'_, LiveEditorState>,
    action: String,
    text: Option<String>,
) -> Result<(), String> {
    if window.label() != "preview" {
        return Err("live_editor_finish is only available to the preview window".into());
    }
    let action = match action.as_str() {
        "insert" => LiveEditorAction::Insert,
        "cancel" => LiveEditorAction::Cancel,
        other => return Err(format!("unknown live editor action: {other}")),
    };
    let sender = {
        let mut guard = state
            .buffer
            .lock()
            .map_err(|_| "live editor state poisoned".to_string())?;
        let Some(buffer) = guard.as_mut() else {
            return Err("no active live editor session".into());
        };
        if let Some(text) = text {
            buffer.final_text = Some(text);
        }
        buffer.tx.clone()
    };
    if let Some(tx) = sender {
        let _ = tx.send(action);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(text: &str, review: bool) -> LiveEditorPayload {
        LiveEditorPayload {
            text: text.into(),
            status: "recording".into(),
            review,
            suggestion: None,
        }
    }

    #[test]
    fn payload_serializes_status_and_review() {
        let value = serde_json::to_value(payload("hello", true)).expect("serialize");
        assert_eq!(value["text"], "hello");
        assert_eq!(value["status"], "recording");
        assert_eq!(value["review"], true);
        assert!(value["suggestion"].is_null());
    }
}
