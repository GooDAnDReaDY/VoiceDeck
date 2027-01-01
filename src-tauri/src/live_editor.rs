//! Live editable streaming panel (#568).
//!
//! When `live_editor` is enabled, streaming dictation does not type directly
//! into the target field. It shows the draft in the preview window, keeps
//! manual edits pinned through `reconcile::Manuscript`, and delivers the
//! final edited text when the user confirms. Ambiguous ASR revisions switch
//! to a review prompt instead of overwriting the user's text.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, LogicalSize, Manager};

use crate::reconcile::Manuscript;

/// Poll interval while waiting for the user to insert or cancel. There is no
/// automatic insert timeout: a detached streaming thread must never paste into
/// a target window without an explicit confirmation.
const FINISH_POLL: Duration = Duration::from_millis(200);
const EDITOR_WIDTH: f64 = 620.0;
const EDITOR_HEIGHT: f64 = 360.0;
static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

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
    id: u64,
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
    session_id: u64,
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
        if buffer.id != session_id {
            return false;
        }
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

/// True while a live editor draft is open (recording or waiting for
/// Insert/Cancel). Blocks new dictation and update installation.
pub(crate) fn is_active(app: &AppHandle) -> bool {
    let state = app.state::<LiveEditorState>();
    state
        .buffer
        .lock()
        .map(|guard| guard.is_some())
        .unwrap_or(false)
}

fn preview_visible(app: &AppHandle) -> bool {
    app.get_webview_window("preview")
        .and_then(|win| win.is_visible().ok())
        .unwrap_or(false)
}

/// Hidden/cleared editor window on abort or after delivery. Only the session
/// that owns the buffer may clear it, so a detached old streaming thread can
/// never close a newer editor panel.
fn close_session(app: &AppHandle, session_id: u64) {
    let state = app.state::<LiveEditorState>();
    let mut cleared = false;
    if let Ok(mut guard) = state.buffer.lock() {
        if guard.as_ref().is_some_and(|buffer| buffer.id == session_id) {
            *guard = None;
            cleared = true;
        }
    }
    if cleared {
        if let Some(win) = app.get_webview_window("preview") {
            let _ = win.hide();
            let _ = win.set_size(LogicalSize::new(520.0, 260.0));
        }
    }
}

/// One streaming session's editor state. The streaming worker owns this; the
/// UI sends edits through the shared `LiveEditorState`.
pub(crate) struct EditorSession {
    app: AppHandle,
    id: u64,
    manuscript: Manuscript,
    rx: Receiver<LiveEditorAction>,
    pending_action: Option<LiveEditorAction>,
    active: bool,
}

impl EditorSession {
    pub(crate) fn start(app: &AppHandle, tail_words: usize) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
        let state = app.state::<LiveEditorState>();
        {
            let mut guard = state
                .buffer
                .lock()
                .map_err(|_| "live editor state poisoned".to_string())?;
            if guard.is_some() {
                return Err("live editor session already active".into());
            }
            *guard = Some(Buffer {
                id,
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
            id,
            manuscript: Manuscript::with_tail_words(tail_words),
            rx,
            pending_action: None,
            active: true,
        })
    }

    fn is_current(&self, app: &AppHandle) -> bool {
        let state = app.state::<LiveEditorState>();
        state
            .buffer
            .lock()
            .map(|guard| guard.as_ref().is_some_and(|buffer| buffer.id == self.id))
            .unwrap_or(false)
    }

    fn sync_pending_edit(&mut self, app: &AppHandle) {
        let pending = {
            let state = app.state::<LiveEditorState>();
            let Ok(mut guard) = state.buffer.lock() else {
                return;
            };
            guard
                .as_mut()
                .filter(|buffer| buffer.id == self.id)
                .and_then(|buffer| buffer.pending_edit.take())
        };
        if let Some(edit) = pending {
            self.manuscript.edit(&edit);
        }
    }

