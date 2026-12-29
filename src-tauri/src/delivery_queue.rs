//! Crash-safe FIFO delivery queue for transcriptions (#499).
//!
//! Storage schema: one atomic JSON file in the app data directory
//! (`delivery-queue.json`):
//!
//! ```json
//! {
//!   "next_seq": 4,
//!   "items": [
//!     { "seq": 3, "text": "...", "target_window": 123, "target_exe": "code",
//!       "history_id": "179...", "created_at_ms": 179..., "expires_at_ms": 179...,
//!       "status": "pending" }
//!   ]
//! }
//! ```
//!
//! A sequence number is reserved when transcription starts (`Ticket::reserve`)
//! and the item is persisted when delivery begins. Delivery waits until every
//! lower reserved sequence is resolved, so a faster second transcription can
//! never be pasted before an earlier one. Pending items survive crashes and
//! are recovered on the next start; expired items (TTL from
//! `settings.delivery_queue_ttl_secs`, default 60 s) are marked expired and
//! never pasted.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct QueueItem {
    pub seq: u64,
    pub text: String,
    pub target_window: isize,
    pub target_exe: String,
    pub history_id: Option<String>,
    pub created_at_ms: u64,
    pub expires_at_ms: u64,
    pub status: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct QueueFile {
    next_seq: u64,
    items: Vec<QueueItem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Ready,
    Expired,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn state_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("VOICEDECK_DELIVERY_QUEUE_FILE") {
        let path = PathBuf::from(path);
        if !path.as_os_str().is_empty() {
            return Some(path);
        }
    }
    crate::paths::app_data_dir().map(|dir| dir.join("delivery-queue.json"))
}

pub struct DeliveryQueue {
    path: Option<PathBuf>,
    inner: Mutex<Inner>,
    changed: Condvar,
}

struct Inner {
    next_seq: u64,
    items: Vec<QueueItem>,
    unresolved: BTreeSet<u64>,
}

