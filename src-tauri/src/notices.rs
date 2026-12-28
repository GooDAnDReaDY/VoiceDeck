//! Unified notice channel (#268): one place for recording, inference, paste,
//! download and history problems. Repeats are deduplicated in a short window
//! with a counter; each notice carries a severity, context and TTL.

use serde::Serialize;
use serde_json::Value;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::Emitter;

const MAX_NOTICES: usize = 50;
const DEDUP_WINDOW_MS: u64 = 10_000;

#[derive(Clone, Debug, Serialize)]
pub struct Notice {
    pub id: u64,
    pub code: String,
    pub severity: String,
    pub message: String,
    pub context: Value,
    pub timestamp: u64,
    pub count: u32,
    pub ttl_ms: u64,
}

struct State {
    next_id: u64,
    items: Vec<Notice>,
}

static STATE: Mutex<State> = Mutex::new(State {
    next_id: 1,
    items: Vec::new(),
});

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn push_at(
    state: &mut State,
    code: &str,
    severity: &str,
    message: &str,
    context: Value,
    ttl_ms: u64,
    now: u64,
) -> Notice {
    let message: String = message.chars().take(500).collect();
    // Expire old entries before deduplicating so a repeated failure after a
    // long pause starts a fresh notice.
    state
        .items
        .retain(|item| item.ttl_ms == 0 || now.saturating_sub(item.timestamp) <= item.ttl_ms);
    if let Some(existing) = state.items.iter_mut().rev().find(|item| {
        item.code == code
            && item.message == message
            && now.saturating_sub(item.timestamp) <= DEDUP_WINDOW_MS
    }) {
        existing.count = existing.count.saturating_add(1);
        existing.timestamp = now;
        existing.severity = severity.to_string();
        existing.context = context;
        existing.ttl_ms = ttl_ms;
        return existing.clone();
    }
    let notice = Notice {
        id: state.next_id,
        code: code.to_string(),
        severity: severity.to_string(),
        message,
        context,
        timestamp: now,
        count: 1,
        ttl_ms,
    };
    state.next_id = state.next_id.saturating_add(1);
    state.items.push(notice.clone());
    if state.items.len() > MAX_NOTICES {
        let excess = state.items.len() - MAX_NOTICES;
        state.items.drain(..excess);
    }
    notice
}

/// Publish a notice and wake the UI. `ttl_ms == 0` means the notice stays
/// until dismissed. Returns the stored notice (with the deduplicated count).
pub fn publish(
    app: &tauri::AppHandle,
    code: &str,
    severity: &str,
    message: &str,
    context: Value,
    ttl_ms: u64,
) -> Notice {
    let notice = match STATE.lock() {
        Ok(mut state) => push_at(
            &mut state,
            code,
            severity,
            message,
            context,
            ttl_ms,
            now_ms(),
        ),
        Err(_) => Notice {
            id: 0,
            code: code.to_string(),
            severity: severity.to_string(),
            message: message.to_string(),
            context: Value::Null,
            timestamp: now_ms(),
            count: 1,
            ttl_ms,
        },
    };
    let _ = app.emit("notice", &notice);
    notice
}

fn snapshot() -> Vec<Notice> {
    let now = now_ms();
    match STATE.lock() {
        Ok(mut state) => {
            state.items.retain(|item| {
                item.ttl_ms == 0 || now.saturating_sub(item.timestamp) <= item.ttl_ms
            });
            state.items.clone()
        }
        Err(_) => Vec::new(),
    }
}

fn emit_snapshot(app: &tauri::AppHandle) {
    let _ = app.emit("notices-changed", snapshot());
}

#[tauri::command]
pub fn get_notices() -> Vec<Notice> {
    snapshot()
}

#[tauri::command]
pub fn dismiss_notice(app: tauri::AppHandle, id: u64) {
    if let Ok(mut state) = STATE.lock() {
        state.items.retain(|item| item.id != id);
    }
    emit_snapshot(&app);
}

/// Remove every notice with this code and wake the UI (used when a meeting
/// countdown notice is resolved by start, cancel or shutdown).
pub fn dismiss_code(app: &tauri::AppHandle, code: &str) {
    if let Ok(mut state) = STATE.lock() {
        state.items.retain(|item| item.code != code);
    }
    emit_snapshot(app);
}

#[tauri::command]
pub fn clear_notices(app: tauri::AppHandle) {
    if let Ok(mut state) = STATE.lock() {
        state.items.clear();
    }
    emit_snapshot(&app);
}

#[cfg(test)]
mod tests {
    use super::{push_at, State, DEDUP_WINDOW_MS, MAX_NOTICES};
    use serde_json::json;

    fn state() -> State {
        State {
            next_id: 1,
            items: Vec::new(),
        }
    }

    #[test]
    fn repeats_are_deduplicated_with_a_counter() {
        let mut s = state();
        let first = push_at(
            &mut s,
            "asr.failed",
            "error",
            "boom",
            json!({}),
            60_000,
            1_000,
        );
        let second = push_at(
            &mut s,
            "asr.failed",
            "error",
            "boom",
            json!({}),
            60_000,
            2_000,
        );
        assert_eq!(first.id, second.id);
        assert_eq!(second.count, 2);
        assert_eq!(s.items.len(), 1);
        let later = push_at(
            &mut s,
            "asr.failed",
            "error",
            "boom",
            json!({}),
            60_000,
            2_000 + DEDUP_WINDOW_MS + 1,
        );
        assert_ne!(later.id, first.id);
        assert_eq!(s.items.len(), 2);
    }

    #[test]
    fn long_repeated_messages_deduplicate_after_truncation() {
        let mut s = state();
        let long = "x".repeat(700);
        push_at(&mut s, "x", "error", &long, json!({}), 60_000, 1_000);
        let second = push_at(&mut s, "x", "warning", &long, json!({"n": 2}), 5_000, 2_000);
        assert_eq!(s.items.len(), 1);
        assert_eq!(second.count, 2);
        assert_eq!(second.message.chars().count(), 500);
        assert_eq!(second.severity, "warning");
        assert_eq!(second.ttl_ms, 5_000);
    }

    #[test]
    fn expired_notices_are_dropped_and_the_ring_is_bounded() {
        let mut s = state();
        push_at(&mut s, "a", "info", "short", json!({}), 1_000, 1_000);
        push_at(&mut s, "b", "info", "later", json!({}), 1_000, 5_000);
        assert_eq!(s.items.len(), 1);
        assert_eq!(s.items[0].code, "b");
        for i in 0..(MAX_NOTICES + 10) {
            push_at(
                &mut s,
                "x",
                "info",
                &format!("n{i}"),
                json!({}),
                0,
                10_000 + i as u64,
            );
        }
        assert_eq!(s.items.len(), MAX_NOTICES);
        let _ = (DEDUP_WINDOW_MS, MAX_NOTICES);
    }
}