    /// A X/Escape cancel during recording must stop the stream immediately,
    /// not wait until `finish` is called after the stop hotkey.
    pub(crate) fn cancel_requested(&mut self) -> bool {
        loop {
            match self.rx.try_recv() {
                Ok(LiveEditorAction::Cancel) => return true,
                Ok(LiveEditorAction::Insert) => {
                    self.pending_action = Some(LiveEditorAction::Insert);
                }
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => return true,
            }
        }
    }

    /// Feed a new raw streaming hypothesis; the reconciled draft is published
    /// to the editor panel.
    pub(crate) fn update(&mut self, app: &AppHandle, raw: &str) {
        self.sync_pending_edit(app);
        let display = self.manuscript.accept(raw);
        let review = self.manuscript.review();
        let suggestion = review.then(|| self.manuscript.raw().to_string());
        publish_update(app, self.id, display, "recording", review, suggestion);
    }

    fn wait_for_action(&mut self) -> LiveEditorAction {
        if let Some(action) = self.pending_action.take() {
            return action;
        }
        loop {
            match self.rx.recv_timeout(FINISH_POLL) {
                Ok(action) => return action,
                Err(mpsc::RecvTimeoutError::Disconnected) => return LiveEditorAction::Cancel,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if !preview_visible(&self.app) {
                        // Closing the preview window must not silently throw
                        // away the draft: bring the editor back so the user
                        // can explicitly press Insert or Cancel.
                        if let Some(win) = self.app.get_webview_window("preview") {
                            let _ = win.show();
                            let _ = win.set_focus();
                        }
                    }
                }
            }
        }
    }

    /// Show the final draft and wait for Insert/Cancel from the panel.
    /// Returns the edited text to deliver, or None when cancelled. The preview
    /// window is hidden before this returns so focus can return to the target.
    pub(crate) fn finish(&mut self, app: &AppHandle, raw_final: &str) -> Option<String> {
        loop {
            if !self.is_current(app) {
                self.active = false;
                return None;
            }
            self.sync_pending_edit(app);
            let display = self.manuscript.accept(raw_final);
            let review = self.manuscript.review();
            let suggestion = review.then(|| self.manuscript.raw().to_string());
            if publish_update(app, self.id, display, "done", review, suggestion) {
                break;
            }
            if !self.is_current(app) {
                self.active = false;
                return None;
            }
            // A user edit arrived while the final draft was computed; apply it
            // on the next iteration instead of spinning at full CPU.
            std::thread::sleep(Duration::from_millis(10));
        }
        let action = self.wait_for_action();
        let result = match action {
            LiveEditorAction::Insert => {
                let state = app.state::<LiveEditorState>();
                state.buffer.lock().ok().and_then(|guard| {
                    guard
                        .as_ref()
                        .filter(|buffer| buffer.id == self.id)
                        .map(|buffer| {
                            buffer
                                .final_text
                                .clone()
                                .or_else(|| buffer.pending_edit.clone())
                                .unwrap_or_else(|| buffer.text.clone())
                        })
                })
            }
            LiveEditorAction::Cancel => None,
        };
        self.active = false;
        close_session(app, self.id);
        result
    }

    pub(crate) fn abort(&mut self, app: &AppHandle) {
        self.active = false;
        close_session(app, self.id);
    }
}

impl Drop for EditorSession {
    fn drop(&mut self) {
        if self.active {
            // Panic/early return in the streaming worker: never leave the
            // editable window on screen without an owner.
            close_session(&self.app, self.id);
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
    app: tauri::AppHandle,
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
    let (sender, recording) = {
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
        (buffer.tx.clone(), buffer.status == "recording")
    };
    if let Some(tx) = sender {
        let _ = tx.send(action);
    }
    if action == LiveEditorAction::Cancel {
        // During recording the hotkey transaction still owns audio mute,
        // cancel-shortcut registration and the recording flags. Finish it
        // through the normal session-cancel path so the next hotkey press
        // is not mistaken for "stop" of a ghost session. After the stop key
        // was already released, only the streaming thread/editor needs the
        // cancel signal.
        if recording {
            crate::hotkey_manager::cancel_live_editor_session(&app);
        } else {
            crate::streaming::cancel(&app);
        }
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
