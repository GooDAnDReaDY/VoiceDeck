//! Crash recovery (#276): an active session appends its raw input to a spool
//! file. A clean stop removes it; a leftover spool is converted into a
//! History entry at the next start, so a crash never loses a recording.
//!
//! The audio callback only converts samples and hands them to a bounded
//! channel: disk I/O happens on a writer thread, never inside the callback.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager};

/// Two hours of raw input is the spool ceiling.
const MAX_SECONDS: u64 = 2 * 60 * 60;
/// Restoring a crash clip keeps the most recent ten minutes: a full spool is
/// decoded in blocks, never slurped into memory at once.
const MAX_RESTORE_SECONDS: u64 = 10 * 60;
const MAX_RESTORE_MONO: usize = MAX_RESTORE_SECONDS as usize * 16_000;
/// Backpressure budget: 64 callbacks of a few hundred samples each.
const QUEUE_DEPTH: usize = 64;

#[derive(Serialize, Deserialize)]
struct Meta {
    source: String,
    rate: u32,
    channels: u16,
    started_at: u64,
}

enum Msg {
    Samples(Vec<i16>),
    Discard,
    Seal,
}

struct Active {
    session: u64,
    rate: u32,
    channels: u16,
    tx: SyncSender<Msg>,
    handle: std::thread::JoinHandle<()>,
    pcm: PathBuf,
    meta: PathBuf,
    full_logged: AtomicBool,
    format_logged: AtomicBool,
}

struct Sealed {
    session: u64,
    pcm: PathBuf,
    meta: PathBuf,
}

static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);
/// Spools sealed at Stop and kept recoverable until History/journal accepts
/// the result. Each entry is scoped to the dictation session that created it:
/// a newer start, commit or cancel must never touch another session's spool
/// (#589).
static SEALED: Mutex<Vec<Sealed>> = Mutex::new(Vec::new());
/// The session that may write to the spool. Zero means no session: callbacks
/// that outlive a stop (keep-alive, lazy close) must not create a new file.
static CURRENT_SESSION: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn dir(app: &tauri::AppHandle) -> Option<PathBuf> {
    Some(app.path().app_data_dir().ok()?.join("recovery"))
}

fn spool_cap(rate: u32, channels: u16) -> u64 {
    u64::from(rate) * u64::from(channels.max(1)) * 2 * MAX_SECONDS
}

fn spawn_writer(
    pcm: PathBuf,
    meta: PathBuf,
    meta_bytes: Vec<u8>,
    cap: u64,
) -> (SyncSender<Msg>, std::thread::JoinHandle<()>) {
    let (tx, rx) = sync_channel::<Msg>(QUEUE_DEPTH);
    let handle = std::thread::spawn(move || {
        // All disk I/O belongs to this thread: the caller runs in the audio
        // callback and must never wait on the filesystem.
        let created = (|| -> std::io::Result<File> {
            if let Some(parent) = pcm.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let file = OpenOptions::new().create_new(true).write(true).open(&pcm)?;
            std::fs::write(&meta, &meta_bytes)?;
            Ok(file)
        })();
        let mut file = match created {
            Ok(file) => file,
            Err(e) => {
                log::warn!("recovery: could not create the spool: {e}");
                let _ = std::fs::remove_file(&pcm);
                let _ = std::fs::remove_file(&meta);
                return;
            }
        };
        let mut written = 0u64;
        let mut capped = false;
        while let Ok(message) = rx.recv() {
            match message {
                Msg::Samples(samples) => {
                    if capped {
                        continue;
                    }
                    let mut bytes = Vec::with_capacity(samples.len() * 2);
                    for sample in samples {
                        bytes.extend_from_slice(&sample.to_le_bytes());
                    }
                    if written + bytes.len() as u64 > cap {
                        capped = true;
                        log::warn!("recovery: spool reached its {MAX_SECONDS}s ceiling");
                        continue;
                    }
                    if file.write_all(&bytes).is_err() {
                        log::warn!("recovery: spool write failed; dropping it");
                        let _ = std::fs::remove_file(&pcm);
                        let _ = std::fs::remove_file(&meta);
                        return;
                    }
                    written += bytes.len() as u64;
                }
                Msg::Discard => {
                    let _ = std::fs::remove_file(&pcm);
                    let _ = std::fs::remove_file(&meta);
                    return;
                }
                Msg::Seal => return,
            }
        }
    });
    (tx, handle)
}

