//! Paste Last picker (#372): a focused recent-dictations list with search,
//! Cleaned/Raw toggle, copy and re-insert into the window that was active
//! before the picker opened.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition};

use crate::history::HistoryEntry;

#[derive(Default)]
pub struct PickerState {
    /// Foreground window captured before the picker took focus.
    target: Mutex<isize>,
    /// True while the picker is visible and may accept a choice. Swapped to
    /// false by the first choice so a double Enter can never paste twice.
    open: AtomicBool,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct PickerEntry {
    pub id: String,
    pub created_at: String,
    pub cleaned: String,
    pub raw: String,
    pub has_raw: bool,
    pub app: Option<String>,
    pub source: String,
}

const DEFAULT_LIMIT: u32 = 50;
const MAX_LIMIT: u32 = 100;

fn cleaned_text(entry: &HistoryEntry) -> String {
    entry
        .translation
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| entry.text.trim().to_string())
}

fn raw_text(entry: &HistoryEntry) -> Option<String> {
    let raw = entry
        .raw_text
        .as_deref()
        .or(entry.original_text.as_deref())?
        .trim();
    (!raw.is_empty()).then(|| raw.to_string())
}

/// Text the picker inserts: cleaned (with translation when present) or the
/// pre-cleanup raw transcript when available.
pub(crate) fn chosen_text(entry: &HistoryEntry, raw: bool) -> String {
    if raw {
        raw_text(entry).unwrap_or_else(|| cleaned_text(entry))
    } else {
        cleaned_text(entry)
    }
}

fn entry_for_picker(entry: HistoryEntry) -> Option<PickerEntry> {
    let cleaned = cleaned_text(&entry);
    let raw_candidate = raw_text(&entry);
    let has_raw = raw_candidate
        .as_deref()
        .is_some_and(|raw| raw != cleaned && !raw.is_empty());
    let raw = raw_candidate.unwrap_or_else(|| cleaned.clone());
    if cleaned.is_empty() && raw.is_empty() {
        return None;
    }
    Some(PickerEntry {
        id: entry.id,
        created_at: entry.created_at,
        cleaned,
        raw,
        has_raw,
        app: entry.app,
        source: entry.source,
    })
}

fn matches_query(entry: &PickerEntry, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    entry.cleaned.to_lowercase().contains(needle)
        || entry.raw.to_lowercase().contains(needle)
        || entry
            .app
            .as_deref()
            .is_some_and(|app| app.to_lowercase().contains(needle))
}

/// Filter recent history entries for the picker; newest first.
pub(crate) fn filter_entries(
    entries: Vec<HistoryEntry>,
    query: &str,
    limit: u32,
) -> Vec<PickerEntry> {
    let needle = query.trim().to_lowercase();
    let limit = limit.clamp(1, MAX_LIMIT) as usize;
    entries
        .into_iter()
        .filter_map(entry_for_picker)
        .filter(|entry| matches_query(entry, &needle))
        .take(limit)
        .collect()
}

#[tauri::command]
pub async fn picker_entries(
    app: tauri::AppHandle,
    query: Option<String>,
    limit: Option<u32>,
) -> Vec<PickerEntry> {
    tauri::async_runtime::spawn_blocking(move || {
        let entries = crate::history::recent_entries(&app, 500);
        filter_entries(
            entries,
            query.as_deref().unwrap_or(""),
            limit.unwrap_or(DEFAULT_LIMIT),
        )
    })
    .await
    .unwrap_or_default()
}

fn position_picker(app: &AppHandle, win: &tauri::WebviewWindow) -> Result<(), String> {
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
    let mut x = mpos.x as f64 + (msize.width as f64 - win_size.width as f64) / 2.0;
    let mut y = mpos.y as f64 + (msize.height as f64 - win_size.height as f64) / 3.0;
    x = x.clamp(
        mpos.x as f64 + 12.0,
        (mpos.x + msize.width as i32) as f64 - win_size.width as f64 - 12.0,
    );
    y = y.clamp(
        mpos.y as f64 + 12.0,
        (mpos.y + msize.height as i32) as f64 - win_size.height as f64 - 12.0,
    );
    win.set_position(PhysicalPosition::new(x as i32, y as i32))
        .map_err(|e| format!("set position: {e}"))?;
    Ok(())
}

