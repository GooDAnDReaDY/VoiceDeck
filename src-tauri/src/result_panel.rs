//! Assistant result panel (#375): a delivery route for assistant answers
//! that should not be pasted into the focused field, plus a floating result
//! panel with copy (restoring the previous clipboard afterwards) and a
//! reopen path from History.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition};

/// Answers longer than this many characters open in the panel in auto mode.
pub const PANEL_LENGTH_THRESHOLD: usize = 280;
/// Clipboard copied from the panel is restored after this delay when the
/// clipboard still holds the copied answer.
const CLIPBOARD_RESTORE_DELAY: Duration = Duration::from_secs(20);

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct AssistantResultPayload {
    pub text: String,
    pub action: Option<String>,
    pub streaming: bool,
}

#[derive(Default)]
pub struct AssistantResultState {
    last: Mutex<Option<AssistantResultPayload>>,
    clipboard: Mutex<Option<ClipboardSave>>,
}

#[derive(Clone, Debug)]
struct ClipboardSave {
    previous: Option<String>,
    copied: String,
    generation: u64,
}

/// Build the save for a new copy. Repeating the same answer while the clipboard
/// still holds that answer keeps the snapshot from before the FIRST copy (#524);
/// if the user copied something else in between, that new content becomes the
/// snapshot to restore.
fn next_clipboard_save(
    existing: Option<&ClipboardSave>,
    current: Option<String>,
    text: &str,
    generation: u64,
) -> ClipboardSave {
    let previous = match existing {
        Some(save) if save.copied == text && current.as_deref() == Some(save.copied.as_str()) => {
            save.previous.clone()
        }
        _ => current,
    };
    ClipboardSave {
        previous,
        copied: text.to_string(),
        generation,
    }
}

static COPY_GENERATION: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryRoute {
    Insert,
    Panel,
}