/// Arm the spool for one dictation session. Only an unsealed active spool is
/// discarded: sealed spools from earlier dictations may still be waiting for
/// transcription/History and must stay recoverable (#589). A private-app
/// session or a session with history saving off is never armed, so a crash
/// cannot persist its audio (#488).
pub fn begin(session: u64, source: &str, suppress: bool) {
    CURRENT_SESSION.store(0, Ordering::SeqCst);
    if let Some(active) = ACTIVE.lock().ok().and_then(|mut guard| guard.take()) {
        let _ = active.tx.send(Msg::Discard);
        drop(active.tx);
        let _ = active.handle.join();
    }
    if session == 0 {
        return;
    }
    if suppress {
        log::info!("recovery: session suppressed ({source}); crash spool disabled");
        return;
    }
    CURRENT_SESSION.store(session, Ordering::SeqCst);
    log::info!("recovery: spool armed for session {session} ({source})");
}

/// Append interleaved input to the active spool. Callbacks from an older
/// session, a stopped stream, or a different input format are dropped before
/// they touch the filesystem.
pub fn append(
    app: &tauri::AppHandle,
    session: u64,
    source: &str,
    samples: &[f32],
    rate: u32,
    channels: u16,
) {
    append_to(dir(app), session, source, samples, rate, channels);
}

fn append_to(
    dir: Option<PathBuf>,
    session: u64,
    source: &str,
    samples: &[f32],
    rate: u32,
    channels: u16,
) {
    if samples.is_empty() || rate < 8_000 || channels == 0 {
        return;
    }
    if session == 0 || CURRENT_SESSION.load(Ordering::SeqCst) != session {
        return;
    }
    let Ok(mut guard) = ACTIVE.lock() else {
        return;
    };
    // Re-check after taking ACTIVE: a callback that passed the lock-free
    // check above may have been paused while discard() cleared the session and
    // removed the spool; it must not open a new file after discard finished
    // (#488 follow-up).
    if CURRENT_SESSION.load(Ordering::SeqCst) != session {
        return;
    }
    if guard.is_none() {
        let Some(dir) = dir else {
            return;
        };
        let id = format!("{}-{}", now_ms(), rand::random::<u32>());
        let pcm = dir.join(format!("{id}.pcm"));
        let meta = dir.join(format!("{id}.json"));
        let meta_bytes = serde_json::to_vec(&Meta {
            source: source.to_string(),
            rate,
            channels,
            started_at: now_ms(),
        })
        .unwrap_or_default();
        let (tx, handle) = spawn_writer(
            pcm.clone(),
            meta.clone(),
            meta_bytes,
            spool_cap(rate, channels),
        );
        *guard = Some(Active {
            session,
            rate,
            channels,
            tx,
            handle,
            pcm,
            meta,
            full_logged: AtomicBool::new(false),
            format_logged: AtomicBool::new(false),
        });
        log::info!("recovery: spool created for {source} at {rate} Hz, {channels} ch");
    }
    let Some(active) = guard.as_ref() else {
        return;
    };
    if active.session != session {
        return;
    }
    if active.rate != rate || active.channels != channels {
        if !active.format_logged.swap(true, Ordering::Relaxed) {
            log::warn!(
                "recovery: input format changed to {rate} Hz/{channels} ch; keeping the first spool format"
            );
        }
        return;
    }
    let values: Vec<i16> = samples
        .iter()
        .map(|sample| (sample.clamp(-1.0, 1.0) * 32767.0) as i16)
        .collect();
    if active.tx.try_send(Msg::Samples(values)).is_err()
        && !active.full_logged.swap(true, Ordering::Relaxed)
    {
        log::warn!("recovery: writer queue is full; dropping samples");
    }
}

/// A normal Stop seals the spool instead of deleting it immediately: the
/// audio stays recoverable until History or the delivery journal publishes
/// the result. Callbacks still in flight see session zero and stop writing.
pub fn seal() {
    CURRENT_SESSION.store(0, Ordering::SeqCst);
    let active = ACTIVE.lock().ok().and_then(|mut guard| guard.take());
    if let Some(active) = active {
        let _ = active.tx.send(Msg::Seal);
        drop(active.tx);
        let _ = active.handle.join();
        if let Ok(mut sealed) = SEALED.lock() {
            sealed.push(Sealed {
                session: active.session,
                pcm: active.pcm,
                meta: active.meta,
            });
        }
    }
}

fn remove_sealed_where(matches: impl Fn(u64) -> bool) {
    let mut keep = Vec::new();
    if let Ok(mut sealed) = SEALED.lock() {
        for entry in std::mem::take(&mut *sealed) {
            if matches(entry.session) {
                let _ = std::fs::remove_file(entry.pcm);
                let _ = std::fs::remove_file(entry.meta);
            } else {
                keep.push(entry);
            }
        }
        *sealed = keep;
    }
}

