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

fn legacy_auto_submit_default() -> bool {
    true
}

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
    /// Whether the paste path also pressed Enter (auto-submit or a profile
    /// post-insert Return). Recovery must not blindly re-paste such an item
    /// when the field is now empty (#507). Legacy journals without the field
    /// are treated conservatively as true.
    #[serde(default = "legacy_auto_submit_default")]
    pub auto_submit: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct QueueFile {
    next_seq: u64,
    items: Vec<QueueItem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Ready,
    /// Item is deliverable in this process, but the durable journal could not
    /// be written, so crash recovery is unavailable (#508).
    Degraded,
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
    /// Recovered rows currently being verified/pasted. Their expiry must not
    /// drop them or let a newer ticket overtake the in-flight delivery (#520).
    recovering: BTreeSet<u64>,
}

fn expire_locked(inner: &mut Inner, now: u64, except: Option<u64>) -> Vec<QueueItem> {
    let mut expired = Vec::new();
    let mut retained = Vec::new();
    for item in inner.items.drain(..) {
        let is_expired = item.status == "pending"
            && item.expires_at_ms <= now
            && Some(item.seq) != except
            && !inner.recovering.contains(&item.seq);
        if is_expired {
            inner.unresolved.remove(&item.seq);
            expired.push(item);
        } else {
            retained.push(item);
        }
    }
    inner.items = retained;
    expired
}