impl DeliveryRoute {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Insert => "insert",
            Self::Panel => "panel",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryMode {
    Auto,
    Insert,
    Panel,
}

pub fn delivery_mode(settings: &crate::settings::Settings) -> DeliveryMode {
    match settings.assistant_delivery.as_deref() {
        Some("insert") => DeliveryMode::Insert,
        Some("panel") => DeliveryMode::Panel,
        _ => DeliveryMode::Auto,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DeliveryContext {
    pub mode: DeliveryMode,
    pub field_available: bool,
    pub answer_chars: usize,
    pub denylisted: bool,
}

/// Single delivery resolver for assistant answers. The panel route never
/// touches the document; the insert route uses the existing fallback chain.
pub fn resolve_delivery(ctx: DeliveryContext) -> (DeliveryRoute, &'static str) {
    match ctx.mode {
        DeliveryMode::Panel => return (DeliveryRoute::Panel, "setting_panel"),
        DeliveryMode::Insert => return (DeliveryRoute::Insert, "setting_insert"),
        DeliveryMode::Auto => {}
    }
    if ctx.denylisted {
        return (DeliveryRoute::Panel, "denylisted");
    }
    if !ctx.field_available {
        return (DeliveryRoute::Panel, "field_unavailable");
    }
    if ctx.answer_chars > PANEL_LENGTH_THRESHOLD {
        return (DeliveryRoute::Panel, "long_answer");
    }
    (DeliveryRoute::Insert, "auto_insert")
}

/// Terminal emulators are treated as a denylist target for assistant
/// answers: a multi-line answer must not be pasted into a shell prompt.
pub fn is_terminal_exe(exe: &str) -> bool {
    let lower = exe.trim().to_ascii_lowercase();
    let base = lower.rsplit(['/', '\\']).next().unwrap_or(lower.as_str());
    let stem = base.strip_suffix(".exe").unwrap_or(base);
    matches!(
        stem,
        "windowsterminal"
            | "cmd"
            | "powershell"
            | "pwsh"
            | "conhost"
            | "openconsole"
            | "mintty"
            | "wt"
            | "gnome-terminal"
            | "gnome-terminal-server"
            | "konsole"
            | "xfce4-terminal"
            | "alacritty"
            | "kitty"
            | "wezterm"
            | "wezterm-gui"
            | "foot"
            | "tabby"
            | "xterm"
            | "terminator"
            | "tilix"
            | "terminal"
            | "iterm"
            | "iterm2"
            | "warp"
            | "ghostty"
            | "hyper"
    )
}

pub fn is_denylisted(settings: &crate::settings::Settings, exe: &str) -> bool {
    crate::app_modes::is_private_app(settings, exe)
        || crate::paste::secure_input_active()
        || is_terminal_exe(exe)
}

/// Clipboard restore plan for the panel copy action: returns the value to
/// restore when the clipboard still contains `copied`; `None` means the user
/// copied something else in the meantime, so the clipboard stays untouched.
/// `Some(None)` means the previous clipboard was empty: the copy is cleared.
#[cfg_attr(not(test), allow(dead_code))]
fn restore_plan(
    previous: Option<&str>,
    current: Option<&str>,
    copied: &str,
) -> Option<Option<String>> {
    if current != Some(copied) {
        return None;
    }
    Some(previous.map(str::to_string))
}

fn position_bottom_right(app: &AppHandle, win: &tauri::WebviewWindow) -> Result<(), String> {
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

/// Show the assistant result panel without stealing focus from the field or
/// app the user is still working in.
pub fn show(app: &AppHandle, text: &str, action: Option<&str>) -> Result<(), String> {
    let payload = AssistantResultPayload {
        text: text.to_string(),
        action: action.map(str::to_string),
        streaming: false,
    };
    if let Ok(mut last) = app.state::<AssistantResultState>().last.lock() {
        *last = Some(payload.clone());
    }
    let win = app
        .get_webview_window("result")
        .ok_or("result panel window is unavailable")?;
    position_bottom_right(app, &win)?;
    let _ = win.set_focusable(false);
    win.show().map_err(|e| format!("show result panel: {e}"))?;
    let _ = win.set_focusable(true);
    let _ = app.emit("assistant-result", payload);
    log::info!(
        "assistant result panel: shown ({} chars)",
        text.chars().count()
    );
    Ok(())
}

/// Start streaming an assistant answer into the panel (#375). The window is
/// shown immediately with `streaming: true`; subsequent chunks are appended
/// through `stream_chunk`, and `show` delivers the final payload.
pub fn start_stream(app: &AppHandle, initial: &str, action: Option<&str>) -> Result<(), String> {
    let payload = AssistantResultPayload {
        text: initial.to_string(),
        action: action.map(str::to_string),
        streaming: true,
    };
    if let Ok(mut last) = app.state::<AssistantResultState>().last.lock() {
        *last = Some(payload.clone());
    }
    let win = app
        .get_webview_window("result")
        .ok_or("result panel window is unavailable")?;
    position_bottom_right(app, &win)?;
    let _ = win.set_focusable(false);
    win.show().map_err(|e| format!("show result panel: {e}"))?;
    let _ = win.set_focusable(true);
    let _ = app.emit("assistant-result", payload);
    log::info!("assistant result panel: streaming started");
    Ok(())
}

/// Append one provider chunk to the streaming payload and notify the panel.
pub fn stream_chunk(app: &AppHandle, chunk: &str) {
    if chunk.is_empty() {
        return;
    }
    let accepted = if let Ok(mut last) = app.state::<AssistantResultState>().last.lock() {
        match last.as_mut() {
            Some(payload) if payload.streaming => {
                payload.text.push_str(chunk);
                true
            }
            _ => false,
        }
    } else {
        false
    };
    if accepted {
        let _ = app.emit(
            "assistant-result-chunk",
            serde_json::json!({ "text": chunk }),
        );
    }
}

/// Drop an unfinished stream when the final route turned out to be insertion.
pub fn discard_stream(app: &AppHandle) {
    if let Ok(mut last) = app.state::<AssistantResultState>().last.lock() {
        if last.as_ref().is_some_and(|payload| payload.streaming) {
            *last = None;
        }
    }
    hide(app);
}

pub fn hide(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("result") {
        let _ = win.hide();
    }
}

#[tauri::command]
pub fn get_assistant_result(
    state: tauri::State<'_, AssistantResultState>,
) -> Option<AssistantResultPayload> {
    state.last.lock().ok().and_then(|last| last.clone())
}

#[tauri::command]
pub fn result_panel_hide(app: tauri::AppHandle, window: tauri::Window) -> Result<(), String> {
    if window.label() != "result" {
        return Err("result_panel_hide is only available to the result panel".into());
    }
    hide(&app);
    Ok(())
}

#[tauri::command]
pub fn result_panel_copy(app: tauri::AppHandle, window: tauri::Window) -> Result<(), String> {
    if window.label() != "result" {
        return Err("result_panel_copy is only available to the result panel".into());
    }
    let text = app
        .state::<AssistantResultState>()
        .last
        .lock()
        .map_err(|_| "assistant result state poisoned")?
        .as_ref()
        .map(|payload| payload.text.clone())
        .filter(|text| !text.trim().is_empty())
        .ok_or("there is no assistant result to copy")?;
    let state = app.state::<AssistantResultState>();
    let mut slot = state
        .clipboard
        .lock()
        .map_err(|_| "assistant result state poisoned")?;
    let current = crate::paste::current_clipboard_text();
    let generation = COPY_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let save = next_clipboard_save(slot.as_ref(), current, &text, generation);
    // Keep the previous pending save untouched if this copy fails.
    let mut owner = crate::paste::copy_to_clipboard_owned(&text)?;
    *slot = Some(save);
    drop(slot);
    let app2 = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(CLIPBOARD_RESTORE_DELAY);
        let state = app2.state::<AssistantResultState>();
        let save = {
            let Ok(mut slot) = state.clipboard.lock() else {
                return;
            };
            match slot.as_ref() {
                Some(save) if save.generation == generation => slot.take(),
                _ => None,
            }
        };
        let Some(save) = save else {
            return;
        };
        // Linux keeps a foreground owner process: if another application took
        // the clipboard, the owner exited and the user's copy must survive.
        if !owner.still_owns() {
            log::info!("assistant result panel: clipboard was changed externally; leaving it");
            return;
        }
        #[cfg(target_os = "linux")]
        {
            // #524: X11 switches the served text inside the owning connection
            // after re-checking selection ownership; a foreign Copy that
            // landed after still_owns() is never overwritten.
            if owner.restore_if_owned(save.previous.as_deref()) {
                log::info!("assistant result panel: previous clipboard restored");
            } else {
                log::info!("assistant result panel: clipboard was changed externally; leaving it");
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            // #524: compare and restore atomically so a copy made by the user
            // between the check and the restore can never be overwritten.
            if crate::paste::restore_clipboard_if_matches(&save.copied, save.previous.as_deref()) {
                log::info!("assistant result panel: previous clipboard restored");
            }
        }
    });
    log::info!(
        "assistant result panel: copied {} chars; previous clipboard will be restored",
        text.chars().count()
    );
    Ok(())
}

#[tauri::command]
pub fn get_assistant_delivery(app: tauri::AppHandle) -> String {
    match delivery_mode(&crate::settings::load(&app)) {
        DeliveryMode::Insert => "insert".into(),
        DeliveryMode::Panel => "panel".into(),
        DeliveryMode::Auto => "auto".into(),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub fn set_assistant_delivery(
    app: tauri::AppHandle,
    window: tauri::Window,
    mode: String,
) -> Result<String, String> {
    crate::require_studio(&window)?;
    let normalized = match mode.trim().to_ascii_lowercase().as_str() {
        "auto" => "auto",
        "insert" => "insert",
        "panel" => "panel",
        _ => return Err("delivery mode must be auto, insert or panel".into()),
    };
    crate::settings::update(&app, |s| {
        s.assistant_delivery = Some(normalized.to_string());
    })?;
    let _ = app.emit("settings-changed", ());
    Ok(normalized.to_string())
}

/// Reopen a panel-routed assistant answer from History (#375).
#[tauri::command]
pub fn result_panel_open(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
) -> Result<(), String> {
    crate::require_desktop(&window)?;
    let entry = crate::history::get_entry(&app, &id).ok_or("history entry not found")?;
    if entry.delivery.as_deref() != Some("panel") && entry.assistant_action.is_none() {
        return Err("this history entry has no assistant result panel".into());
    }
    if entry.text.trim().is_empty() {
        return Err("history entry has no text".into());
    }
    show(&app, &entry.text, entry.assistant_action.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(mode: DeliveryMode, available: bool, chars: usize, denylisted: bool) -> DeliveryContext {
        DeliveryContext {
            mode,
            field_available: available,
            answer_chars: chars,
            denylisted,
        }
    }

    #[test]
    fn resolver_table_matches_the_contract() {
        // Auto: short answer into an available, allowed field is inserted.
        assert_eq!(
            resolve_delivery(ctx(DeliveryMode::Auto, true, 40, false)).0,
            DeliveryRoute::Insert
        );
        // Unavailable field, denylisted app, or too long answer -> panel.
        assert_eq!(
            resolve_delivery(ctx(DeliveryMode::Auto, false, 40, false)).0,
            DeliveryRoute::Panel
        );
        assert_eq!(
            resolve_delivery(ctx(DeliveryMode::Auto, true, 40, true)).0,
            DeliveryRoute::Panel
        );
        assert_eq!(
            resolve_delivery(ctx(DeliveryMode::Auto, true, PANEL_LENGTH_THRESHOLD, false)).0,
            DeliveryRoute::Insert
        );
        assert_eq!(
            resolve_delivery(ctx(
                DeliveryMode::Auto,
                true,
                PANEL_LENGTH_THRESHOLD + 1,
                false
            ))
            .0,
            DeliveryRoute::Panel
        );
        // Explicit modes override the automatic rules.
        assert_eq!(
            resolve_delivery(ctx(DeliveryMode::Panel, true, 1, false)).0,
            DeliveryRoute::Panel
        );
        assert_eq!(
            resolve_delivery(ctx(DeliveryMode::Insert, false, 500, true)).0,
            DeliveryRoute::Insert
        );
    }

    #[test]
    fn clipboard_restore_plan_keeps_the_previous_value_or_clears_it() {
        assert_eq!(
            restore_plan(Some("old"), Some("new"), "new"),
            Some(Some("old".into()))
        );
        assert_eq!(restore_plan(None, Some("new"), "new"), Some(None));
        assert_eq!(restore_plan(Some("old"), Some("other"), "new"), None);
        assert_eq!(restore_plan(None, None, "new"), None);
        assert_eq!(
            restore_plan(Some("old"), Some("new"), "new"), // copied equals current
            Some(Some("old".into()))
        );
    }

    #[test]
    fn terminal_denylist_matches_common_shells() {
        for exe in [
            "wt.exe",
            "WindowsTerminal.exe",
            "C:\\Windows\\System32\\cmd.exe",
            "powershell.exe",
            "pwsh.exe",
            "/usr/bin/gnome-terminal",
            "alacritty",
            "/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal",
            "/Applications/iTerm.app/Contents/MacOS/iTerm2",
            "Warp",
            // #676: the Windows paste path's former local list lived here.
            "OpenConsole.exe",
            "wezterm-gui.exe",
            "foot",
            "tabby.exe",
        ] {
            assert!(is_terminal_exe(exe), "{exe}");
        }
        for exe in ["code.exe", "obsidian.exe", "notepad.exe", "chrome.exe"] {
            assert!(!is_terminal_exe(exe), "{exe}");
        }
    }
    #[test]
    fn repeated_copy_preserves_original_snapshot_and_ignores_external_copy() {
        let first = next_clipboard_save(None, Some("original clipboard".into()), "answer", 1);
        assert_eq!(first.previous.as_deref(), Some("original clipboard"));
        // Second copy of the same answer while clipboard still holds it.
        let second = next_clipboard_save(Some(&first), Some("answer".into()), "answer", 2);
        assert_eq!(
            second.previous.as_deref(),
            Some("original clipboard"),
            "repeated copy lost the original clipboard"
        );
        // User copied something else between calls: that becomes the snapshot.
        let third = next_clipboard_save(Some(&second), Some("user copy".into()), "answer", 3);
        assert_eq!(third.previous.as_deref(), Some("user copy"));
        // Restoring the copied answer must not overwrite the user's own copy.
        assert_eq!(
            restore_plan(second.previous.as_deref(), Some("user copy"), "answer"),
            None
        );
        assert_eq!(
            restore_plan(second.previous.as_deref(), Some("answer"), "answer"),
            Some(Some("original clipboard".into()))
        );
    }
}