/// Remove only sealed spools belonging to `session` after its transcript is
/// durably recorded. Other sessions may still be recognizing or recording.
pub fn commit(session: u64) {
    if session == 0 {
        return;
    }
    remove_sealed_where(|owner| owner == session);
}

/// Discard the active spool of one cancelled session without touching sealed
/// spools from other dictations. Used by capture-cancel paths; a graceful
/// shutdown may have already sealed the same session.
pub fn discard_active(session: u64) {
    if session == 0 {
        return;
    }
    if CURRENT_SESSION.load(Ordering::SeqCst) == session {
        CURRENT_SESSION.store(0, Ordering::SeqCst);
    }
    let active = ACTIVE.lock().ok().and_then(|mut guard| {
        if guard.as_ref().map(|a| a.session) == Some(session) {
            guard.take()
        } else {
            None
        }
    });
    if let Some(active) = active {
        let _ = active.tx.send(Msg::Discard);
        drop(active.tx);
        let _ = active.handle.join();
    }
}

/// Discard both active and sealed spools of one specific session (for example
/// a streaming session cancelled after Stop sealed its spool).
pub fn discard_session(session: u64) {
    if session == 0 {
        return;
    }
    discard_active(session);
    remove_sealed_where(|owner| owner == session);
}

/// History-off discards every active and sealed spool: nothing may be
/// recovered once the user disables history saving. Callbacks still in flight
/// see session zero and stop writing.
pub fn discard_all() {
    CURRENT_SESSION.store(0, Ordering::SeqCst);
    if let Some(active) = ACTIVE.lock().ok().and_then(|mut guard| guard.take()) {
        let _ = active.tx.send(Msg::Discard);
        drop(active.tx);
        let _ = active.handle.join();
    }
    remove_sealed_where(|_| true);
}