impl DeliveryQueue {
    pub fn new(path: Option<PathBuf>) -> Self {
        let file = path
            .as_deref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|raw| serde_json::from_str::<QueueFile>(&raw).ok())
            .unwrap_or_default();
        Self {
            path,
            inner: Mutex::new(Inner {
                next_seq: file.next_seq,
                items: file.items,
                unresolved: BTreeSet::new(),
            }),
            changed: Condvar::new(),
        }
    }

    fn persist_locked(&self, inner: &Inner) {
        let Some(path) = self.path.as_ref() else {
            return;
        };
        let file = QueueFile {
            next_seq: inner.next_seq,
            items: inner.items.clone(),
        };
        if let Ok(body) = serde_json::to_string_pretty(&file) {
            if let Err(error) = crate::atomic_file::write_atomic(path, body.as_bytes()) {
                log::warn!("delivery queue: persist failed: {error}");
            }
        }
    }

    /// Reserve a monotonic sequence number for a new transcription.
    pub fn reserve(&self) -> u64 {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.next_seq += 1;
        let seq = inner.next_seq;
        inner.unresolved.insert(seq);
        self.persist_locked(&inner);
        seq
    }

    /// Drop a reserved sequence that will never deliver (empty/error/panel).
    pub fn cancel(&self, seq: u64) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.unresolved.remove(&seq);
        inner.items.retain(|item| item.seq != seq);
        self.persist_locked(&inner);
        self.changed.notify_all();
    }

    /// Wait for all lower sequences to resolve and persist this item as
    /// pending. Returns `Expired` when the TTL elapsed before its turn.
    #[allow(clippy::too_many_arguments)]
    pub fn begin(
        &self,
        seq: u64,
        text: &str,
        target_window: isize,
        target_exe: &str,
        history_id: Option<&str>,
        persist: bool,
        ttl: Duration,
    ) -> Turn {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let deadline = now_ms().saturating_add(ttl.as_millis() as u64);
        loop {
            let blocked = inner.unresolved.iter().any(|&other| other < seq);
            if !blocked {
                break;
            }
            if now_ms() >= deadline {
                inner.unresolved.remove(&seq);
                inner.items.retain(|item| item.seq != seq);
                self.persist_locked(&inner);
                self.changed.notify_all();
                log::warn!("delivery queue: seq {seq} expired while waiting for an earlier item");
                return Turn::Expired;
            }
            let remaining = deadline.saturating_sub(now_ms());
            let (guard, _) = self
                .changed
                .wait_timeout(inner, Duration::from_millis(remaining.max(1)))
                .unwrap_or_else(|e| e.into_inner());
            inner = guard;
        }
        // #503: private / history-disabled dictations must never leave
        // their text in the durable journal; they still take part in FIFO
        // ordering through `unresolved` while this process is alive.
        if persist {
            inner.items.retain(|item| item.seq != seq);
            inner.items.push(QueueItem {
                seq,
                text: text.to_string(),
                target_window,
                target_exe: target_exe.to_string(),
                history_id: history_id.map(str::to_string),
                created_at_ms: now_ms(),
                expires_at_ms: deadline,
                status: "pending".into(),
            });
            self.persist_locked(&inner);
        }
        log::info!("delivery queue: seq {seq} is ready to deliver (persisted={persist})");
        Turn::Ready
    }

    /// Resolve a sequence after the delivery attempt. `status` is
    /// `delivered`, `failed` or `expired`.
    pub fn finish(&self, seq: u64, status: &str) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.items.retain(|item| item.seq != seq);
        inner.unresolved.remove(&seq);
        self.persist_locked(&inner);
        self.changed.notify_all();
        log::info!("delivery queue: seq {seq} finished ({status})");
    }

    /// Pending items left by a previous process, oldest first.
    pub fn pending(&self) -> Vec<QueueItem> {
        let mut items = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .items
            .clone();
        items.retain(|item| item.status == "pending");
        items.sort_by_key(|item| item.seq);
        items
    }

    /// Remove and return expired pending items at startup.
    pub fn expire_pending(&self, now: u64) -> Vec<QueueItem> {
        let mut expired = Vec::new();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut retained = Vec::new();
        for item in inner.items.drain(..) {
            if item.status == "pending" && item.expires_at_ms <= now {
                expired.push(item);
            } else {
                retained.push(item);
            }
        }
        inner.items = retained;
        if !expired.is_empty() {
            self.persist_locked(&inner);
        }
        expired
    }

    pub fn finish_recovered(&self, seq: u64, status: &str) {
        self.finish(seq, status);
    }
}

#[derive(Default)]
pub struct DeliveryQueueState {
    queue: Mutex<Option<Arc<DeliveryQueue>>>,
}

fn queue_arc(app: &AppHandle) -> Option<Arc<DeliveryQueue>> {
    let state = app.try_state::<DeliveryQueueState>()?;
    let mut slot = state.queue.lock().unwrap_or_else(|e| e.into_inner());
    Some(Arc::clone(slot.get_or_insert_with(|| {
        Arc::new(DeliveryQueue::new(state_path()))
    })))
}

fn queue_with<T>(app: &AppHandle, f: impl FnOnce(&DeliveryQueue) -> T) -> Option<T> {
    // #502: never hold the outer state mutex while `f` waits on the queue's
    // Condvar; otherwise a waiting Ticket::begin blocks another ticket's
    // finish until the TTL expires.
    let queue = queue_arc(app)?;
    Some(f(&queue))
}

/// RAII delivery slot: a reserved sequence is cancelled automatically when
/// the transcription returns early (empty text, error, panel route).
pub struct Ticket {
    queue: Arc<DeliveryQueue>,
    pub seq: u64,
    resolved: bool,
}

impl Ticket {
    pub fn reserve(app: &AppHandle) -> Option<Self> {
        let queue = queue_arc(app)?;
        Some(Self::reserve_on(queue))
    }