impl DeliveryQueue {
    pub fn new(path: Option<PathBuf>) -> Self {
        let file = path
            .as_deref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|raw| serde_json::from_str::<QueueFile>(&raw).ok())
            .unwrap_or_default();
        // #520: live pending items from the previous process join the same
        // FIFO sequence as new dictations immediately; a new ticket cannot
        // overtake them while recovery is still starting. Expired items stay
        // out of `unresolved` so they never block anything.
        let now = now_ms();
        let mut unresolved = BTreeSet::new();
        let mut next_seq = file.next_seq;
        for item in &file.items {
            next_seq = next_seq.max(item.seq);
            if item.status == "pending" && item.expires_at_ms > now {
                unresolved.insert(item.seq);
            }
        }
        Self {
            path,
            inner: Mutex::new(Inner {
                next_seq,
                items: file.items,
                unresolved,
                recovering: BTreeSet::new(),
            }),
            changed: Condvar::new(),
        }
    }

    fn persist_locked(&self, inner: &Inner) -> Result<(), String> {
        let Some(path) = self.path.as_ref() else {
            // #508: without a resolvable data directory the durable journal
            // does not exist; report that explicitly instead of claiming Ready.
            return Err("delivery queue path is unavailable".into());
        };
        let file = QueueFile {
            next_seq: inner.next_seq,
            items: inner.items.clone(),
        };
        let body = serde_json::to_string_pretty(&file)
            .map_err(|error| format!("serialize delivery queue: {error}"))?;
        crate::atomic_file::write_atomic(path, body.as_bytes()).map_err(|error| {
            log::warn!("delivery queue: persist failed: {error}");
            error
        })
    }

    /// Reserve a monotonic sequence number for a new transcription.
    pub fn reserve(&self) -> u64 {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.next_seq += 1;
        let seq = inner.next_seq;
        inner.unresolved.insert(seq);
        let _ = self.persist_locked(&inner);
        seq
    }

    /// Drop a reserved sequence that will never deliver (empty/error/panel).
    pub fn cancel(&self, seq: u64) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.unresolved.remove(&seq);
        inner.recovering.remove(&seq);
        inner.items.retain(|item| item.seq != seq);
        let _ = self.persist_locked(&inner);
        self.changed.notify_all();
    }

    /// Register and persist this item immediately (#521), then wait for all
    /// lower sequences to resolve. Returns `Degraded` when the durable journal
    /// could not be written (#508), `Expired` when the TTL elapsed before its
    /// turn.
    #[allow(clippy::too_many_arguments)]
    pub fn begin(
        &self,
        seq: u64,
        text: &str,
        target_window: isize,
        target_exe: &str,
        history_id: Option<&str>,
        persist: bool,
        auto_submit: bool,
        ttl: Duration,
    ) -> Turn {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let deadline = now_ms().saturating_add(ttl.as_millis() as u64);
        let mut degraded = false;
        // #521: a finished transcript waiting behind an earlier ticket must
        // already be recoverable from the journal, not only after its turn.
        // #503: private / history-disabled dictations never write text to
        // disk; they still take part in FIFO ordering through `unresolved`.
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
                auto_submit,
            });
            if self.persist_locked(&inner).is_err() {
                // Keep delivering in-memory, but the caller gets an explicit
                // non-durable status instead of a false "Ready" (#508).
                inner.items.retain(|item| item.seq != seq);
                degraded = true;
            }
        }
        loop {
            let now = now_ms();
            if now >= deadline {
                inner.unresolved.remove(&seq);
                inner.items.retain(|item| item.seq != seq);
                let _ = self.persist_locked(&inner);
                self.changed.notify_all();
                log::warn!("delivery queue: seq {seq} expired while waiting for an earlier item");
                return Turn::Expired;
            }
            // #520: a recovered pending row may expire while we wait for it;
            // drop its unresolved id so it cannot block newer tickets.
            let expired = expire_locked(&mut inner, now, Some(seq));
            if !expired.is_empty() {
                for item in &expired {
                    log::warn!(
                        "delivery queue: seq {} expired while waiting for its turn; not delivered",
                        item.seq
                    );
                }
                let _ = self.persist_locked(&inner);
                self.changed.notify_all();
            }
            let blocked = inner.unresolved.iter().any(|&other| other < seq);
            if !blocked {
                break;
            }
            // Wake at the earliest expiry among blocking pending rows too, so
            // an item expiring while we wait unblocks us immediately (#520).
            let next_expiry = inner
                .items
                .iter()
                .filter(|item| {
                    item.status == "pending"
                        && item.seq < seq
                        && inner.unresolved.contains(&item.seq)
                        && !inner.recovering.contains(&item.seq)
                })
                .map(|item| item.expires_at_ms)
                .min();
            let wake_at = next_expiry.map(|at| deadline.min(at)).unwrap_or(deadline);
            let remaining = wake_at.saturating_sub(now_ms());
            let (guard, _) = self
                .changed
                .wait_timeout(inner, Duration::from_millis(remaining.max(1)))
                .unwrap_or_else(|e| e.into_inner());
            inner = guard;
        }
        log::info!("delivery queue: seq {seq} is ready to deliver (persisted={persist}, degraded={degraded})");
        if degraded {
            Turn::Degraded
        } else {
            Turn::Ready
        }
    }

    /// Resolve a sequence after the delivery attempt. `status` is
    /// `delivered`, `failed` or `expired`.
    /// Update the persisted auto-submit flag of a waiting item (#507): the
    /// setting can change while the ticket waits for its turn, and recovery
    /// must see the flag the delivery actually used.
    pub fn set_auto_submit(&self, seq: u64, auto_submit: bool) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(item) = inner.items.iter_mut().find(|item| item.seq == seq) else {
            return;
        };
        if item.auto_submit == auto_submit {
            return;
        }
        item.auto_submit = auto_submit;
        let _ = self.persist_locked(&inner);
    }

    pub fn finish(&self, seq: u64, status: &str) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.items.retain(|item| item.seq != seq);
        inner.unresolved.remove(&seq);
        inner.recovering.remove(&seq);
        let _ = self.persist_locked(&inner);
        self.changed.notify_all();
        log::info!("delivery queue: seq {seq} finished ({status})");
    }

    /// Atomically claim a recovered row for verification/paste. Expired rows
    /// are removed here so recovery can never paste them after a newer ticket
    /// was unblocked; a claimed row keeps blocking newer tickets even if its
    /// TTL elapses while the external paste call is still in flight (#520).
    fn claim_recovery(&self, seq: u64, now: u64) -> bool {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        // A row that is already being recovered cannot be claimed twice.
        if inner.recovering.contains(&seq) {
            return false;
        }
        let Some(position) = inner
            .items
            .iter()
            .position(|item| item.seq == seq && item.status == "pending")
        else {
            return false;
        };
        if inner.items[position].expires_at_ms <= now {
            inner.items.remove(position);
            inner.unresolved.remove(&seq);
            inner.recovering.remove(&seq);
            let _ = self.persist_locked(&inner);
            self.changed.notify_all();
            return false;
        }
        inner.recovering.insert(seq);
        true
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
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let expired = expire_locked(&mut inner, now, None);
        if !expired.is_empty() {
            let _ = self.persist_locked(&inner);
            self.changed.notify_all();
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
        auto_submit: bool,
        ttl: Duration,
    ) -> Turn {
        self.queue.begin(
            self.seq,
            text,
            target_window,
            target_exe,
            history_id,
            persist,
            auto_submit,
            ttl,
        )
    }

    /// Refresh the persisted auto-submit flag before the delivery runs (#507).
    pub fn set_auto_submit(&mut self, auto_submit: bool) {
        self.queue.set_auto_submit(self.seq, auto_submit);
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecoveryAction {
    /// The readable target field already contains the transcript: this is the
    /// crash-after-effect-before-finish case (#507). Do not paste again.
    Duplicate,
    /// A readable field is focused, belongs to the target window and does not
    /// contain the text yet: automatic retry is safe.
    Paste,
    /// The result cannot be verified (unreadable/private/terminal field, focus
    /// lost, read failed). Never auto-repeat an insertion into an unreadable
    /// field; expose the text on the clipboard for manual recovery instead.
    Manual,
}

pub(crate) fn recovery_allowed(settings: &crate::settings::Settings, item: &QueueItem) -> bool {
    crate::history::dictation_history_allowed(settings, &item.target_exe)
}

/// Whether the paste path will press a submit key after inserting: normal
/// auto-submit or a profile's post-insert Return (#507). Recovery must treat
/// both as "the field may have been cleared by sending" and never auto-repeat.
pub(crate) fn settings_submits_after_paste(settings: &crate::settings::Settings) -> bool {
    let method = settings.paste_method.as_deref().unwrap_or("clipboard");
    let auto_submit = settings.auto_submit.unwrap_or(false) && method != "none";
    let post_insert_return = settings
        .post_insert
        .as_ref()
        .and_then(|post| post.normalized())
        .is_some_and(|(key, _)| key == "return");
    auto_submit || post_insert_return
}

pub(crate) fn decide_recovery(
    item: &QueueItem,
    submitting: bool,
    read_supported: bool,
    field_text: Option<&str>,
    foreground: isize,
) -> RecoveryAction {
    if !read_supported || item.target_window == 0 {
        return RecoveryAction::Manual;
    }
    let Some(field) = field_text else {
        return RecoveryAction::Manual;
    };
    if field.contains(&item.text) {
        return RecoveryAction::Duplicate;
    }
    // #507: auto-submit may have cleared the field after a successful send;
    // an empty field no longer proves the message was not delivered. The
    // journal flag and the current setting both count: enabling auto-submit
    // while the ticket waited changes what the delivery did.
    if submitting || item.auto_submit {
        return RecoveryAction::Manual;
    }
    if foreground == item.target_window {
        RecoveryAction::Paste
    } else {
        RecoveryAction::Manual
    }
}

fn manual_recovery(app: &AppHandle, item: &QueueItem) -> &'static str {
    let _ = crate::paste::copy_to_clipboard(&item.text);
    let msg = crate::overlay::localized_message(
        app,
        "Диктовка не восстановлена автоматически — текст в буфере обмена",
        "Transcript was not auto-repeated — it is on the clipboard",
    );
    crate::notices::publish(
        app,
        "delivery.manual",
        "warning",
        &msg,
        serde_json::json!({ "seq": item.seq }),
        12_000,
    );
    log::warn!(
        "delivery queue: seq {} needs manual paste (text copied to clipboard)",
        item.seq
    );
    "manual"
}

/// Holds a claimed recovery row until recovery finishes (#520). `release`
/// records the real outcome; `Drop` releases the claim when the field read,
/// paste or notification panics, so a single failed recovery cannot keep every
/// later delivery waiting for its whole TTL until the app restarts.
struct RecoveryClaim {
    queue: Arc<DeliveryQueue>,
    seq: u64,
    released: bool,
}

impl RecoveryClaim {
    fn new(queue: Arc<DeliveryQueue>, seq: u64) -> Self {
        Self {
            queue,
            seq,
            released: false,
        }
    }

    fn release(mut self, status: &str) {
        self.released = true;
        self.queue.finish_recovered(self.seq, status);
    }
}

impl Drop for RecoveryClaim {
    fn drop(&mut self) {
        if !self.released {
            log::warn!(
                "delivery queue: seq {} recovery ended abnormally; releasing its claim",
                self.seq
            );
            self.queue.finish_recovered(self.seq, "failed");
        }
    }
}

/// Recover pending items after a crash without blind duplicate insertion
/// (#507). Expired ones are dropped with a log entry. Live ones are only
/// re-pasted when the target field is readable and verifiably lacks the text;
/// otherwise the transcript is put on the clipboard for manual recovery.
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
        // #503: reload the policy for every row. A privacy/history toggle
        // while an earlier row was being recovered must apply to the next one
        // instead of reusing the snapshot taken before the loop.
        let settings = crate::settings::load(app);
        if !recovery_allowed(&settings, &item) {
            log::warn!(
                "delivery queue: recovered seq {} discarded by current privacy/history policy",
                item.seq
            );
            let _ = queue_with(app, |queue| queue.finish_recovered(item.seq, "discarded"));
            continue;
        }
        // #520: claim the row before any field read/paste. Until
        // finish_recovered it stays in unresolved and is exempt from expiry,
        // so a new dictation cannot overtake a paste that is already running
        // even if the old ticket's TTL elapses mid-call.
        let Some(queue) = queue_arc(app) else {
            continue;
        };
        if !queue.claim_recovery(item.seq, now_ms()) {
            log::warn!(
                "delivery queue: recovered seq {} expired or already claimed; not pasted",
                item.seq
            );
            continue;
        }
        let claim = RecoveryClaim::new(queue, item.seq);
        let outcome = {
            let read_supported = item.target_window != 0
                && crate::insert_verify::read_allowed(&settings, &item.target_exe);
            let field_text = if read_supported {
                crate::corrections::focused_field_text(item.target_window)
            } else {
                None
            };
            // #503: the policy can change while the field is being read; check
            // it again right before any clipboard copy or paste.
            let settings = crate::settings::load(app);
            if !recovery_allowed(&settings, &item) {
                log::warn!(
                    "delivery queue: recovered seq {} discarded by current privacy/history policy",
                    item.seq
                );
                "discarded"
            } else {
                let submitting = item.auto_submit || settings_submits_after_paste(&settings);
                match decide_recovery(
                    &item,
                    submitting,
                    read_supported,
                    field_text.as_deref(),
                    crate::paste::foreground_window(),
                ) {
                    RecoveryAction::Duplicate => {
                        log::info!(
                            "delivery queue: seq {} already present in the target field; suppressing duplicate",
                            item.seq
                        );
                        "duplicate_suppressed"
                    }
                    RecoveryAction::Paste => {
                        if crate::paste::paste_transcript(app, &item.text, item.target_window) {
                            "delivered"
                        } else {
                            manual_recovery(app, &item)
                        }
                    }
                    RecoveryAction::Manual => manual_recovery(app, &item),
                }
            }
        };
        claim.release(outcome);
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
                false,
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
            queue.begin(
                seq1,
                "first",
                1,
                "app",
                None,
                true,
                false,
                Duration::from_secs(10)
            ),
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
                    false,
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
            queue.begin(
                seq,
                "stale",
                1,
                "app",
                None,
                true,
                false,
                Duration::from_secs(60)
            ),
            Turn::Ready
        );
        // Expire with a future clock instead of sleeping: a slow CI runner
        // could otherwise let the first begin() expire before it returns.
        let restored = DeliveryQueue::new(Some(path.clone()));
        let expired = restored.expire_pending(now_ms() + 61_000);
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
            q2.begin(
                seq2,
                "second",
                1,
                "app",
                None,
                true,
                false,
                Duration::from_secs(2),
            )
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
            first.begin("first", 1, "app", None, true, false, Duration::from_secs(2)),
            Turn::Ready
        );
        let started = std::time::Instant::now();
        let waiter = std::thread::spawn(move || {
            let turn = second.begin(
                "second",
                1,
                "app",
                None,
                true,
                false,
                // A long TTL separates "released by finish" from "released by
                // expiry": a regression waits the whole 5 s (#759).
                Duration::from_secs(5),
            );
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
        // The hand-off itself is immediate (Condvar); the budget only has to
        // stay far below the TTL. Three atomic journal writes and thread
        // scheduling on a loaded runner took 462 ms in CI once (#759), which
        // must not fail the test.
        assert!(
            elapsed < Duration::from_secs(2),
            "finish blocked by waiting ticket: {elapsed:?}"
        );
        let _ = std::fs::remove_file(path);
    }
    #[test]
    fn waiting_item_is_persisted_before_earlier_ticket_finishes() {
        let path = temp_path("waiting-persist");
        let _ = std::fs::remove_file(&path);
        let queue = Arc::new(DeliveryQueue::new(Some(path.clone())));
        let seq1 = queue.reserve();
        let seq2 = queue.reserve();
        assert_eq!(
            queue.begin(
                seq1,
                "first",
                1,
                "app",
                None,
                true,
                false,
                Duration::from_secs(5)
            ),
            Turn::Ready
        );
        let q2 = Arc::clone(&queue);
        let waiter = std::thread::spawn(move || {
            q2.begin(
                seq2,
                "second",
                1,
                "app",
                None,
                true,
                false,
                Duration::from_secs(5),
            )
        });
        // Wait until seq2 has written its pending row while still blocked.
        let mut saw_both = false;
        for _ in 0..100 {
            let disk = DeliveryQueue::new(Some(path.clone()));
            let pending = disk.pending();
            if pending.len() == 2 {
                assert_eq!(pending[0].text, "first");
                assert_eq!(pending[1].text, "second");
                saw_both = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            saw_both,
            "waiting transcript was not persisted before its turn"
        );
        queue.finish(seq1, "delivered");
        assert_eq!(waiter.join().unwrap(), Turn::Ready);
        queue.finish(seq2, "delivered");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn persist_failure_reports_degraded_instead_of_ready() {
        let dir =
            std::env::temp_dir().join(format!("vd-delivery-queue-dir-{}", std::process::id()));
        let _ = std::fs::remove_file(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let queue = DeliveryQueue::new(Some(dir.clone()));
        let seq = queue.reserve();
        let turn = queue.begin(
            seq,
            "text",
            1,
            "app",
            None,
            true,
            false,
            Duration::from_secs(5),
        );
        assert_eq!(
            turn,
            Turn::Degraded,
            "write failure must not look like Ready"
        );
        queue.finish(seq, "delivered");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn startup_pending_items_block_new_ticket_until_recovery_finishes() {
        let path = temp_path("startup-order");
        let _ = std::fs::remove_file(&path);
        let old_seq = {
            let old = DeliveryQueue::new(Some(path.clone()));
            let seq = old.reserve();
            assert_eq!(
                old.begin(
                    seq,
                    "older pending",
                    1,
                    "app",
                    None,
                    true,
                    false,
                    Duration::from_secs(30)
                ),
                Turn::Ready
            );
            seq
        };
        let queue = Arc::new(DeliveryQueue::new(Some(path.clone())));
        let new_seq = queue.reserve();
        assert!(new_seq > old_seq);
        let q2 = Arc::clone(&queue);
        let waiter = std::thread::spawn(move || {
            q2.begin(
                new_seq,
                "newest live",
                1,
                "app",
                None,
                true,
                false,
                Duration::from_secs(2),
            )
        });
        std::thread::sleep(Duration::from_millis(120));
        assert!(
            !waiter.is_finished(),
            "new dictation overtook pending recovery item"
        );
        // Mark the old pending item recovered; the waiter should now unblock.
        queue.finish_recovered(old_seq, "delivered");
        assert_eq!(waiter.join().unwrap(), Turn::Ready);
        queue.finish(new_seq, "delivered");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn expired_startup_items_do_not_block_new_tickets() {
        let path = temp_path("startup-expired");
        let _ = std::fs::remove_file(&path);
        {
            let old = DeliveryQueue::new(Some(path.clone()));
            let seq = old.reserve();
            old.begin(
                seq,
                "stale",
                1,
                "app",
                None,
                true,
                false,
                Duration::from_millis(1),
            );
        }
        std::thread::sleep(Duration::from_millis(5));
        let queue = DeliveryQueue::new(Some(path.clone()));
        let seq = queue.reserve();
        assert_eq!(
            queue.begin(
                seq,
                "fresh",
                1,
                "app",
                None,
                true,
                false,
                Duration::from_secs(2)
            ),
            Turn::Ready,
            "expired pending item blocked a new dictation"
        );
        queue.finish(seq, "delivered");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn recovery_never_repastes_into_unreadable_field() {
        let item = QueueItem {
            seq: 1,
            text: "hello".into(),
            target_window: 42,
            target_exe: "app".into(),
            history_id: None,
            created_at_ms: 0,
            expires_at_ms: u64::MAX,
            status: "pending".into(),
            auto_submit: false,
        };
        // Crash after effect before finish: unreadable field cannot confirm
        // delivery, so recovery must not inject a second copy.
        assert_eq!(
            decide_recovery(&item, false, false, None, 42),
            RecoveryAction::Manual
        );
        assert_eq!(
            decide_recovery(&item, false, true, None, 42),
            RecoveryAction::Manual
        );
        // Readable field already containing the transcript: duplicate.
        assert_eq!(
            decide_recovery(&item, false, true, Some("prefix hello suffix"), 42),
            RecoveryAction::Duplicate
        );
        // Readable field without text and still focused: safe retry.
        assert_eq!(
            decide_recovery(&item, false, true, Some("prefix "), 42),
            RecoveryAction::Paste
        );
        // Focus moved elsewhere: manual clipboard, no blind retry.
        assert_eq!(
            decide_recovery(&item, false, true, Some("prefix "), 7),
            RecoveryAction::Manual
        );
    }
    #[test]
    fn undetermined_data_dir_reports_degraded_instead_of_ready() {
        let queue = DeliveryQueue::new(None);
        let seq = queue.reserve();
        assert_eq!(
            queue.begin(
                seq,
                "text",
                1,
                "app",
                None,
                true,
                false,
                Duration::from_secs(5)
            ),
            Turn::Degraded,
            "missing data dir must not claim a durable Ready state"
        );
        queue.finish(seq, "delivered");
    }

    #[test]
    fn pending_that_expires_after_load_does_not_block_new_ticket() {
        let path = temp_path("expire-after-load");
        let _ = std::fs::remove_file(&path);
        let old_seq = {
            let old = DeliveryQueue::new(Some(path.clone()));
            let seq = old.reserve();
            assert_eq!(
                old.begin(
                    seq,
                    "short pending",
                    1,
                    "app",
                    None,
                    true,
                    false,
                    // A 1 s TTL survives a slow journal write on a loaded
                    // runner (80 ms made the begin itself return Expired,
                    // #764); the wait after the reload stays well under the
                    // 3 s bound.
                    Duration::from_millis(1_000)
                ),
                Turn::Ready
            );
            seq
        };
        // Loaded immediately while the pending row is still live -> it enters
        // unresolved and the new ticket starts waiting before it expires.
        let queue = DeliveryQueue::new(Some(path.clone()));
        let started = std::time::Instant::now();
        let seq = queue.reserve();
        assert_eq!(
            queue.begin(
                seq,
                "fresh",
                1,
                "app",
                None,
                true,
                false,
                Duration::from_secs(2)
            ),
            Turn::Ready
        );
        assert!(
            started.elapsed() < Duration::from_millis(3_000),
            "expired pending id blocked the new ticket: {:?}",
            started.elapsed()
        );
        assert!(queue.pending().iter().all(|item| item.seq != old_seq));
        queue.finish(seq, "delivered");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn in_flight_recovery_keeps_blocking_new_ticket_after_expiry() {
        let path = temp_path("recovery-in-flight");
        let _ = std::fs::remove_file(&path);
        let queue = Arc::new(DeliveryQueue::new(Some(path.clone())));
        let old_seq = queue.reserve();
        assert_eq!(
            queue.begin(
                old_seq,
                "older recovery",
                1,
                "app",
                None,
                true,
                false,
                // Long enough to survive a slow journal write on a loaded
                // runner (#764); the expiry below is simulated by passing a
                // future clock instead of sleeping through a tiny TTL.
                Duration::from_secs(2)
            ),
            Turn::Ready
        );
        assert!(queue.claim_recovery(old_seq, now_ms()));
        // The old ticket's TTL has elapsed while recovery's external paste
        // runs: the simulated clock is far past the deadline.
        assert!(
            queue.expire_pending(now_ms() + 60_000).is_empty(),
            "in-flight recovery row must not be expired away"
        );
        let new_seq = queue.reserve();
        let q2 = Arc::clone(&queue);
        let waiter = std::thread::spawn(move || {
            q2.begin(
                new_seq,
                "new transcript",
                1,
                "app",
                None,
                true,
                false,
                Duration::from_secs(2),
            )
        });
        std::thread::sleep(Duration::from_millis(80));
        assert!(
            !waiter.is_finished(),
            "new transcript overtook an in-flight recovery after expiry"
        );
        queue.finish_recovered(old_seq, "delivered");
        assert_eq!(waiter.join().unwrap(), Turn::Ready);
        queue.finish(new_seq, "delivered");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn recovery_claim_is_released_when_the_recovery_path_panics() {
        let path = temp_path("recovery-panic-release");
        let _ = std::fs::remove_file(&path);
        let queue = Arc::new(DeliveryQueue::new(Some(path.clone())));
        let old_seq = queue.reserve();
        assert_eq!(
            queue.begin(
                old_seq,
                "older recovery",
                1,
                "app",
                None,
                true,
                false,
                Duration::from_secs(3)
            ),
            Turn::Ready
        );
        assert!(queue.claim_recovery(old_seq, now_ms()));
        // A row that is already being recovered cannot be claimed twice.
        assert!(!queue.claim_recovery(old_seq, now_ms()));
        let claimed = Arc::clone(&queue);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _claim = RecoveryClaim::new(claimed, old_seq);
            panic!("simulated panic in the recovery path");
        }));
        assert!(panicked.is_err());
        // Drop released the claim: the row is gone and a new ticket does not
        // wait for its TTL.
        assert!(queue.pending().is_empty());
        let new_seq = queue.reserve();
        let started = std::time::Instant::now();
        assert_eq!(
            queue.begin(
                new_seq,
                "new transcript",
                1,
                "app",
                None,
                true,
                false,
                Duration::from_secs(2)
            ),
            Turn::Ready
        );
        // Well below the 3 s TTL, but wide enough for a loaded CI runner:
        // the point is that the new ticket does not wait for the TTL.
        assert!(started.elapsed() < Duration::from_millis(1500));
        queue.finish(new_seq, "delivered");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn recovery_does_not_repaste_an_auto_submitted_item() {
        let item = QueueItem {
            seq: 1,
            text: "sent message".into(),
            target_window: 42,
            target_exe: "chat".into(),
            history_id: None,
            created_at_ms: 0,
            expires_at_ms: u64::MAX,
            status: "pending".into(),
            auto_submit: true,
        };
        // The field is empty again because Enter cleared it after sending.
        assert_eq!(
            decide_recovery(&item, true, true, Some(""), 42),
            RecoveryAction::Manual,
            "auto-submitted item must not be pasted again into a cleared field"
        );
        // A non-auto-submit item may still retry after readable verification.
        let mut plain = item.clone();
        plain.auto_submit = false;
        assert_eq!(
            decide_recovery(&plain, false, true, Some(""), 42),
            RecoveryAction::Paste
        );
    }
    #[test]
    fn profile_post_insert_return_marks_queue_item_as_submitted() {
        let mut settings = crate::settings::Settings::default();
        assert!(!settings_submits_after_paste(&settings));
        settings.auto_submit = Some(true);
        assert!(settings_submits_after_paste(&settings));
        settings.paste_method = Some("none".into());
        assert!(!settings_submits_after_paste(&settings));
        settings.paste_method = None;
        settings.auto_submit = Some(false);
        settings.post_insert = Some(crate::app_modes::PostInsert {
            enabled: true,
            key: "return".into(),
            delay_ms: 120,
        });
        assert!(settings_submits_after_paste(&settings));
        settings.post_insert.as_mut().unwrap().key = "tab".into();
        assert!(!settings_submits_after_paste(&settings));
        settings.post_insert.as_mut().unwrap().enabled = false;
        assert!(!settings_submits_after_paste(&settings));
    }

    #[test]
    fn recovery_policy_uses_current_private_and_history_settings() {
        let mut item = QueueItem {
            seq: 1,
            text: "private text".into(),
            target_window: 42,
            target_exe: "vault.exe".into(),
            history_id: None,
            created_at_ms: 0,
            expires_at_ms: u64::MAX,
            status: "pending".into(),
            auto_submit: false,
        };
        let mut settings = crate::settings::Settings::default();
        assert!(recovery_allowed(&settings, &item));
        settings.private_apps = Some(vec!["vault.exe".into()]);
        assert!(!recovery_allowed(&settings, &item));
        settings.private_apps = None;
        settings.save_history = Some(false);
        assert!(!recovery_allowed(&settings, &item));
        settings.save_history = Some(true);
        item.target_exe = "notepad.exe".into();
        assert!(recovery_allowed(&settings, &item));
    }
}