/// Decode a spool in fixed blocks and keep the last ten minutes of mono
/// audio. A two-hour spool never materializes as one multi-gigabyte Vec.
fn decode_spool(path: &std::path::Path, meta: &Meta) -> Option<Vec<f32>> {
    if meta.rate < 8_000 || meta.channels == 0 {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut reader = std::io::BufReader::with_capacity(256 * 1024, file);
    let mut pipeline = vd_core::audio::AudioPipeline::new(
        &vd_core::audio::CaptureConfig::default(),
        meta.rate,
        meta.channels,
    );
    pipeline.set_recording(true);
    let channels = meta.channels as usize;
    let mut pending: Vec<f32> = Vec::with_capacity(32 * 1024);
    let mut mono: VecDeque<f32> = VecDeque::with_capacity(MAX_RESTORE_MONO);
    let mut raw = [0u8; 64 * 1024];
    let mut carry: Option<u8> = None;
    loop {
        let n = reader.read(&mut raw).ok()?;
        if n == 0 {
            break;
        }
        for &byte in &raw[..n] {
            match carry.take() {
                None => carry = Some(byte),
                Some(lo) => pending.push(i16::from_le_bytes([lo, byte]) as f32 / 32768.0),
            }
        }
        if pending.len() >= 16_384 {
            let keep = pending.len() - pending.len() % channels;
            pipeline.push_interleaved(&pending[..keep]);
            pending.drain(..keep);
            for sample in pipeline.take_store().drain() {
                if mono.len() == MAX_RESTORE_MONO {
                    mono.pop_front();
                }
                mono.push_back(sample);
            }
        }
    }
    if !pending.is_empty() {
        let keep = pending.len() - pending.len() % channels;
        if keep > 0 {
            pipeline.push_interleaved(&pending[..keep]);
        }
    }
    for sample in pipeline.take_store().drain() {
        if mono.len() == MAX_RESTORE_MONO {
            mono.pop_front();
        }
        mono.push_back(sample);
    }
    Some(mono.into_iter().collect())
}

fn purge_spools(dir: &std::path::Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if (ext == "json" || ext == "pcm") && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Turn leftover spools into History entries. Runs once at startup.
pub fn recover_on_startup(app: &tauri::AppHandle) {
    let Some(dir) = dir(app) else {
        return;
    };
    if !crate::settings::load(app).save_history_enabled() {
        let removed = purge_spools(&dir);
        if removed > 0 {
            log::info!(
                "recovery: history saving is off; discarded {removed} leftover spool file(s)"
            );
        }
        return;
    }
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    let scan_started_ms = now_ms();
    // Snapshot the directory before decoding any large old spool. A live
    // dictation started while recovery is still running creates a new spool
    // after this point and must not be mistaken for a crashed session.
    let paths: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    let mut recovered = 0usize;
    for path in paths {
        let Ok(raw) = std::fs::read(&path) else {
            continue;
        };
        let Ok(meta) = serde_json::from_slice::<Meta>(&raw) else {
            let _ = std::fs::remove_file(&path);
            continue;
        };
        if meta.started_at >= scan_started_ms {
            // Created after this recovery pass began: it belongs to a live
            // session, not to the crashed previous run.
            continue;
        }
        let pcm = path.with_extension("pcm");
        let Some(mono) = decode_spool(&pcm, &meta) else {
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_file(&pcm);
            continue;
        };
        if mono.len() < 1_600 {
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_file(&pcm);
            continue;
        }
        match crate::history::record_recovered(app, &mono, &meta.source) {
            Ok(_) => {
                // The spool is removed only after History owns the audio: a
                // failed write must leave the crash recording for the next
                // launch instead of losing it.
                let _ = std::fs::remove_file(&path);
                let _ = std::fs::remove_file(&pcm);
                recovered += 1;
                log::info!(
                    "recovery: restored a {:.1}s recording from an unexpected exit",
                    mono.len() as f32 / 16_000.0
                );
            }
            Err(e) => log::warn!("recovery: could not record the recovered audio: {e}"),
        }
    }
    if recovered > 0 {
        let _ = app.emit("history-updated", ());
        let _ = app.emit("recovery-restored", recovered);
    }
}

#[cfg(test)]
mod writer_tests {
    use super::{spawn_writer, Msg};

    #[test]
    fn writer_creates_and_discards_the_spool_off_thread() {
        let dir = std::env::temp_dir().join(format!("vd-recovery-writer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let pcm = dir.join("a.pcm");
        let meta = dir.join("a.json");
        let (tx, handle) = spawn_writer(pcm.clone(), meta.clone(), b"{}".to_vec(), 1024);
        for _ in 0..200 {
            if meta.is_file() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(pcm.is_file());
        assert!(meta.is_file());
        tx.send(Msg::Samples(vec![1, 2, 3])).unwrap();
        tx.send(Msg::Discard).unwrap();
        drop(tx);
        handle.join().unwrap();
        assert!(!pcm.exists());
        assert!(!meta.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod privacy_tests {
    use super::*;

    /// The spool session is process-global; these two tests must not run
    /// concurrently or one would clear the other's armed session.
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn a_private_session_leaves_no_spool_after_a_simulated_crash() {
        let _serial = SERIAL.lock().unwrap();
        let dir = std::env::temp_dir().join(format!("vd-private-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        begin(9_001, "mic", true);
        assert_eq!(CURRENT_SESSION.load(Ordering::SeqCst), 0);
        append_to(
            Some(dir.clone()),
            9_001,
            "mic",
            &vec![0.25f32; 3_200],
            16_000,
            1,
        );
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            0,
            "a private session must not create a recovery file"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_history_off_session_leaves_no_spool_after_a_simulated_crash() {
        let _serial = SERIAL.lock().unwrap();
        let dir = std::env::temp_dir().join(format!("vd-history-off-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        begin(9_003, "mic", true);
        assert_eq!(CURRENT_SESSION.load(Ordering::SeqCst), 0);
        append_to(
            Some(dir.clone()),
            9_003,
            "mic",
            &vec![0.25f32; 3_200],
            16_000,
            1,
        );
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            0,
            "a suppressed session must not create a recovery file"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn history_off_startup_purges_leftover_spools() {
        let dir = std::env::temp_dir().join(format!("vd-recovery-purge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.json"), b"{}").unwrap();
        std::fs::write(dir.join("a.pcm"), b"pcm").unwrap();
        std::fs::write(dir.join("keep.txt"), b"keep").unwrap();
        assert_eq!(purge_spools(&dir), 2);
        assert!(!dir.join("a.json").exists());
        assert!(!dir.join("a.pcm").exists());
        assert!(dir.join("keep.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_public_session_still_arms_and_discards_a_spool() {
        let _serial = SERIAL.lock().unwrap();
        let dir = std::env::temp_dir().join(format!("vd-public-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        begin(9_002, "mic", false);
        append_to(
            Some(dir.clone()),
            9_002,
            "mic",
            &vec![0.25f32; 3_200],
            16_000,
            1,
        );
        for _ in 0..200 {
            if std::fs::read_dir(&dir).unwrap().count() > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(std::fs::read_dir(&dir).unwrap().count() > 0);
        discard_all();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        // Turning history off mid-recording discards the spool; the next
        // audio callback must not recreate a .pcm file for the old session.
        append_to(
            Some(dir.clone()),
            9_002,
            "mic",
            &vec![0.25f32; 3_200],
            16_000,
            1,
        );
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            0,
            "append after discard must not write a new spool"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sealed_spool_survives_until_commit_and_cancel_still_discards() {
        let _serial = SERIAL.lock().unwrap();
        let dir = std::env::temp_dir().join(format!("vd-sealed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        discard_all();
        begin(9_004, "mic", false);
        append_to(
            Some(dir.clone()),
            9_004,
            "mic",
            &vec![0.25f32; 32_000],
            16_000,
            1,
        );
        seal();
        let pcm = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .find(|path| path.extension().and_then(|e| e.to_str()) == Some("pcm"))
            .expect("sealed pcm exists");
        let meta_path = pcm.with_extension("json");
        assert!(meta_path.is_file());
        assert_eq!(std::fs::metadata(&pcm).unwrap().len(), 64_000);
        let meta: Meta = serde_json::from_slice(&std::fs::read(&meta_path).unwrap()).unwrap();
        let restored = decode_spool(&pcm, &meta).expect("sealed spool decodes");
        assert!(
            restored.len() >= 31_000,
            "sealed audio is recoverable: {}",
            restored.len()
        );
        commit(9_004);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);

        begin(9_005, "mic", false);
        append_to(
            Some(dir.clone()),
            9_005,
            "mic",
            &vec![0.25f32; 3_200],
            16_000,
            1,
        );
        discard_session(9_005);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_session_and_its_commit_keep_an_earlier_sealed_spool() {
        let _serial = SERIAL.lock().unwrap();
        let dir_a = std::env::temp_dir().join(format!("vd-sealed-a-{}", std::process::id()));
        let dir_b = std::env::temp_dir().join(format!("vd-sealed-b-{}", std::process::id()));
        for dir in [&dir_a, &dir_b] {
            let _ = std::fs::remove_dir_all(dir);
            std::fs::create_dir_all(dir).unwrap();
        }
        discard_all();

        begin(9_010, "mic", false);
        append_to(
            Some(dir_a.clone()),
            9_010,
            "mic",
            &vec![0.25f32; 32_000],
            16_000,
            1,
        );
        seal();
        let files_a: Vec<_> = std::fs::read_dir(&dir_a)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        assert_eq!(files_a.len(), 2);

        // Starting B must not touch A's sealed spool while A is still being
        // recognized; a crash here has to recover both recordings.
        begin(9_011, "mic", false);
        assert!(files_a.iter().all(|path| path.is_file()));
        append_to(
            Some(dir_b.clone()),
            9_011,
            "mic",
            &vec![0.5f32; 3_200],
            16_000,
            1,
        );
        seal();
        let files_b: Vec<_> = std::fs::read_dir(&dir_b)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        assert_eq!(files_b.len(), 2);

        // Committing B must leave A's sealed spool intact, and deleting A
        // afterwards must not remove B's already committed files.
        commit(9_011);
        assert!(files_a.iter().all(|path| path.is_file()));
        assert!(files_b.iter().all(|path| !path.exists()));
        discard_session(9_010);
        assert!(files_a.iter().all(|path| !path.exists()));

        let _ = std::fs::remove_dir_all(&dir_a);
        let _ = std::fs::remove_dir_all(&dir_b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spool_cap_scales_with_the_format() {
        assert_eq!(spool_cap(16_000, 1), 16_000 * 2 * MAX_SECONDS);
        assert_eq!(spool_cap(48_000, 2), 48_000 * 2 * 2 * MAX_SECONDS);
        assert_eq!(spool_cap(48_000, 0), 48_000 * 2 * MAX_SECONDS);
    }

    #[test]
    fn interleaved_pcm_decodes_in_blocks() {
        let dir = std::env::temp_dir().join(format!("vd-recovery-decode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("a.pcm");
        let mut bytes = Vec::new();
        for index in 0..800 {
            let value = if index % 2 == 0 { 0.5f32 } else { -0.5 };
            bytes.extend_from_slice(&((value * 32767.0) as i16).to_le_bytes());
        }
        std::fs::write(&path, &bytes).expect("write pcm");
        let meta = Meta {
            source: "mic".into(),
            rate: 16_000,
            channels: 1,
            started_at: 0,
        };
        let restored = decode_spool(&path, &meta).expect("decode pcm");
        assert!(!restored.is_empty());
        assert!(restored.iter().any(|sample| sample.abs() > 0.3));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_pcm_is_ignored() {
        let meta = Meta {
            source: "mic".into(),
            rate: 16_000,
            channels: 1,
            started_at: 0,
        };
        assert!(decode_spool(std::path::Path::new("/nonexistent/none.pcm"), &meta).is_none());
    }
}
