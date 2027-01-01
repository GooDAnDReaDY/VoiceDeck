//! Passive word learning from the user's own corrections (#393).
//!
//! After a dictation is pasted, the inserted text and the target window are
//! remembered. On the next dictation the focused field of that same window is
//! read once and compared with what we inserted: replaced words become
//! evidence for the dictionary, words the user left alone count against it.
//!
//! Nothing runs unless the user switches passive learning on: reading another
//! application's text field is a deliberate opt-in, not a default.

use std::sync::Mutex;

/// One pasted dictation waiting for the user's edits.
struct Pending {
    window: isize,
    text: String,
    at: std::time::Instant,
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

/// A pending insertion older than this is dropped: the user has moved on and
/// the field may hold something unrelated by now.
const MAX_AGE_SECS: u64 = 30 * 60;

/// How much of the field is read. The comparison itself is capped at a few
/// hundred words, so more would only waste memory.
#[cfg(any(windows, target_os = "macos"))]
const MAX_FIELD_CHARS: i32 = 8_000;

/// Remember the text that was just inserted so the next dictation can learn
/// from how the user edited it.
pub fn remember(app: &tauri::AppHandle, window: isize, text: &str) {
    let enabled = crate::settings::load(app).learn_from_corrections();
    let mut slot = match PENDING.lock() {
        Ok(slot) => slot,
        Err(_) => return,
    };
    if !enabled || window == 0 || text.trim().is_empty() {
        *slot = None;
        return;
    }
    *slot = Some(Pending {
        window,
        text: text.to_string(),
        at: std::time::Instant::now(),
    });
}

/// Forget a pending insertion: the user started something else, or the
/// feature was switched off.
pub fn forget() {
    if let Ok(mut slot) = PENDING.lock() {
        *slot = None;
    }
}

/// Read the field of the remembered window and fold the difference into the
/// learned pairs. Called in the background, before a new dictation starts.
pub fn harvest(app: &tauri::AppHandle) {
    let pending = match PENDING.lock() {
        Ok(mut slot) => slot.take(),
        Err(_) => return,
    };
    let Some(pending) = pending else {
        return;
    };
    if pending.at.elapsed().as_secs() > MAX_AGE_SECS {
        log::info!("learning: pending insertion is too old, nothing to compare");
        return;
    }
    let settings = crate::settings::load(app);
    if !settings.learn_from_corrections() {
        return;
    }
    // The text is read only when the focused element belongs to the window
    // the dictation was pasted into: another app in front is not our field.
    let Some(field) = focused_field_text(pending.window) else {
        log::info!("learning: no readable field from the same window in focus");
        return;
    };
    if field.trim() == pending.text.trim() {
        log::info!("learning: the insertion was left untouched");
        return;
    }
    // Read-modify-write under the settings lock: a "forget everything" click
    // in the meantime must not be undone by this snapshot.
    let applied = crate::settings::update(app, |settings| {
        let mut fixes = settings.learned_fixes.clone().unwrap_or_default();
        let before = fixes.clone();
        crate::word_learning::learn_from_edits(&mut fixes, &pending.text, &field);
        if fixes != before {
            settings.learned_fixes = Some(fixes);
        }
    });
    if let Err(error) = applied {
        log::warn!("learning: settings update failed: {error}");
        return;
    }
    log::info!("learning: corrections compared");
}

/// Text of the focused element, only when its top-level window is
/// `expected_window`. The element may be a child control with its own window
/// handle, so the root ancestor is what gets compared.
#[cfg(windows)]
pub(crate) fn focused_field_text(expected_window: isize) -> Option<String> {
    use windows::core::Interface;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Variant::VT_BOOL;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationTextPattern, UIA_IsPasswordPropertyId,
        UIA_TextPatternId,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOT};
    unsafe {
        // The harvest runs on a plain worker thread; give it an apartment.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let element = automation.GetFocusedElement().ok()?;
        // A password field is never read, even when its provider would hand
        // out the text: the verification and the learning harvest both go
        // through this reader (#678).
        let is_password = element
            .GetCurrentPropertyValue(UIA_IsPasswordPropertyId)
            .map(|value| {
                value.Anonymous.Anonymous.vt == VT_BOOL
                    && value.Anonymous.Anonymous.Anonymous.boolVal.0 != 0
            })
            .unwrap_or(false);
        if is_password {
            return None;
        }
        let window = element.CurrentNativeWindowHandle().ok()?;
        let root = GetAncestor(window, GA_ROOT);
        if root.0 as isize != expected_window {
            return None;
        }
        let pattern = element.GetCurrentPattern(UIA_TextPatternId).ok()?;
        let pattern: IUIAutomationTextPattern = pattern.cast().ok()?;
        let range = pattern.DocumentRange().ok()?;
        let text = range.GetText(MAX_FIELD_CHARS).ok()?.to_string();
        Some(text)
    }
}

/// macOS reads the focused element's AXValue through Accessibility; the
/// window identity is the frontmost application's process id.
#[cfg(target_os = "macos")]
pub(crate) fn focused_field_text(expected_window: isize) -> Option<String> {
    if expected_window == 0 || crate::macos::frontmost_pid() as isize != expected_window {
        return None;
    }
    let text = crate::macos::focused_text(expected_window as i32)?;
    let limit = MAX_FIELD_CHARS as usize;
    if text.chars().count() > limit {
        Some(text.chars().take(limit).collect())
    } else {
        Some(text)
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn focused_field_text(_expected_window: isize) -> Option<String> {
    None
}