pub fn hide(app: &AppHandle) {
    if let Some(state) = app.try_state::<PickerState>() {
        state.open.store(false, Ordering::SeqCst);
    }
    if let Some(win) = app.get_webview_window("picker") {
        let _ = win.hide();
    }
}

/// Open (or toggle) the Paste Last picker.
pub fn show(app: &AppHandle) -> Result<(), String> {
    if crate::audio_manager::capture_active()
        || crate::meeting::is_active(app)
        || crate::mic_take::is_active()
    {
        return Err(crate::overlay::localized_message(
            app,
            "Остановите запись, чтобы открыть последние диктовки",
            "Stop recording before opening recent dictations",
        ));
    }
    let Some(win) = app.get_webview_window("picker") else {
        return Err("picker window is unavailable".into());
    };
    if win.is_visible().unwrap_or(false) {
        let _ = win.hide();
        return Ok(());
    }
    let target = crate::paste::foreground_window();
    if let Ok(mut slot) = app.state::<PickerState>().target.lock() {
        *slot = target;
    }
    position_picker(app, &win)?;
    app.state::<PickerState>()
        .open
        .store(true, Ordering::SeqCst);
    win.show().map_err(|e| format!("show picker: {e}"))?;
    let _ = win.set_focus();
    let _ = app.emit("picker-open", ());
    log::info!("picker: opened");
    Ok(())
}

#[tauri::command]
pub fn picker_hide(app: tauri::AppHandle, window: tauri::Window) -> Result<(), String> {
    if window.label() != "picker" {
        return Err("picker_hide is only available to the picker window".into());
    }
    hide(&app);
    Ok(())
}

/// Restore the picker after a recoverable action failure (#519) so the user
/// can press Copy/Insert again without closing and reopening the window.
fn reopen_after_error(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("picker") {
        let _ = win.show();
        let _ = win.set_focus();
    }
    app.state::<PickerState>()
        .open
        .store(true, Ordering::SeqCst);
}

fn choose_impl(app: &AppHandle, id: &str, raw: bool, action: &str) -> Result<(), String> {
    if !matches!(action, "insert" | "copy") {
        return Err(format!("unknown picker action: {action}"));
    }
    // Claim the open picker for one operation only; on any temporary error
    // the claim is released below so retry works, while concurrent clicks
    // still cannot run twice.
    if app
        .state::<PickerState>()
        .open
        .compare_exchange(true, false, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("picker is not open".into());
    }
    let result = (|| -> Result<(), String> {
        let entry = crate::history::get_entry(app, id).ok_or("history entry not found")?;
        let text = chosen_text(&entry, raw);
        if text.is_empty() {
            return Err("history entry has no text".into());
        }
        if action == "copy" {
            crate::paste::copy_to_clipboard(&text)?;
            hide(app);
            log::info!(
                "picker: copied history entry {id} ({} chars)",
                text.chars().count()
            );
            return Ok(());
        }
        hide(app);
        let target = app
            .state::<PickerState>()
            .target
            .lock()
            .map(|slot| *slot)
            .unwrap_or(0);
        if target != 0 {
            let _ = crate::paste::focus_window(target);
            // Give the previous window a moment to return to the foreground.
            std::thread::sleep(Duration::from_millis(150));
        }
        if !crate::paste::paste_transcript(app, &text, target) {
            // Keep the chosen text on the clipboard as a rescue path, matching
            // the normal failed-insert behaviour. The target window stays
            // stored so retrying Insert uses the same original window (#519).
            let _ = crate::paste::copy_to_clipboard(&text);
            return Err("could not paste into the target window; copied to clipboard".into());
        }
        if let Ok(mut slot) = app.state::<PickerState>().target.lock() {
            *slot = 0;
        }
        log::info!(
            "picker: inserted history entry {id} ({} chars)",
            text.chars().count()
        );
        Ok(())
    })();
    if result.is_err() {
        // Copy failures leave the window visible; insert failures hid it
        // before pasting. Reopen for both so a retry is possible.
        reopen_after_error(app);
    }
    result
}