    fn reserve_on(queue: Arc<DeliveryQueue>) -> Self {
        let seq = queue.reserve();
        Self {
            queue,
            seq,
            resolved: false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn begin(
        &mut self,
        text: &str,
        target_window: isize,
        target_exe: &str,
        history_id: Option<&str>,
        persist: bool,
        ttl: Duration,
    ) -> Turn {
        self.queue.begin(
            self.seq,
            text,
            target_window,
            target_exe,
            history_id,
            persist,
            ttl,
        )
    }

    pub fn finish(&mut self, status: &str) {
        if self.resolved {
            return;
        }
        self.queue.finish(self.seq, status);
        self.resolved = true;
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        if !self.resolved {
            self.queue.cancel(self.seq);
        }
    }
}

/// Recover pending items after a crash: expired ones are dropped with a log
/// entry, live ones are pasted into their original window exactly once.
pub fn recover(app: &AppHandle) {
    let Some(remaining) = queue_with(app, |queue| {
        for item in queue.expire_pending(now_ms()) {
            log::warn!(
                "delivery queue: recovered seq {} expired; not pasted",
                item.seq
            );
        }
        queue.pending()
    }) else {
        return;
    };
    if remaining.is_empty() {
        return;
    }
    std::thread::sleep(Duration::from_millis(800));
    for item in remaining {
        let outcome = if item.expires_at_ms <= now_ms() {
            "expired"
        } else if item.target_window != 0
            && crate::paste::foreground_window() == item.target_window
            && crate::paste::paste_transcript(app, &item.text, item.target_window)
        {
            "delivered"
        } else {
            log::warn!(
                "delivery queue: recovered seq {} could not be pasted into its window; keeping it on the clipboard",
                item.seq
            );
            let _ = crate::paste::copy_to_clipboard(&item.text);
            "expired"
        };
        let _ = queue_with(app, |queue| queue.finish_recovered(item.seq, outcome));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "vd-delivery-queue-{}-{name}.json",
            std::process::id()
        ))
    }

