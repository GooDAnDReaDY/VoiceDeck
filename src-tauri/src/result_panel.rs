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

struct ClipboardSave {
    previous: Option<String>,
    copied: String,
    generation: u64,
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
    let base = lower
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(lower.as_str());
    let stem = base.strip_suffix(".exe").unwrap_or(base);
    matches!(
        stem,
        "windowsterminal"
            | "cmd"
            | "powershell"
            | "pwsh"
            | "conhost"
            | "mintty"
            | "wt"
            | "gnome-terminal"
            | "gnome-terminal-server"
            | "konsole"
            | "xfce4-terminal"
            | "alacritty"
            | "kitty"
            | "wezterm"
            | "xterm"
            | "terminator"
            | "tilix"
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

pub fn hide(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("result") {
        let _ = win.hide();
    }
}

#[tauri::command]
pub fn get_assistant_result(state: tauri::State<'_, AssistantResultState>) -> Option<AssistantResultPayload> {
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
    let previous = crate::paste::current_clipboard_text();
    let generation = COPY_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    {
        let state = app.state::<AssistantResultState>();
        let mut slot = state
            .clipboard
            .lock()
            .map_err(|_| "assistant result state poisoned")?;
        *slot = Some(ClipboardSave {
            previous: previous.clone(),
            copied: text.clone(),
            generation,
        });
    }
    if let Err(error) = crate::paste::copy_to_clipboard(&text) {
        if let Ok(mut slot) = app.state::<AssistantResultState>().clipboard.lock() {
            *slot = None;
        }
        return Err(error);
    }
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
        let current = crate::paste::current_clipboard_text();
        if let Some(target) = restore_plan(save.previous.as_deref(), current.as_deref(), &save.copied) {
            if let Err(error) = crate::paste::copy_to_clipboard(target.as_deref().unwrap_or("")) {
                log::warn!("assistant result panel: clipboard restore failed: {error}");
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
            resolve_delivery(ctx(
                DeliveryMode::Auto,
                true,
                PANEL_LENGTH_THRESHOLD,
                false
            ))
            .0,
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
        ] {
            assert!(is_terminal_exe(exe), "{exe}");
        }
        for exe in ["code.exe", "obsidian.exe", "notepad.exe", "chrome.exe"] {
            assert!(!is_terminal_exe(exe), "{exe}");
        }
    }
}