#[tauri::command(rename_all = "snake_case")]
pub async fn picker_choose(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
    raw: bool,
    action: Option<String>,
) -> Result<(), String> {
    if window.label() != "picker" {
        return Err("picker_choose is only available to the picker window".into());
    }
    let action = action.unwrap_or_else(|| "insert".into());
    tauri::async_runtime::spawn_blocking(move || choose_impl(&app, &id, raw, &action))
        .await
        .map_err(|e| format!("join: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, text: &str, raw: Option<&str>, translation: Option<&str>) -> HistoryEntry {
        HistoryEntry {
            id: id.into(),
            created_at: "2026-12-29T12:00:00+03:00".into(),
            duration_ms: 1000,
            source: "mic".into(),
            app: Some("code".into()),
            app_bundle_id: None,
            host: None,
            profile_id: None,
            matched_by: None,
            applied_steps: None,
            trigger: None,
            confirmed: None,
            original_filename: None,
            status: None,
            cancel_reason: None,
            cancel_mode: None,
            error_code: None,
            model: "model".into(),
            text: text.into(),
            translation: translation.map(str::to_string),
            audio_file: String::new(),
            favorite: false,
            tags: Vec::new(),
            warnings: Vec::new(),
            summary: None,
            segments: None,
            words: None,
            original_text: None,
            raw_text: raw.map(str::to_string),
            assistant_action: None,
            delivery: None,
            insert_status: None,
            insert_reason: None,
            import_source: None,
            external_id: None,
            cleanup_skipped: false,
            cleanup_skip_reason: None,
            cleanup_skip_warning: None,
            stop_reason: None,
            post_insert_action: None,
            post_insert_result: None,
            language: None,
            language_source: None,
            previous_text: None,
            previous_model: None,
            dictionary_applied: false,
            applied_dictionary_rules: Vec::new(),
            device_id: None,
            variants: Vec::new(),
        }
    }

    #[test]
    fn search_matches_cleaned_raw_and_app_case_insensitively() {
        let entries = vec![
            entry("1", "Привет мир", Some("привет мир"), None),
            entry("2", "Hello world", Some("hello world"), None),
            entry("3", "Совсем другое", None, None),
        ];
        let found = filter_entries(entries.clone(), "ПРИВЕТ", 10);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "1");
        let found = filter_entries(entries.clone(), "hello", 10);
        assert_eq!(found[0].id, "2");
        let found = filter_entries(entries.clone(), "code", 10);
        assert_eq!(found.len(), 3);
        assert_eq!(filter_entries(entries, "missing", 10).len(), 0);
    }

    #[test]
    fn limit_is_clamped_and_zero_means_floor_not_empty() {
        let entries = (0..20)
            .map(|index| entry(&index.to_string(), "text", None, None))
            .collect::<Vec<_>>();
        assert_eq!(filter_entries(entries.clone(), "", 0).len(), 1);
        assert_eq!(filter_entries(entries.clone(), "", 5).len(), 5);
        assert_eq!(filter_entries(entries, "", 500).len(), 20);
    }

    #[test]
    fn cleaned_prefers_translation_and_raw_falls_back_safely() {
        let translated = entry("1", "исходник", Some("сырой"), Some("translation"));
        assert_eq!(chosen_text(&translated, false), "translation");
        assert_eq!(chosen_text(&translated, true), "сырой");
        let no_translation = entry("2", " cleaned text ", None, None);
        assert_eq!(chosen_text(&no_translation, false), "cleaned text");
        assert_eq!(chosen_text(&no_translation, true), "cleaned text");
        let item = entry_for_picker(entry("3", "чистый", Some("сырой"), None)).unwrap();
        assert!(item.has_raw);
        assert_eq!(item.raw, "сырой");
        let same = entry_for_picker(entry("4", "same", Some("same"), None)).unwrap();
        assert!(!same.has_raw);
    }
}