    #[test]
    fn sequence_order_is_enforced_when_the_second_finishes_first() {
        let path = temp_path("order");
        let _ = std::fs::remove_file(&path);
        let queue = Arc::new(DeliveryQueue::new(Some(path.clone())));
        let seq1 = queue.reserve();
        let seq2 = queue.reserve();
        let order = Arc::new(Mutex::new(Vec::new()));
        let (tx2, rx2) = std::sync::mpsc::channel();
        let q2 = Arc::clone(&queue);
        let o2 = Arc::clone(&order);
        let waiter = std::thread::spawn(move || {
            let turn = q2.begin(
                seq2,
                "second",
                1,
                "app",
                None,
                true,
                Duration::from_secs(10),
            );
            assert_eq!(turn, Turn::Ready);
            o2.lock().unwrap().push(seq2);
            tx2.send(()).unwrap();
            q2.finish(seq2, "delivered");
        });
        // The second transcription finished first, but it must wait for seq 1.
        std::thread::sleep(Duration::from_millis(120));
        assert!(order.lock().unwrap().is_empty());
        assert_eq!(
            queue.begin(seq1, "first", 1, "app", None, true, Duration::from_secs(10)),
            Turn::Ready
        );
        order.lock().unwrap().push(seq1);
        queue.finish(seq1, "delivered");
        rx2.recv_timeout(Duration::from_secs(2))
            .expect("second delivered");
        waiter.join().unwrap();
        assert_eq!(*order.lock().unwrap(), vec![seq1, seq2]);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn crash_between_enqueue_and_insert_delivers_exactly_once_on_restart() {
        let path = temp_path("recover");
        let _ = std::fs::remove_file(&path);
        let (seq, text) = {
            let queue = DeliveryQueue::new(Some(path.clone()));
            let seq = queue.reserve();
            assert_eq!(
                queue.begin(
                    seq,
                    "after crash",
                    7,
                    "app",
                    Some("h1"),
                    true,
                    Duration::from_secs(60)
                ),
                Turn::Ready
            );
            // Simulate the process dying before finish(): drop without finish.
            (seq, "after crash")
        };
        let recovered = DeliveryQueue::new(Some(path.clone()));
        let pending = recovered.pending();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].seq, seq);
        assert_eq!(pending[0].text, text);
        // Restart delivers it once and persists the resolved state.
        recovered.finish_recovered(seq, "delivered");
        let after = DeliveryQueue::new(Some(path.clone()));
        assert!(after.pending().is_empty());
        assert_eq!(after.reserve(), seq + 1);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn expired_items_are_dropped_and_never_delivered() {
        let path = temp_path("ttl");
        let _ = std::fs::remove_file(&path);
        let queue = DeliveryQueue::new(Some(path.clone()));
        let seq = queue.reserve();
        assert_eq!(
            queue.begin(seq, "stale", 1, "app", None, true, Duration::from_millis(1)),
            Turn::Ready
        );
        std::thread::sleep(Duration::from_millis(5));
        let restored = DeliveryQueue::new(Some(path.clone()));
        let expired = restored.expire_pending(now_ms());
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].seq, seq);
        assert!(restored.pending().is_empty());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn cancelled_sequence_unblocks_later_ones() {
        let path = temp_path("cancel");
        let _ = std::fs::remove_file(&path);
        let queue = Arc::new(DeliveryQueue::new(Some(path.clone())));
        let seq1 = queue.reserve();
        let seq2 = queue.reserve();
        let q2 = Arc::clone(&queue);
        let waiter = std::thread::spawn(move || {
            q2.begin(seq2, "second", 1, "app", None, true, Duration::from_secs(2))
        });
        queue.cancel(seq1);
        assert_eq!(waiter.join().unwrap(), Turn::Ready);
        queue.finish(seq2, "delivered");
        let _ = std::fs::remove_file(path);
    }
    #[test]
    fn private_delivery_is_not_persisted_to_disk_or_recoverable() {
        let path = temp_path("private");
        let _ = std::fs::remove_file(&path);
        let queue = DeliveryQueue::new(Some(path.clone()));
        let seq = queue.reserve();
        assert_eq!(
            queue.begin(
                seq,
                "SECRET_PRIVATE_TEXT",
                11,
                "vault",
                None,
                false,
                Duration::from_secs(60)
            ),
            Turn::Ready
        );
        let raw = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            !raw.contains("SECRET_PRIVATE_TEXT"),
            "private text leaked: {raw}"
        );
        let reopened = DeliveryQueue::new(Some(path.clone()));
        assert!(reopened.pending().is_empty());
        queue.finish(seq, "delivered");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn ticket_wrapper_finishes_fifo_without_waiting_for_ttl() {
        let path = temp_path("ticket-fifo");
        let _ = std::fs::remove_file(&path);
        let queue = Arc::new(DeliveryQueue::new(Some(path.clone())));
        let mut first = Ticket::reserve_on(Arc::clone(&queue));
        let mut second = Ticket::reserve_on(Arc::clone(&queue));
        assert_eq!(
            first.begin("first", 1, "app", None, true, Duration::from_secs(2)),
            Turn::Ready
        );
        let started = std::time::Instant::now();
        let waiter = std::thread::spawn(move || {
            let turn = second.begin("second", 1, "app", None, true, Duration::from_millis(500));
            second.finish("delivered");
            turn
        });
        std::thread::sleep(Duration::from_millis(50));
        first.finish("delivered");
        let turn = waiter.join().unwrap();
        let elapsed = started.elapsed();
        assert_eq!(
            turn,
            Turn::Ready,
            "second ticket expired instead of FIFO delivery"
        );
        assert!(
            elapsed < Duration::from_millis(400),
            "finish blocked by waiting ticket: {elapsed:?}"
        );
        let _ = std::fs::remove_file(path);
    }
}
