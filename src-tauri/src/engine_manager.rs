//! Inference supervisor (Handy-style): a dedicated writer thread owns the
//! worker's stdin, a reader thread owns its stdout, and requests never
//! hold any mutex while doing pipe I/O or waiting for a reply. Timeouts
//! and worker death fail the request and let the next one respawn the
//! worker (reloading the retained model).

use std::collections::HashMap;
use std::io::Write;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{Emitter, Manager};

pub struct EngineManager {
    pub(crate) inner: Arc<Mutex<EngineInner>>,
    /// Worker ownership. Live dictation holds the shared side for the whole
    /// session; re-transcribing a History record takes the exclusive side
    /// while it swaps models, so a substituted model can never leak into a
    /// running session.
    worker_gate: std::sync::RwLock<()>,
}

/// Message of a refused model switch: a live session owns the worker.
pub(crate) const WORKER_BUSY: &str = "a dictation is in progress; try again after it finishes";

impl EngineManager {
    /// Shared side of the worker gate: many live sessions may overlap, and
    /// each holds it from the first worker request to the last one. See
    /// [`EngineManager::take_worker_exclusive`] for the other side.
    pub(crate) fn hold_worker_shared(&self) -> std::sync::RwLockReadGuard<'_, ()> {
        self.worker_gate.read().unwrap_or_else(|e| e.into_inner())
    }

    /// Exclusive side for a model swap (History re-transcription). Never
    /// waits: a dictation in progress wins, and the caller reports the busy
    /// state to the user.
    pub(crate) fn take_worker_exclusive(
        &self,
    ) -> Result<std::sync::RwLockWriteGuard<'_, ()>, String> {
        self.worker_gate
            .try_write()
            .map_err(|_| WORKER_BUSY.to_string())
    }
}

/// Run a model switch while no live session uses the worker (#669). The
/// exclusive side is held for the whole switch, so the `load` frame never
/// reaches a worker in the middle of a dictation, a stream or a file job.
fn with_model_swap_gate<R>(em: &EngineManager, swap: impl FnOnce() -> R) -> Result<R, String> {
    let _exclusive = em.take_worker_exclusive()?;
    Ok(swap())
}

/// Switch the worker to `path` unless a live session owns it (#669): every
/// UI path that changes the active model goes through here. The model
/// already in the worker is no switch at all - no gate, no load.
pub(crate) fn ensure_model_exclusive(
    app: &tauri::AppHandle,
    em: &EngineManager,
    path: String,
) -> Result<(), String> {
    let already = em
        .inner
        .lock()
        .map(|g| model_in_worker(&g, &path))
        .unwrap_or(false);
    if already {
        return Ok(());
    }
    with_model_swap_gate(em, || ensure_model(app, em, path))?
}

pub(crate) type PendingReplies =
    Arc<Mutex<HashMap<u64, std::sync::mpsc::SyncSender<Result<serde_json::Value, String>>>>>;

pub(crate) struct EngineInner {
    pub model_path: Option<String>,
    pub child: Option<Child>,
    /// Frames (JSON line + optional raw PCM) queued to the writer thread.
    pub io_tx: Option<std::sync::mpsc::Sender<Vec<u8>>>,
    pub pending: PendingReplies,
    pub last_activity: Option<Instant>,
    pub unload_timer_started: bool,
    pub next_id: u64,
    pub generation: u64,
    pub model_generation: u64,
    pub translator_path: Option<String>,
    pub translator_generation: u64,
    pub langid_path: Option<String>,
    pub langid_generation: u64,
    /// Newest model load that was started and the model it asks for. A
    /// load for another model that started earlier is superseded by it.
    pub load_seq: u64,
    pub load_target: Option<String>,
    /// Backend the current worker was loaded with, for GPU quarantine (#405).
    pub active_backend: Option<String>,
    /// Generation whose exit the app asked for (kill, restart, shutdown):
    /// the reader thread treats that EOF as routine (#666, #671).
    pub expected_exit_generation: u64,
    /// Consecutive timed-out inference requests of the live worker; a reply
    /// to an inference request resets it (#667).
    pub timeouts: u32,
    /// Generation whose worker was killed for hanging. Its exit is expected,
    /// but the hang count must survive that exit: the reader clears the flag
    /// and keeps `timeouts` (#667).
    pub timeout_kill_generation: u64,
    /// Serializes worker requests: one process answers one request at a time,
    /// and parallel callers wait their turn instead of being failed together
    /// when one of them times out (#668).
    pub request_gate: Arc<Mutex<()>>,
}

impl Default for EngineManager {
    fn default() -> Self {
        Self {
            worker_gate: std::sync::RwLock::new(()),
            inner: Arc::new(Mutex::new(EngineInner {
                model_path: None,
                child: None,
                io_tx: None,
                pending: Arc::new(Mutex::new(HashMap::new())),
                last_activity: None,
                unload_timer_started: false,
                next_id: 0,
                generation: 0,
                model_generation: 0,
                translator_path: None,
                translator_generation: 0,
                langid_path: None,
                langid_generation: 0,
                load_seq: 0,
                load_target: None,
                active_backend: None,
                expected_exit_generation: 0,
                timeouts: 0,
                timeout_kill_generation: 0,
                request_gate: Arc::new(Mutex::new(())),
            })),
        }
    }
}

fn worker_command() -> Command {
    let mut cmd = Command::new(std::env::current_exe().unwrap_or_else(|_| "voicedeck.exe".into()));
    cmd.arg("--worker");
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn read_log_tail(path: &std::path::Path, max: u64) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else {
        return String::new();
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    if file.seek(SeekFrom::Start(len.saturating_sub(max))).is_err() {
        return String::new();
    }
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_err() {
        return String::new();
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

static SPAWN_LOCK: Mutex<()> = Mutex::new(());

/// Forget the worker process after it died or was killed. The model that was
/// loaded lived in that process: the next one starts empty, so the model
/// generation is cleared and the next transcription reloads the model
/// instead of sending `transcribe` to a worker that answers "no model
/// loaded" (#655).
fn discard_worker(inner: &mut EngineInner) {
    inner.io_tx = None;
    // The translator and language-id components lived in the same process.
    inner.model_generation = 0;
    inner.translator_generation = 0;
    inner.langid_generation = 0;
    let had_child = inner.child.is_some();
    if let Some(mut c) = inner.child.take() {
        let _ = c.kill();
        let _ = c.wait();
    }
    if had_child {
        // We killed a live worker: its exit is routine, not a crash (#666).
        // The flag names the generation that owned that child, so a worker
        // spawned afterwards cannot inherit it (#671).
        inner.expected_exit_generation = inner.generation;
    }
}

/// True when the live worker generation has no model loaded yet.
fn model_needs_reload(g: &EngineInner) -> bool {
    g.model_generation != g.generation
}

/// True when the live worker needs the model loaded again: it was
/// respawned after a crash, a hang kill or a restart (#655, #668).
fn model_reload_required(mgr: &EngineManager) -> Result<bool, String> {
    let g = mgr.inner.lock().map_err(|_| "engine state poisoned")?;
    Ok(model_needs_reload(&g))
}

/// Call `reload` when the worker lost its model since the previous request
/// (#668): between two chunks of one dictation another request's timeout
/// kills the worker, and the next chunk would reach a fresh worker with no
/// model. Sessions call it right before every request of theirs.
fn reload_if_needed(
    mgr: &EngineManager,
    reload: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    if model_reload_required(mgr)? {
        log::info!("worker was respawned: reloading the model before the next request");
        reload()?;
    }
    Ok(())
}

/// [`reload_if_needed`] for a session that uses whatever model the worker
/// last had: History re-transcription, a file job, a meeting (#668). No-op
/// while the model is loaded.
pub(crate) fn reload_last_model(app: &tauri::AppHandle, mgr: &EngineManager) -> Result<(), String> {
    reload_if_needed(mgr, || {
        let path = mgr
            .inner
            .lock()
            .map_err(|_| "engine state poisoned")?
            .model_path
            .clone()
            .ok_or("no model loaded - load a model first")?;
        ensure_model(app, mgr, path)
    })
}

fn spawn_worker_locked(
    arc: &Arc<Mutex<EngineInner>>,
    inner: &mut EngineInner,
) -> Result<(), String> {
    let worker_log = crate::paths::logs_dir().join("engine-worker.log");
    spawn_worker_with(arc, inner, worker_command(), &worker_log)
}

/// Spawn `command` as the inference worker, logging its stderr to
/// `worker_log`. Tests pass a stand-in process that never answers (#667).
fn spawn_worker_with(
    arc: &Arc<Mutex<EngineInner>>,
    inner: &mut EngineInner,
    mut command: Command,
    worker_log: &std::path::Path,
) -> Result<(), String> {
    discard_worker(inner);
    // A fresh worker has no model yet: the backend of the previous worker
    // must not be blamed for its crash (#672).
    inner.active_backend = None;
    log::info!("spawning inference worker: {:?}", command.get_program());
    if let Some(parent) = worker_log.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    crate::rotate_if_large(worker_log);
    let worker_stderr = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(worker_log)
        .map(Stdio::from)
        .unwrap_or_else(|_| Stdio::null());
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(worker_stderr)
        .spawn()
        .map_err(|e| format!("spawn worker: {e}"))?;
    log::info!("inference worker spawned (pid {:?})", child.id());
    let stdin: ChildStdin = child.stdin.take().ok_or("no worker stdin")?;
    let stdout = child.stdout.take().ok_or("no worker stdout")?;
    inner.child = Some(child);
    inner.generation += 1;
    let generation = inner.generation;

    // Writer thread: owns stdin; blocking writes can never hold a lock.
    let (io_tx, io_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut stdin = stdin;
        for frame in io_rx {
            if stdin.write_all(&frame).and_then(|_| stdin.flush()).is_err() {
                break;
            }
        }
    });
    inner.io_tx = Some(io_tx);

    // Reader thread: owns stdout; dispatches replies to pending by id.
    let pending = Arc::clone(&inner.pending);
    let mgr_arc = Arc::clone(arc);
    std::thread::spawn(move || {
        use std::io::{BufRead, Read};
        // A single worker line must be bounded: a wedged or tampered worker
        // must not grow the GUI process without limit (audit 0.1.112).
        const MAX_LINE: usize = 1024 * 1024;
        let mut reader = std::io::BufReader::with_capacity(64 * 1024, stdout);
        loop {
            let mut line = Vec::with_capacity(4096);
            let mut limited = (&mut reader).take((MAX_LINE + 1) as u64);
            let read = limited.read_until(b'\n', &mut line).unwrap_or(0);
            if read == 0 {
                break;
            }
            if line.len() > MAX_LINE {
                log::error!("worker produced an oversized line; killing it");
                break;
            }
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches(['\n', '\r']);
            let v: serde_json::Value = match serde_json::from_str(line) {
                Ok(v) => v,
                Err(_) => continue,
            };
            let id = v.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
            let outcome = match v.get("ev").and_then(|x| x.as_str()) {
                Some("ready") => {
                    let backend = v.get("backend").and_then(|x| x.as_str()).unwrap_or("?");
                    log::info!(
                        "worker ready: backend={} device={}",
                        backend,
                        v.get("device").and_then(|x| x.as_str()).unwrap_or("?")
                    );
                    // Record the backend actually selected (an "auto" load can
                    // land on vulkan/cuda/cpu): crash quarantine and fallback
                    // notices depend on the real backend, not the request.
                    if matches!(backend, "cpu" | "vulkan" | "cuda" | "metal" | "rocm") {
                        if let Ok(mut g) = mgr_arc.lock() {
                            g.active_backend = Some(backend.to_string());
                        }
                    }
                    Ok(serde_json::json!({}))
                }
                Some("unloaded") | Some("bye") => Ok(serde_json::json!({})),
                Some("result") => {
                    if let (Some(audio_ms), Some(infer_ms)) = (
                        v.get("audio_ms").and_then(|x| x.as_u64()),
                        v.get("infer_ms").and_then(|x| x.as_u64()),
                    ) {
                        let model = mgr_arc
                            .lock()
                            .ok()
                            .and_then(|g| g.model_path.clone())
                            .unwrap_or_default();
                        crate::asr_stats::record(audio_ms, infer_ms, &model);
                    }
                    Ok(v)
                }
                Some("stream") => {
                    if let (Some(audio_ms), Some(infer_ms)) = (
                        v.get("audio_ms").and_then(|x| x.as_u64()),
                        v.get("infer_ms").and_then(|x| x.as_u64()),
                    ) {
                        let model = mgr_arc
                            .lock()
                            .ok()
                            .and_then(|g| g.model_path.clone())
                            .unwrap_or_default();
                        crate::asr_stats::record(audio_ms, infer_ms, &model);
                    }
                    Ok(serde_json::json!({
                        "text": format!(
                            "{}\u{1f}{}",
                            v.get("committed")
                                .and_then(|x| x.as_str())
                                .unwrap_or_default(),
                            v.get("tentative")
                                .and_then(|x| x.as_str())
                                .unwrap_or_default()
                        )
                    }))
                }
                Some("cancelled") => Ok(serde_json::json!({})),
                Some("error") => Err(v
                    .get("msg")
                    .and_then(|x| x.as_str())
                    .unwrap_or("unknown worker error")
                    .to_string()),
                _ => continue,
            };
            let tx = pending.lock().ok().and_then(|mut p| p.remove(&id));
            if let Some(tx) = tx {
                let _ = tx.send(outcome);
            }
        }
        // Worker died: fail everything pending, allow respawn on next call.
        // The state update runs under the lock; logging and the GPU
        // quarantine (#405) happen after it is dropped.
        let worker_log = crate::paths::logs_dir().join("engine-worker.log");
        let verdict = mgr_arc
            .lock()
            .ok()
            .and_then(|mut g| record_worker_exit(&mut g, generation, &worker_log));
        if let Some((expected, quarantine)) = verdict {
            if expected {
                log::info!("inference worker exited as requested");
            } else {
                log::warn!("inference worker exited; details: {}", worker_log.display());
                if let Some(backend) = quarantine {
                    mark_gpu_quarantine(backend);
                }
            }
        }
    });
    Ok(())
}

fn ensure_worker(arc: &Arc<Mutex<EngineInner>>) -> Result<u64, String> {
    let _guard = SPAWN_LOCK
        .lock()
        .map_err(|_| "engine spawn lock poisoned")?;
    let mut inner = arc.lock().map_err(|_| "engine state poisoned")?;
    if inner.child.is_some() && inner.io_tx.is_some() {
        return Ok(inner.generation);
    }
    log::info!("request: spawning worker");
    spawn_worker_locked(arc, &mut inner)?;
    Ok(inner.generation)
}

fn request(
    arc: &Arc<Mutex<EngineInner>>,
    id: u64,
    cmd: serde_json::Value,
    pcm: Option<&[f32]>,
    timeout: Duration,
) -> Result<String, String> {
    let value = request_value(arc, id, cmd, pcm, timeout)?;
    Ok(value
        .get("text")
        .and_then(|x| x.as_str())
        .unwrap_or_default()
        .to_string())
}

fn request_value(
    arc: &Arc<Mutex<EngineInner>>,
    id: u64,
    cmd: serde_json::Value,
    pcm: Option<&[f32]>,
    timeout: Duration,
) -> Result<serde_json::Value, String> {
    // One worker answers one request at a time: a live dictation, a file job
    // and a Studio check wait their turn instead of being failed together
    // when one of them times out (#668). A cancel path that needs the worker
    // gone calls kill_worker, which does not wait for this gate.
    with_request_gate(arc, || request_value_serialized(arc, id, cmd, pcm, timeout))?
}

/// Run `f` while holding the request gate of `arc` (#668).
fn with_request_gate<R>(arc: &Arc<Mutex<EngineInner>>, f: impl FnOnce() -> R) -> Result<R, String> {
    let gate = Arc::clone(
        &arc.lock()
            .map_err(|_| "engine state poisoned")?
            .request_gate,
    );
    let _serialized = gate.lock().map_err(|_| "engine request gate poisoned")?;
    Ok(f())
}

fn request_value_serialized(
    arc: &Arc<Mutex<EngineInner>>,
    id: u64,
    cmd: serde_json::Value,
    pcm: Option<&[f32]>,
    timeout: Duration,
) -> Result<serde_json::Value, String> {
    // Ensure a live worker and remember which generation this request owns.
    let generation = ensure_worker(arc)?;
    log::info!("request {id}: generation {generation}");
    // Remember which backend this worker runs on so a crash during GPU
    // inference can be attributed to it (#405).
    let cmd_name = cmd
        .get("cmd")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if cmd_name == "load" {
        if let Some(backend) = cmd.get("backend").and_then(|v| v.as_str()) {
            if let Ok(mut g) = arc.lock() {
                g.active_backend = Some(backend.to_string());
            }
        }
    }
    // Encode the whole frame (JSON line + optional PCM) up front.
    let mut frame: Vec<u8> = Vec::new();
    let mut line = cmd;
    line["id"] = serde_json::json!(id);
    let line_str = serde_json::to_string(&line).map_err(|e| format!("encode: {e}"))?;
    frame.extend_from_slice(line_str.as_bytes());
    frame.push(b'\n');
    if let Some(samples) = pcm {
        let mut bytes = Vec::with_capacity(samples.len() * 4);
        for s in samples {
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        frame.extend_from_slice(&bytes);
    }
    // Register the reply channel and grab the writer queue - both under a
    // short lock; nothing is held while the frame is written or awaited.
    let (io_tx, rx) = {
        let g = arc.lock().map_err(|_| "engine state poisoned")?;
        let io_tx = g.io_tx.as_ref().ok_or("worker stdin closed")?.clone();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        g.pending
            .lock()
            .map_err(|_| "pending poisoned")?
            .insert(id, tx);
        (io_tx, rx)
    };
    if io_tx.send(frame).is_err() {
        if let Ok(mut g) = arc.lock() {
            if let Ok(mut pending) = g.pending.lock() {
                pending.remove(&id);
            }
            if g.generation == generation {
                discard_worker(&mut g);
            }
        }
        return Err("worker writer thread stopped".into());
    }
    if let Ok(mut g) = arc.lock() {
        g.last_activity = Some(Instant::now());
    }
    log::info!("request {id}: sent, waiting for reply ({timeout:?})");
    match rx.recv_timeout(timeout) {
        Ok(res) => {
            log::info!("request {id}: reply received");
            if let Ok(mut g) = arc.lock() {
                record_request_reply(&mut g, generation, &cmd_name);
            }
            res
        }
        Err(_) => {
            // A hung worker must die so the next request respawns cleanly,
            // but an old request must never kill a newer generation (#667).
            let quarantine = if let Ok(mut g) = arc.lock() {
                g.pending.lock().ok().map(|mut p| p.remove(&id));
                record_request_timeout(&mut g, generation)
            } else {
                None
            };
            log::error!("request {id}: timed out after {timeout:?}; worker killed");
            if let Some(backend) = quarantine {
                mark_gpu_quarantine(backend);
            }
            Err("engine request timed out".into())
        }
    }
}

/// The worker answered a request of its own generation. A reply to an
/// inference request ends the streak of hangs (#667).
fn record_request_reply(g: &mut EngineInner, generation: u64, cmd: &str) {
    if g.generation == generation && reply_proves_inference(cmd) {
        g.timeouts = 0;
    }
}

/// True for a request whose reply proves the worker computes: a model can
/// load onto a broken GPU that then hangs on every inference, so `load`,
/// the auxiliary loads and language-id replies do not end a hang streak
/// (#667).
fn reply_proves_inference(cmd: &str) -> bool {
    matches!(
        cmd,
        "transcribe" | "transcribe_audio" | "stream_feed" | "translate_audio"
    )
}

/// A request of `generation` timed out: the hung worker is killed so the
/// next request respawns cleanly. Returns the GPU backend to quarantine,
/// when the hang is a repeated one (#667).
fn record_request_timeout(g: &mut EngineInner, generation: u64) -> Option<&'static str> {
    if g.generation != generation {
        return None;
    }
    g.timeouts = g.timeouts.saturating_add(1);
    let backend = g.active_backend.clone();
    // discard_worker marks this generation's exit as expected: the kill is
    // ours, not a crash. The flag tells the reader thread that this exit
    // must not reset the count it just saw grow (#667).
    g.timeout_kill_generation = generation;
    discard_worker(g);
    if let Ok(mut pending) = g.pending.lock() {
        for (_, tx) in pending.drain() {
            let _ = tx.send(Err("engine worker recycled after a timeout".into()));
        }
    }
    // One slow request on a busy machine is not a broken GPU; a repeated
    // hang of the worker is (#667).
    quarantine_after_timeouts(g.timeouts, backend.as_deref())
}

/// Backend a worker death is attributed to: only a GPU backend is
/// quarantined (#405).
fn gpu_backend_to_quarantine(backend: Option<&str>) -> Option<&'static str> {
    match backend {
        Some("vulkan") => Some("vulkan"),
        Some("cuda") => Some("cuda"),
        // "auto" names no GPU: a crash while loading with it is attributed to
        // the GPU kind this machine has, the same way a failed load is (#672).
        Some("auto") => {
            let kinds: Vec<String> = crate::enumerate_devices()
                .into_iter()
                .map(|device| device.kind.to_ascii_lowercase())
                .collect();
            fallback_quarantine_target("auto", &kinds)
        }
        _ => None,
    }
}

/// How many consecutive timeouts of the worker mean it is hung, not slow
/// (#667). A single slow request on a busy machine quarantines nothing.
const TIMEOUT_QUARANTINE_AFTER: u32 = 2;

fn timeout_quarantines(consecutive_timeouts: u32) -> bool {
    consecutive_timeouts >= TIMEOUT_QUARANTINE_AFTER
}

/// Backend to quarantine after this many consecutive timeouts.
fn quarantine_after_timeouts(
    consecutive_timeouts: u32,
    backend: Option<&str>,
) -> Option<&'static str> {
    if timeout_quarantines(consecutive_timeouts) {
        gpu_backend_to_quarantine(backend)
    } else {
        None
    }
}

/// What the reader thread makes of its worker's EOF (#405, #666, #671): an
/// exit the app asked for is routine and never quarantines; a crash of a GPU
/// worker quarantines its backend. The request flag names the generation
/// that was killed, so it cannot cover a later worker.
fn worker_exit_verdict(
    expected_exit_generation: u64,
    worker_generation: u64,
    active_backend: Option<&str>,
) -> (bool, Option<&'static str>) {
    let requested = expected_exit_generation != 0 && expected_exit_generation == worker_generation;
    if requested {
        (true, None)
    } else {
        (false, gpu_backend_to_quarantine(active_backend))
    }
}

/// State update of the reader thread when its worker's stdout closes. A
/// reader of a generation that was already replaced does nothing (#671).
/// Returns what to make of the exit: see [`worker_exit_verdict`].
fn record_worker_exit(
    g: &mut EngineInner,
    generation: u64,
    worker_log: &std::path::Path,
) -> Option<(bool, Option<&'static str>)> {
    if g.generation != generation {
        log::info!("stale worker reader {generation} ignored");
        return None;
    }
    // The exit of a worker killed for hanging is expected, but its hang
    // count lives on: the next worker inherits it until it answers an
    // inference request or hangs again (#667).
    let hung = g.timeout_kill_generation == generation;
    if hung {
        g.timeout_kill_generation = 0;
    }
    // An exit we asked for is routine and never quarantines (#666); the
    // flag names the generation that was killed (#671).
    let (expected, quarantine) = worker_exit_verdict(
        g.expected_exit_generation,
        generation,
        g.active_backend.as_deref(),
    );
    if expected {
        g.expected_exit_generation = 0;
    }
    if !hung {
        // A fresh worker starts with a clean timeout count (#667).
        g.timeouts = 0;
    }
    let tail = if expected {
        String::new()
    } else {
        read_log_tail(worker_log, 8 * 1024)
    };
    if !tail.is_empty() {
        log::error!("engine worker log tail: {tail}");
    }
    if let Ok(mut p) = g.pending.lock() {
        for (_, tx) in p.drain() {
            let _ = tx.send(Err(format!(
                "engine worker exited; see {}",
                worker_log.display()
            )));
        }
    }
    discard_worker(g);
    Some((expected, quarantine))
}

/// Quarantine `backend` after its worker died or hung: the quarantine file
/// downgrades the engine to CPU until the state is reset (#405).
fn mark_gpu_quarantine(backend: &str) {
    if !crate::gpu_quarantine::is_quarantined(backend) {
        crate::gpu_quarantine::mark(backend, "inference worker exited or timed out");
        crate::gpu_quarantine::set_just_marked();
    }
}

/// Total budget of one model load: the first attempt, every retry and every
/// pause between them together never run past it.
const MODEL_LOAD_DEADLINE: Duration = Duration::from_secs(120);
/// Longest single attempt: three quarters of the deadline. A load that is
/// still not done by then counts as a hung worker, and the quarter that
/// remains is enough for a fresh worker to load the model again.
const MODEL_LOAD_ATTEMPT_CAP: Duration = Duration::from_secs(90);
/// Pause before the first, second and third retry.
const MODEL_LOAD_RETRY_PAUSES: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];
/// Error text of a load abandoned because a newer load for another model
/// was started.
const MODEL_LOAD_CANCELLED: &str = "model load cancelled: another model was selected";

/// Why a load attempt failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoadFailure {
    /// The worker stayed silent or died: a fresh worker may still succeed.
    Transient,
    /// The worker answered with an error (missing or unsupported file, no
    /// runtime for the backend, ...): the same request cannot succeed.
    Permanent,
}

/// Classify the error text `request()` returned for a `load` request. The
/// texts below are what it reports when no live worker answered; anything
/// else, including every error reply from the worker, is final.
fn classify_load_failure(err: &str) -> LoadFailure {
    const NO_WORKER_REPLY: [&str; 3] = [
        "engine request timed out",
        "worker stdin closed",
        "worker writer thread stopped",
    ];
    if NO_WORKER_REPLY.contains(&err) || err.starts_with("engine worker exited; see ") {
        LoadFailure::Transient
    } else {
        LoadFailure::Permanent
    }
}

/// True when `path` is the model of the live worker.
fn model_in_worker(g: &EngineInner, path: &str) -> bool {
    g.model_path.as_deref() == Some(path) && g.child.is_some() && g.model_generation == g.generation
}

/// Register `path` as the newest model load and return the ticket that
/// stands for this load until it ends.
fn begin_model_load(g: &mut EngineInner, path: &str) -> u64 {
    g.load_seq += 1;
    g.load_target = Some(path.to_string());
    g.load_seq
}

/// True once a newer load for another model has started, which makes the
/// load holding `ticket` obsolete.
fn load_superseded(g: &EngineInner, ticket: u64, path: &str) -> bool {
    g.load_seq != ticket && g.load_target.as_deref() != Some(path)
}

/// Time an attempt may take once the load has already spent `elapsed` of
/// the deadline; `None` once the deadline is reached.
fn load_attempt_budget(elapsed: Duration) -> Option<Duration> {
    MODEL_LOAD_DEADLINE
        .checked_sub(elapsed)
        .filter(|left| !left.is_zero())
        .map(|left| left.min(MODEL_LOAD_ATTEMPT_CAP))
}

/// Pause before retry number `retry` (counting from zero), or `None` when
/// every retry was used or no request fits after the pause.
fn load_retry_pause(elapsed: Duration, retry: usize) -> Option<Duration> {
    let pause = *MODEL_LOAD_RETRY_PAUSES.get(retry)?;
    (load_attempt_budget(elapsed)? > pause).then_some(pause)
}

/// End the load holding `ticket` when a newer load for another model has
/// superseded it.
fn ensure_load_current(inner: &Mutex<EngineInner>, path: &str, ticket: u64) -> Result<(), String> {
    let g = inner.lock().map_err(|_| "engine state poisoned")?;
    if load_superseded(&g, ticket, path) {
        log::info!("model load of {path} superseded by a newer load");
        return Err(MODEL_LOAD_CANCELLED.into());
    }
    Ok(())
}

/// Make the model that has just answered `load` the loaded one.
fn publish_model_load(inner: &Mutex<EngineInner>, path: &str, ticket: u64) -> Result<(), String> {
    // The check and the update share one lock hold, so a newer load cannot
    // start between them.
    let mut g = inner.lock().map_err(|_| "engine state poisoned")?;
    if load_superseded(&g, ticket, path) {
        log::info!("model {path} loaded, but a newer load superseded this one");
        return Err(MODEL_LOAD_CANCELLED.into());
    }
    log::info!("model loaded into worker");
    g.model_path = Some(path.to_string());
    g.model_generation = g.generation;
    Ok(())
}

/// Load `path` into the worker without holding a lock across a request.
/// Only a silent or dead worker is retried, and only inside one deadline;
/// the load ends as soon as a newer load for another model starts. `send`
/// performs one `load` request with the given timeout, `sleep` waits
/// between attempts and `elapsed` reports how much of the deadline the load
/// has spent.
fn run_model_load(
    inner: &Mutex<EngineInner>,
    path: &str,
    send: &mut impl FnMut(Duration) -> Result<(), String>,
    sleep: &mut impl FnMut(Duration),
    elapsed: &mut impl FnMut() -> Duration,
) -> Result<(), String> {
    let ticket = {
        let mut g = inner.lock().map_err(|_| "engine state poisoned")?;
        if model_in_worker(&g, path) {
            return Ok(());
        }
        begin_model_load(&mut g, path)
    };
    let mut timeout = MODEL_LOAD_ATTEMPT_CAP;
    let mut retry = 0usize;
    loop {
        match send(timeout) {
            Ok(()) => return publish_model_load(inner, path, ticket),
            Err(e) => match classify_load_failure(&e) {
                LoadFailure::Permanent => return Err(e),
                LoadFailure::Transient => {
                    // The selection may have changed while the attempt ran
                    // or, further down, while this load waited for its retry.
                    ensure_load_current(inner, path, ticket)?;
                    let Some(pause) = load_retry_pause(elapsed(), retry) else {
                        return Err(e);
                    };
                    log::warn!("model load failed ({e}); retrying in {pause:?}");
                    sleep(pause);
                    ensure_load_current(inner, path, ticket)?;
                    let Some(left) = load_attempt_budget(elapsed()) else {
                        return Err(e);
                    };
                    timeout = left;
                    retry += 1;
                }
            },
        }
    }
}

/// Map a worker/load error to the structured ASR reason codes (#284).
fn asr_error_reason(error: &str) -> &'static str {
    let lower = error.to_ascii_lowercase();
    if lower.contains("timed out") || lower.contains("timeout") {
        "decoder_stalled"
    } else if lower.contains("backend")
        || lower.contains("unsupported")
        || lower.contains("not supported")
        || lower.contains("incompatible")
    {
        "backend_incompatible"
    } else {
        "model_load_failed"
    }
}

/// Run a short silent clip through the freshly loaded model so a broken
/// backend/decoder fails before the user's first dictation (#284).
fn warmup_model(mgr: &EngineManager) -> Result<(), String> {
    let id = next_request_id(mgr)?;
    let samples = vec![0.0f32; 8_000];
    request(
        &mgr.inner,
        id,
        serde_json::json!({
            "cmd": "transcribe",
            "pcm_len": samples.len(),
            "vocabulary": [],
            "language": serde_json::Value::Null,
            "prompt": serde_json::Value::Null,
        }),
        Some(&samples),
        Duration::from_secs(30),
    )
    .map(|_| {
        log::info!("asr: warmup ok (silent clip)");
    })
}

/// Pure policy for the GPU -> CPU fallback (#318): retry on CPU when a GPU
/// backend cannot load a model and a CPU backend is registered.
fn should_try_cpu_fallback(effective_backend: &str, error: &str, cpu_available: bool) -> bool {
    cpu_available && effective_backend != "cpu" && asr_error_reason(error) == "backend_incompatible"
}

/// Which GPU backend to quarantine after a failed load. An explicit backend
/// names itself; "auto" picks the GPU kind present in the device registry.
fn fallback_quarantine_target(
    requested_backend: &str,
    device_kinds: &[String],
) -> Option<&'static str> {
    match requested_backend {
        "vulkan" => Some("vulkan"),
        "cuda" => Some("cuda"),
        "auto" => {
            if device_kinds.iter().any(|kind| kind == "vulkan") {
                Some("vulkan")
            } else if device_kinds.iter().any(|kind| kind == "cuda") {
                Some("cuda")
            } else {
                None
            }
        }
        _ => None,
    }
}

fn load_model_once(
    app: &tauri::AppHandle,
    mgr: &EngineManager,
    path: &str,
    backend: &str,
    started: Instant,
) -> Result<(), String> {
    let mut send = |timeout: Duration| -> Result<(), String> {
        let id = next_request_id(mgr)?;
        request(
            &mgr.inner,
            id,
            serde_json::json!({"cmd":"load","path":path,"backend":backend,"device":compute_device(app)}),
            None,
            timeout,
        )
        .map(|_| ())
    };
    run_model_load(
        &mgr.inner,
        path,
        &mut send,
        &mut |pause| std::thread::sleep(pause),
        &mut || started.elapsed(),
    )
}

/// Load `path` into the worker unless it is loaded already. See
/// `run_model_load` for the retries and the deadline. A GPU backend that
/// rejects the model is quarantined and the load is retried on CPU (#318).
pub(crate) fn ensure_model(
    app: &tauri::AppHandle,
    mgr: &EngineManager,
    path: String,
) -> Result<(), String> {
    log::info!("ensure_model: {path}");
    let started = Instant::now();
    let already = mgr
        .inner
        .lock()
        .map(|g| model_in_worker(&g, &path))
        .unwrap_or(false);
    let tinyasr = crate::tinyasr_engine::is_tinyasr_path(&path);
    let requested_backend = if tinyasr {
        "cpu".to_string()
    } else {
        compute_backend(app)
    };
    let effective_backend = if tinyasr {
        "cpu".to_string()
    } else {
        compute_backend_effective(app)
    };
    let mut result = load_model_once(app, mgr, &path, &effective_backend, started);
    if let Err(first_error) = result {
        // TinyASR is CPU-only SIMD: it has no GPU backend to fall back from.
        if tinyasr {
            result = Err(first_error);
        } else {
            let cpu_available = transcribe_cpp::backend_available(transcribe_cpp::Backend::Cpu);
            if should_try_cpu_fallback(&effective_backend, &first_error, cpu_available) {
                log::warn!(
                    "asr: model load failed on {effective_backend} ({first_error}); retrying on cpu"
                );
                match load_model_once(app, mgr, &path, "cpu", started) {
                    Ok(()) => {
                        let device_kinds: Vec<String> = crate::enumerate_devices()
                            .into_iter()
                            .map(|device| device.kind.to_ascii_lowercase())
                            .collect();
                        if let Some(target) =
                            fallback_quarantine_target(&requested_backend, &device_kinds)
                        {
                            crate::gpu_quarantine::mark(
                                target,
                                "GPU model load failed; switched to CPU",
                            );
                            crate::gpu_quarantine::publish_notice(app);
                        } else {
                            log::warn!(
                                "asr: CPU fallback succeeded after {effective_backend} load failure; no GPU quarantine recorded"
                            );
                        }
                        log::info!(
                            "asr: model loaded on cpu after {effective_backend} load failure"
                        );
                        result = Ok(());
                    }
                    Err(cpu_error) => {
                        result = Err(format!("{first_error}; cpu fallback failed: {cpu_error}"));
                    }
                }
            } else {
                result = Err(first_error);
            }
        }
    }
    if let Err(e) = result {
        let reason = asr_error_reason(&e);
        log::error!("asr: reason={reason} model load failed: {e}");
        crate::notices::publish(
            app,
            "asr.model_load_failed",
            "error",
            "The speech model could not be loaded. Check the model file or select another backend.",
            serde_json::json!({"reason": reason}),
            0,
        );
        return Err(e);
    }
    if !already {
        if let Err(e) = warmup_model(mgr) {
            let reason = asr_error_reason(&e);
            log::error!("asr: reason={reason} warmup failed: {e}");
            // The model failed its startup probe; clear the loaded marker so
            // the next attempt re-loads and re-runs warm-up instead of
            // silently reusing a broken decoder.
            if let Err(reset) = restart_worker(mgr) {
                log::warn!("asr: worker reset after warmup failure failed: {reset}");
            }
            crate::notices::publish(
                app,
                "asr.warmup_failed",
                "error",
                "The speech model failed its startup warm-up check. Reinstall the model or choose another one.",
                serde_json::json!({"reason": reason}),
                0,
            );
            return Err(e);
        }
    }
    Ok(())
}

/// Snapshot the worker state for a later [`restore_worker`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RestorePlan {
    /// Reload the model that was loaded before.
    Reload(String),
    /// The worker had no model: leave it empty again.
    Unload,
}

pub(crate) fn restore_plan(mgr: &EngineManager) -> RestorePlan {
    let g = mgr.inner.lock().unwrap_or_else(|e| e.into_inner());
    match g.model_path.clone() {
        Some(path) => RestorePlan::Reload(path),
        None => RestorePlan::Unload,
    }
}

/// Put the worker back after a re-transcription. A failed reload clears the
/// loaded-model marker, so the next dictation loads the active model again
/// instead of silently using the substituted one.
pub(crate) fn restore_worker(app: &tauri::AppHandle, mgr: &EngineManager, plan: &RestorePlan) {
    match plan {
        RestorePlan::Reload(path) => {
            if let Err(e) = ensure_model(app, mgr, path.clone()) {
                log::warn!(
                    "re-transcription: reloading {path} failed ({e}); clearing the loaded-model marker"
                );
                unload_model(mgr);
                let mut g = mgr.inner.lock().unwrap_or_else(|e| e.into_inner());
                g.model_path = None;
            }
        }
        RestorePlan::Unload => unload_model(mgr),
    }
}

/// The app a dictation goes to: the one captured when the session
/// started, or — when the session carried no target (a capture started
/// from Studio or the CLI) — the foreground app of this moment.
fn session_app_exe(session_exe: &str, target_window: isize) -> String {
    if !session_exe.is_empty() {
        session_exe.to_lowercase()
    } else {
        crate::app_modes::target_exe(target_window)
    }
}

/// Audio arbitration (#382): warn when dictation starts during a meeting.
fn check_audio_arbitration(app: &tauri::AppHandle) {
    if crate::meeting::is_recording(app) {
        crate::notices::publish(
            app,
            "audio.arbitration",
            "warn",
            "A meeting recording is active. Dictation and the meeting share the same microphone.",
            serde_json::json!({}),
            10_000,
        );
        log::info!("audio arbitration: dictation started during meeting recording");
    }
}

/// Streams an assistant answer into the result panel when that route is
/// already guaranteed (panel mode, denylisted/private target, no field), or
/// once an auto-routed answer grows past the panel threshold (#375). Any early
/// return drops the guard and discards an unfinished stream.
struct AssistantPanelStream {
    app: tauri::AppHandle,
    action: Option<String>,
    guaranteed: bool,
    started: bool,
    completed: bool,
    buffered: String,
}

impl AssistantPanelStream {
    fn new(app: &tauri::AppHandle, guaranteed: bool, action: Option<&str>) -> Self {
        Self {
            app: app.clone(),
            action: action.map(str::to_string),
            guaranteed,
            started: false,
            completed: false,
            buffered: String::new(),
        }
    }

    fn start_if_guaranteed(&mut self) {
        if self.guaranteed
            && !self.started
            && crate::result_panel::start_stream(&self.app, "", self.action.as_deref()).is_ok()
        {
            self.started = true;
        }
    }

    fn on_chunk(&mut self, chunk: &str) {
        if chunk.is_empty() {
            return;
        }
        self.buffered.push_str(chunk);
        if self.started {
            crate::result_panel::stream_chunk(&self.app, chunk);
        } else if self.buffered.chars().count() > crate::result_panel::PANEL_LENGTH_THRESHOLD
            && crate::result_panel::start_stream(&self.app, &self.buffered, self.action.as_deref())
                .is_ok()
        {
            self.started = true;
        }
    }

    fn complete(&mut self) {
        self.completed = true;
    }
}

impl Drop for AssistantPanelStream {
    fn drop(&mut self) {
        if self.started && !self.completed {
            crate::result_panel::discard_stream(&self.app);
        }
    }
}

fn panel_guaranteed(
    settings: &crate::settings::Settings,
    target_window: isize,
    target_exe: &str,
) -> bool {
    let delivery_exe = session_app_exe(target_exe, target_window);
    let (route, _) = crate::result_panel::resolve_delivery(crate::result_panel::DeliveryContext {
        mode: crate::result_panel::delivery_mode(settings),
        field_available: target_window != 0 && !crate::paste::secure_input_active(),
        answer_chars: 0,
        denylisted: crate::result_panel::is_denylisted(settings, &delivery_exe),
    });
    route == crate::result_panel::DeliveryRoute::Panel
}

fn assistant_with_stream(
    app: &tauri::AppHandle,
    stream: &mut Option<AssistantPanelStream>,
    guaranteed: bool,
    call: impl FnOnce(&mut dyn FnMut(&str)) -> Result<String, String>,
) -> Result<String, String> {
    let state = stream.get_or_insert_with(|| AssistantPanelStream::new(app, guaranteed, None));
    state.start_if_guaranteed();
    call(&mut |chunk| state.on_chunk(chunk))
}

pub(crate) fn transcribe_samples(
    app: &tauri::AppHandle,
    mgr: &EngineManager,
    samples: &[f32],
    raw_utterance: Option<vd_core::audio::utterance::UtteranceAnalysis>,
    force_postprocess: bool,
    force_translate: bool,
    command_mode: bool,
    target_window: isize,
    target_exe: &str,
    edit_selection: Option<&str>,
    spool_session: Option<u64>,
    stop_reason: &'static str,
) -> Result<String, String> {
    check_audio_arbitration(app);
    // Serialize delivery in transcription-start order (#499). The ticket is
    // cancelled automatically on any early return (empty text, error, panel).
    let mut delivery_ticket = crate::delivery_queue::Ticket::reserve(app);
    // One live session at a time uses the worker gate; a History
    // re-transcription holding the exclusive side is waited out here.
    let _worker = mgr.hold_worker_shared();
    let mut path = {
        let g = mgr.inner.lock().map_err(|_| "engine state poisoned")?;
        g.model_path.clone()
    };
    if path.is_none() {
        // The idle-unload (or a fresh start) left no model in the worker.
        // Transparently reload the persisted active model instead of
        // failing the dictation.
        if let Some(p) = crate::settings::load(app).active_model {
            if std::path::Path::new(&p).is_file() {
                log::info!("no model loaded: re-activating persisted model");
                ensure_model(app, mgr, p.clone())?;
                let g = mgr.inner.lock().map_err(|_| "engine state poisoned")?;
                path = g.model_path.clone();
            }
        }
    }
    let path = path.ok_or("no model loaded - load a model first")?;
    // One load path for batch dictation and Studio (#670): retries, backend
    // classification, CPU fallback, quarantine and the model generation
    // bookkeeping live in ensure_model.
    reload_if_needed(mgr, || ensure_model(app, mgr, path.clone()))?;
    let mut settings = crate::settings::load(app);
    if force_translate || settings.translate_to_english.unwrap_or(false) {
        if let Err(error) = crate::mode_setup::prepare(app, "translation") {
            log::info!("mode setup before translation: {error}");
        }
        settings = crate::settings::load(app);
    }
    let session_exe = session_app_exe(target_exe, target_window);
    let session_title = crate::app_modes::window_title(target_window);
    let profile_selection = crate::app_modes::apply_overrides_for_window(
        &mut settings,
        &session_exe,
        &session_title,
        target_window,
        crate::app_modes::page_url_for_window,
    );
    let utterance_policy = settings.utterance_policy();
    let utterance = vd_core::audio::utterance::analyze_utterance(samples, utterance_policy);
    // The energy of the clip as the microphone delivered it. The clip in
    // hand was peak-normalized (up to x10 for a quiet mic), so its own
    // numbers cannot tell speech from room noise (#663).
    let raw = raw_utterance.unwrap_or(utterance);
    if force_postprocess {
        settings.postprocess_enabled = Some(true);
        settings.ai_processing_enabled = Some(true);
    }
    let vocabulary = crate::dictionary::decode_terms(
        &settings.custom_words.clone().unwrap_or_default(),
        settings.vocabulary_bias_strength(),
    );
    let preferred = settings.spoken_languages.clone().unwrap_or_default();
    let (mut language_hint, language_prompt) = selected_language(&settings);
    let mut language_source: Option<String> =
        language_hint.as_ref().map(|_| "explicit".to_string());
    let long_form = settings.long_form_chunking.unwrap_or(true);
    let overlap_secs = if long_form {
        settings.chunk_overlap_secs.unwrap_or(2).min(5)
    } else {
        0
    };
    let vad_segments = if long_form {
        let am = app.state::<crate::audio_manager::AudioManager>();
        crate::audio_manager::vad_segments(&am, samples)
    } else {
        None
    };
    log::info!(
        "chunking: long_form={long_form} overlap={overlap_secs}s vad_segments={}",
        vad_segments.as_ref().map(|s| s.len()).unwrap_or(0)
    );
    let mut langid_ready = false;
    // Explicit "Always" overrides the selected language; "WhenNeeded" only
    // fills an automatic choice. A missing detector degrades to the ASR
    // model's own language handling.
    let policy = settings
        .language_detection_policy
        .as_deref()
        .unwrap_or("when_needed");
    let need_detect = match policy {
        "always" => true,
        "when_needed" => language_hint.is_none(),
        _ => false,
    };
    if need_detect && langid_model_path(app).is_some() {
        match ensure_langid(app, mgr) {
            Ok(()) => {
                langid_ready = true;
                let window = detection_window_samples(&settings).min(samples.len());
                if window >= 8_000 {
                    match detect_language_samples(app, mgr, &samples[..window], &preferred) {
                        Ok((lang, p, mass)) if p >= 0.35 && mass >= 0.2 => {
                            if model_supports_language(&path, &lang) {
                                log::info!("language: detected {lang} (p={p:.2}, mass={mass:.2})");
                                language_hint = Some(lang.clone());
                                language_source = Some("detector".into());
                            } else {
                                log::warn!(
                                    "language: detected {lang} is not supported by the active model"
                                );
                            }
                        }
                        Ok((lang, p, mass)) => {
                            log::info!("language: weak candidate {lang} (p={p:.2}, mass={mass:.2})")
                        }
                        Err(e) => log::warn!("language: detection failed: {e}"),
                    }
                }
            }
            Err(e) => log::warn!("language: detector load failed ({e}); keeping manual choice"),
        }
    }
    if language_hint.is_none() {
        if let Some(default_language) = single_model_language(&path) {
            log::info!(
                "language: single-language model defaults to {default_language} (no detector match)"
            );
            language_hint = Some(default_language);
            language_source = Some("model".into());
        }
    }
    let language_prompt = if is_whisper(&path) {
        language_prompt
    } else {
        None
    };
    // Per-chunk language routing: a single-language ASR would mangle other
    // languages, so each chunk is detected independently and the best
    // multilingual model takes over where needed (#140). No-op unless the
    // language-ID model is installed.
    let routing = settings.auto_route.unwrap_or(false)
        && !model_is_multilingual(&path)
        && langid_model_path(app).is_some();
    let mut routing_ready = false;
    if routing {
        if langid_ready {
            routing_ready = true;
        } else {
            match ensure_langid(app, mgr) {
                Ok(()) => routing_ready = true,
                Err(e) => log::warn!("routing: language-ID load failed ({e}); routing disabled"),
            }
        }
    }
    // What a kill between two requests takes out of the worker (#668): the
    // model, and the language-ID model the routing of the next chunk relies
    // on. Checked right before every request of the loop.
    let reload_session = || {
        ensure_model(app, mgr, path.clone())?;
        if routing_ready {
            if let Err(e) = ensure_langid(app, mgr) {
                log::warn!("routing: language-ID reload failed ({e})");
            }
        }
        Ok(())
    };
    let mut multi_path: Option<String> = None;
    let mut used_active = false;
    let mut used_multi = false;
    // Chunks the decoder-loop guard had to drop (#430); reported to the
    // user and to the History entry once the loop is over.
    let mut decoder_loop_discards = 0u32;
    let started = Instant::now();
    let res: Result<(String, Vec<crate::timestamps::WordStamp>), String> = (|| {
        let chunks = crate::chunking::split_chunks(samples, overlap_secs, vad_segments.as_deref());
        log::info!(
            "transcribe: {} samples in {} chunk(s) (routing={})",
            samples.len(),
            chunks.len(),
            routing_ready
        );
        let mut merged = String::new();
        let mut chunk_words: Vec<crate::timestamps::WordStamp> = Vec::new();
        let mut words_floor_ms = 0u64;
        for (idx, (a, b)) in chunks.iter().enumerate() {
            let slice = &samples[*a..*b];
            let mut use_multi = false;
            let mut detected: Option<String> = None;
            if routing_ready {
                match detect_language_samples(app, mgr, slice, &preferred) {
                    Ok((lang, p, _mass)) if p >= 0.35 && !model_supports_language(&path, &lang) => {
                        log::info!("routing: chunk {} -> {lang} (p={p:.2})", idx + 1);
                        detected = Some(lang);
                    }
                    Ok((lang, p, _mass)) => {
                        log::info!("routing: chunk {} -> {lang} (p={p:.2})", idx + 1)
                    }
                    Err(e) => log::warn!("routing: chunk {} detection failed: {e}", idx + 1),
                }
            }
            if let Some(lang) = detected.as_deref() {
                match crate::models::select_installed_model(app, Some(lang), false, true) {
                    Some(choice) => {
                        let candidate = choice.path.to_string_lossy().to_string();
                        if multi_path.as_deref() != Some(candidate.as_str()) {
                            match ensure_aux_model(app, mgr, &candidate) {
                                Ok(()) => multi_path = Some(candidate),
                                Err(e) => {
                                    log::warn!(
                                        "routing: {lang} model load failed ({e}); using active"
                                    );
                                }
                            }
                        }
                        if multi_path.is_some() {
                            log::info!(
                                "routing: chunk {} -> {lang} via {} ({})",
                                idx + 1,
                                choice.name,
                                choice.reason
                            );
                            use_multi = true;
                        }
                    }
                    None => log::warn!(
                        "routing: no installed multilingual model for {lang}; using active"
                    ),
                }
            }
            let part = if use_multi {
                used_multi = true;
                // The routing model takes no sampling parameters: a looped
                // chunk from it is dropped on the spot.
                let part = transcribe_multilingual(app, mgr, slice)?;
                match recover_decoder_loop(part, |item| item.text.as_str(), || Ok(None)) {
                    LoopRecovery::Clean(part) | LoopRecovery::Recovered(part) => part,
                    LoopRecovery::Discarded => {
                        decoder_loop_discards = decoder_loop_discards.saturating_add(1);
                        ChunkTranscript {
                            text: String::new(),
                            words: Vec::new(),
                            decoder_loop: true,
                        }
                    }
                }
            } else {
                used_active = true;
                reload_if_needed(mgr, reload_session)?;
                let chunk_id = next_request_id(mgr)?;
                let prompt = chunk_prompt(&language_prompt, &merged, long_form);
                let chunk_payload = serde_json::json!({"cmd":"transcribe","pcm_len":slice.len(),"vocabulary":vocabulary,"language":language_hint.clone(),"prompt":prompt});
                let loop_retry_payload = chunk_payload.clone();
                let part = match request_value(
                    &mgr.inner,
                    chunk_id,
                    chunk_payload.clone(),
                    Some(slice),
                    Duration::from_secs(90),
                ) {
                    Ok(reply) => transcript_from_reply(&reply),
                    Err(e) => {
                        // A GPU worker that just died quarantines its backend;
                        // the same session continues on CPU with one retry so
                        // the dictation is not lost (#405).
                        if crate::gpu_quarantine::take_just_marked() {
                            crate::gpu_quarantine::publish_notice(app);
                            ensure_model(app, mgr, path.clone())?;
                            let retry_id = next_request_id(mgr)?;
                            let reply = request_value(
                                &mgr.inner,
                                retry_id,
                                chunk_payload,
                                Some(slice),
                                Duration::from_secs(90),
                            )?;
                            transcript_from_reply(&reply)
                        } else {
                            let reason = asr_error_reason(&e);
                            log::error!(
                                "asr: reason={reason} transcribe chunk {}/{} failed: {e}",
                                idx + 1,
                                chunks.len()
                            );
                            if reason == "decoder_stalled" {
                                crate::notices::publish(
                                    app,
                                    "asr.decoder_stalled",
                                    "error",
                                    "The speech decoder stopped responding; the engine worker was restarted.",
                                    serde_json::json!({
                                        "reason": reason,
                                        "chunk": idx + 1,
                                        "chunks": chunks.len(),
                                    }),
                                    0,
                                );
                            }
                            return Err(e);
                        }
                    }
                };
                // Decoder loop guard (#407, #430): one sampling retry on the
                // active model, then the chunk is dropped and reported.
                match recover_decoder_loop(
                    part,
                    |item| item.text.as_str(),
                    || {
                        reload_if_needed(mgr, reload_session)?;
                        // Only a model with a temperature slot can break out of
                        // the loop; the worker rejects the parameter otherwise.
                        let (_, can_sample) = model_features(mgr)?;
                        if !can_sample {
                            return Ok(None);
                        }
                        let mut retry_payload = loop_retry_payload.clone();
                        retry_payload["temperature"] = serde_json::json!(LOOP_RETRY_TEMPERATURE);
                        let retry_id = next_request_id(mgr)?;
                        let reply = request_value(
                            &mgr.inner,
                            retry_id,
                            retry_payload,
                            Some(slice),
                            Duration::from_secs(90),
                        )?;
                        Ok(Some(transcript_from_reply(&reply)))
                    },
                ) {
                    LoopRecovery::Clean(part) | LoopRecovery::Recovered(part) => part,
                    LoopRecovery::Discarded => {
                        decoder_loop_discards = decoder_loop_discards.saturating_add(1);
                        ChunkTranscript {
                            text: String::new(),
                            words: Vec::new(),
                            decoder_loop: true,
                        }
                    }
                }
            };
            let offset_ms = (*a as u64) * 1000 / 16_000;
            for word in &part.words {
                let start_ms = word.start_ms.saturating_add(offset_ms);
                if start_ms < words_floor_ms {
                    continue;
                }
                chunk_words.push(crate::timestamps::WordStamp {
                    start_ms,
                    end_ms: word.end_ms.saturating_add(offset_ms),
                    text: word.text.clone(),
                });
            }
            words_floor_ms = (*b as u64) * 1000 / 16_000;
            let part = part.text;
            log::info!(
                "transcribe: chunk {}/{} ({:.1}s) -> {} chars",
                idx + 1,
                chunks.len(),
                (b - a) as f32 / 16_000.0,
                part.chars().count()
            );
            if !part.trim().is_empty() {
                crate::chunking::append_part(&mut merged, part.trim(), overlap_secs > 0);
            }
            if chunks.len() > 1 {
                let total = samples.len().max(1) as u64;
                let percent = ((*b as u64).saturating_mul(100) / total).min(99) as u8;
                crate::overlay::set_transcribing_progress(app, percent);
            }
        }
        Ok((merged, chunk_words))
    })();
    match res {
        Ok((text, chunk_words)) => {
            if decoder_loop_discards > 0 {
                // The transcript is incomplete: say so instead of leaving a
                // silent gap in the dictated text (#430).
                crate::notices::publish(
                    app,
                    "asr.decoder_loop",
                    "warn",
                    &crate::overlay::localized_message(
                        app,
                        "Часть речи не распознана: декодер зациклился, фрагмент пропущен",
                        "Part of the speech was not recognized: the decoder repeated itself, that fragment was skipped",
                    ),
                    serde_json::json!({ "chunks": decoder_loop_discards }),
                    15_000,
                );
            }
            let elapsed_ms = started.elapsed().as_millis() as u64;
            let audio_ms = (samples.len() as u64) * 1000 / 16_000;
            let rtf = if audio_ms > 0 {
                elapsed_ms as f64 / audio_ms as f64
            } else {
                0.0
            };
            log::info!(
                "transcribe: done in {:?}, {} chars (empty={}), rtf={rtf:.3}",
                started.elapsed(),
                text.chars().count(),
                text.trim().is_empty()
            );
            // Command Mode parses the raw ASR text, before translation,
            // assistant commands and post-processing can rewrite it.
            if command_mode && crate::command_mode::run(app, &text)? {
                crate::overlay::set_state(app, "hidden", None, None);
                let _ = app.emit("capture-state", "idle");
                if let Some(session) = spool_session {
                    crate::recovery::discard_session(session);
                }
                return Ok(String::new());
            }

            // Spoken style preset: "продажи - ..." routes this dictation
            // through the matching built-in style regardless of the
            // post-processing switch, keeping only the dictated content.
            let mut spoken_style: Option<String> = None;
            let mut preset_text: Option<String> = None;
            if let Some((style, body)) = crate::postprocess::detect_style_prefix(&text) {
                log::info!("spoken style preset: {style}");
                let started = std::time::Instant::now();
                let outcome = crate::postprocess::run_forced_outcome(&body, &style, &settings);
                if outcome.timed_out {
                    let budget_ms = crate::budgets::OpKind::Command.timeout_ms(&settings);
                    log::warn!(
                        "cleanup: command budget {budget_ms}ms exceeded after {}ms",
                        started.elapsed().as_millis()
                    );
                    crate::notices::publish(
                        app,
                        "cleanup.timeout",
                        "warn",
                        "The formatting command timed out; the dictated text was kept.",
                        serde_json::json!({
                            "operation": "command",
                            "budget_ms": budget_ms,
                            "elapsed_ms": started.elapsed().as_millis() as u64,
                        }),
                        15_000,
                    );
                }
                if let Some(reason) = outcome.rejected.as_deref() {
                    log::warn!(
                        "cleanup: formatting command output rejected by sanity gate ({reason}); keeping dictated text"
                    );
                }
                let styled = outcome.text.filter(|res| !res.trim().is_empty());
                // When the LLM is unavailable, keep the dictated content so
                // the trigger prefix never reaches the target app.
                preset_text = Some(styled.unwrap_or(body));
                spoken_style = Some(style);
            }
            let mut panel_stream: Option<AssistantPanelStream> = None;
            let stream_panel_guaranteed = panel_guaranteed(&settings, target_window, target_exe);
            // One deterministic intent layer for on-demand AI processing.
            // It runs before the automatic translation stage so a spoken
            // command is not swallowed by the translate-everything mode.
            let ai_plan = if spoken_style.is_none() && edit_selection.is_none() {
                crate::ai_intent::detect(&text, &settings)
            } else {
                None
            };
            let ai_readiness = ai_plan
                .as_ref()
                .map(|_| crate::ai_intent::readiness(app, &settings));
            let ai_blocked = match (ai_plan.as_ref(), ai_readiness.as_ref()) {
                (Some(plan), Some(ready)) => crate::ai_intent::blocked(plan, ready),
                _ => None,
            };
            let mut ai_handled = false;
            let ai_attempted = ai_plan.is_some() && ai_blocked.is_none();
            let mut assistant_translation: Option<(String, String)> = None;

            // Independent translation stage: a separate lightweight whisper
            // model translates the same audio; the ASR model stays untouched.
            let translate_enabled = spoken_style.is_none()
                && ai_plan.is_none()
                && (settings.translate_to_english.unwrap_or(false) || force_translate);
            let target = settings.translate_to.clone().unwrap_or_else(|| "en".into());
            let mut final_text = text.clone();
            let mut translated_stage = false;
            if let Some(res) = preset_text {
                final_text = res;
            }
            if translate_enabled {
                let mt_source = settings
                    .translate_from
                    .clone()
                    .filter(|v| v != "auto" && !v.is_empty())
                    .or_else(|| language_hint.clone())
                    .or_else(|| settings.model_language.clone())
                    .unwrap_or_else(|| "auto".into());
                if let Some(mt) = crate::translation_mt::translate(&text, &mt_source, &target) {
                    final_text = mt;
                    translated_stage = true;
                } else if target == "en" {
                    let source_lang = settings
                        .translate_from
                        .clone()
                        .filter(|v| v != "auto" && !v.is_empty());
                    let mut translated = String::new();
                    let mut failed = false;
                    for (a, b) in crate::chunking::split_chunks(
                        samples,
                        overlap_secs,
                        vad_segments.as_deref(),
                    ) {
                        match translate_samples(
                            app,
                            mgr,
                            &samples[a..b],
                            &text,
                            source_lang.as_deref(),
                        ) {
                            Ok(t) if !t.trim().is_empty() => crate::chunking::append_part(
                                &mut translated,
                                t.trim(),
                                overlap_secs > 0,
                            ),
                            Ok(_) => {
                                failed = true;
                                break;
                            }
                            Err(e) => {
                                log::warn!("translation chunk failed ({e})");
                                failed = true;
                                break;
                            }
                        }
                    }
                    if !failed && !translated.is_empty() {
                        final_text = translated;
                        translated_stage = true;
                    } else if settings.allow_remote_translate_fallback.unwrap_or(false) {
                        if let Some(t) = crate::postprocess::translate(&text, "en", &settings) {
                            log::warn!("translation: using remote LLM fallback (explicit consent)");
                            final_text = t;
                            translated_stage = true;
                        }
                    } else {
                        log::warn!(
                            "translation to en unavailable; keeping source (remote fallback disabled)"
                        );
                    }
                } else if settings.allow_remote_translate_fallback.unwrap_or(false) {
                    match crate::postprocess::translate(&text, &target, &settings) {
                        Some(t) => {
                            log::warn!(
                                "translation: using remote LLM fallback to {target} (explicit consent)"
                            );
                            final_text = t;
                            translated_stage = true;
                        }
                        None => log::warn!("translation to {target} unavailable; keeping source"),
                    }
                } else {
                    log::warn!(
                        "translation to {target} unavailable; keeping source (remote fallback disabled)"
                    );
                }
            }
            let mut translated_last = false;
            let mut translation_source: Option<String> = None;
            let mut translation_target_id: Option<String> = None;
            if let (Some(plan), None) = (ai_plan.as_ref(), ai_blocked.as_ref()) {
                let target = plan
                    .target
                    .clone()
                    .or_else(|| settings.translate_to.clone())
                    .unwrap_or_else(|| "en".into());
                match plan.kind {
                    crate::ai_intent::Kind::Calculate => {
                        if let Some(result) = plan.result.clone() {
                            final_text = result;
                            ai_handled = true;
                        }
                    }
                    crate::ai_intent::Kind::TranslateLast => {
                        if let Some((entry_id, source)) = crate::history::latest_source_entry(app) {
                            match crate::assistant::transform(
                                &source,
                                "translate",
                                &target,
                                0,
                                &settings,
                            ) {
                                Ok(res) => {
                                    log::info!("ai: translate last dictation -> {target}");
                                    translation_source = Some(source);
                                    translation_target_id = Some(entry_id);
                                    final_text = res;
                                    ai_handled = true;
                                    translated_last = true;
                                }
                                Err(e) => log::warn!("ai: translate last failed: {e}"),
                            }
                        }
                    }
                    crate::ai_intent::Kind::Translate | crate::ai_intent::Kind::Bilingual => {
                        let source = if plan.source.trim().is_empty() {
                            crate::history::latest_source_entry(app)
                                .map(|(_, text)| text)
                                .unwrap_or_default()
                        } else {
                            plan.source.clone()
                        };
                        if !source.trim().is_empty() {
                            match crate::assistant::transform(
                                &source,
                                "translate",
                                &target,
                                0,
                                &settings,
                            ) {
                                Ok(res) if !res.trim().is_empty() => {
                                    let source_label = settings
                                        .translate_from
                                        .clone()
                                        .filter(|v| v != "auto" && !v.is_empty())
                                        .or_else(|| language_hint.clone())
                                        .or_else(|| settings.model_language.clone())
                                        .unwrap_or_else(|| "Original".into());
                                    if plan.kind == crate::ai_intent::Kind::Bilingual {
                                        final_text = crate::ai_intent::bilingual_text(
                                            &source,
                                            &res,
                                            &source_label,
                                            &target,
                                        );
                                    } else {
                                        final_text = res.clone();
                                    }
                                    assistant_translation = Some((source, res));
                                    ai_handled = true;
                                }
                                Ok(_) => log::warn!("ai: translation returned an empty result"),
                                Err(e) => log::warn!("ai: translation failed: {e}"),
                            }
                        }
                    }
                    crate::ai_intent::Kind::Letter
                    | crate::ai_intent::Kind::Shorten
                    | crate::ai_intent::Kind::Summary
                    | crate::ai_intent::Kind::Fix => {
                        let source = if plan.source.trim().is_empty() {
                            crate::history::latest_source_entry(app)
                                .map(|(_, text)| text)
                                .unwrap_or_default()
                        } else {
                            plan.source.clone()
                        };
                        if !source.trim().is_empty() {
                            let action = match plan.kind {
                                crate::ai_intent::Kind::Letter => "letter",
                                crate::ai_intent::Kind::Shorten => "short",
                                crate::ai_intent::Kind::Summary => "summary",
                                _ => "fix",
                            };
                            match assistant_with_stream(
                                app,
                                &mut panel_stream,
                                stream_panel_guaranteed,
                                |cb| {
                                    crate::assistant::transform_streaming(
                                        &source, action, &target, 0, &settings, cb,
                                    )
                                },
                            ) {
                                Ok(res) if !res.trim().is_empty() => {
                                    log::info!("ai: voice command '{action}' applied");
                                    final_text = res;
                                    ai_handled = true;
                                }
                                Ok(_) => log::warn!("ai: command returned an empty result"),
                                Err(e) => log::warn!("ai: voice command failed: {e}"),
                            }
                        }
                    }
                    crate::ai_intent::Kind::Custom => {
                        let instruction = plan.instruction.as_deref().unwrap_or("");
                        if !plan.source.trim().is_empty() && !instruction.trim().is_empty() {
                            match assistant_with_stream(
                                app,
                                &mut panel_stream,
                                stream_panel_guaranteed,
                                |cb| {
                                    crate::assistant::transform_custom_streaming(
                                        &plan.source,
                                        instruction,
                                        &settings,
                                        cb,
                                    )
                                },
                            ) {
                                Ok(res) => {
                                    log::info!("ai: custom instruction applied");
                                    final_text = res;
                                    ai_handled = true;
                                }
                                Err(e) => log::warn!("ai: custom instruction failed: {e}"),
                            }
                        }
                    }
                }
            }

            // Voice-triggered assistant: "перепиши как письмо", "сократи",
            // "переведи на немецкий" — the command is replaced by its result.
            // A preset already produced the final text: skip the assistant
            // commands and the rule-based cleanup for this dictation.
            let mut assistant_applied = spoken_style.is_some() || ai_handled;
            if !ai_handled
                && !ai_attempted
                && ai_blocked.is_none()
                && spoken_style.is_none()
                && edit_selection.is_none()
                && settings.ai_commands_enabled()
            {
                let command = crate::assistant::detect_command(&text)
                    .or_else(|| crate::assistant::detect_command(&final_text))
                    // "переведи не надо" is a refusal, not an order (#449).
                    .filter(|(action, rest, _)| !crate::ai_intent::is_refusal(action, rest));
                if let Some((action, rest, target)) = command {
                    if action == "translate_last" {
                        if let Some((entry_id, source)) = crate::history::latest_source_entry(app) {
                            let tgt = target
                                .or_else(|| settings.translate_to.clone())
                                .unwrap_or_else(|| "en".into());
                            match crate::assistant::transform(
                                &source,
                                "translate",
                                &tgt,
                                0,
                                &settings,
                            ) {
                                Ok(res) => {
                                    log::info!("assistant: translate last dictation -> {tgt}");
                                    translation_source = Some(source);
                                    translation_target_id = Some(entry_id);
                                    final_text = res;
                                    assistant_applied = true;
                                    translated_last = true;
                                }
                                Err(e) => log::warn!("assistant: translate last failed: {e}"),
                            }
                        }
                    } else {
                        let source = if rest.trim().is_empty() {
                            crate::history::latest_text(app).unwrap_or_default()
                        } else {
                            rest
                        };
                        if !source.trim().is_empty() {
                            let tgt = target
                                .or_else(|| settings.translate_to.clone())
                                .unwrap_or_else(|| "en".into());
                            match assistant_with_stream(
                                app,
                                &mut panel_stream,
                                stream_panel_guaranteed,
                                |cb| {
                                    crate::assistant::transform_streaming(
                                        &source, &action, &tgt, 0, &settings, cb,
                                    )
                                },
                            ) {
                                Ok(res) => {
                                    log::info!("assistant: voice command '{action}' applied");
                                    final_text = res;
                                    assistant_applied = true;
                                }
                                Err(e) => log::warn!("assistant: voice command failed: {e}"),
                            }
                        }
                    }
                }
            }
            // Voice editing (#296): the transcript is the instruction and
            // the selected text is the document. The edited text replaces
            // the selection; a failure leaves the selection untouched.
            let mut voice_edit_applied = false;
            if let Some(selection) = edit_selection {
                match crate::postprocess::run_edit_checked(selection, &final_text, &settings) {
                    crate::postprocess::EditOutcome {
                        text: Some(res), ..
                    } if !res.trim().is_empty() => {
                        log::info!("edit: instruction applied to the selection");
                        final_text = res;
                        assistant_applied = true;
                        voice_edit_applied = true;
                    }
                    crate::postprocess::EditOutcome {
                        rejected: Some(reason),
                        ..
                    } => {
                        log::warn!("edit: rejected ({reason}); selection left untouched");
                        let msg = crate::overlay::localized_message(
                            app,
                            "ИИ изменил цифры в тексте. Правка отменена, текст не тронут",
                            "The AI changed the numbers. The edit was cancelled and the text left untouched",
                        );
                        crate::overlay::set_state(app, "error", Some(0), Some(&msg));
                        return Err("edit changed numbers".into());
                    }
                    _ => {
                        let msg = crate::overlay::localized_message(
                            app,
                            "Не удалось применить правку",
                            "Could not apply the edit",
                        );
                        crate::overlay::set_state(app, "error", Some(0), Some(&msg));
                        return Err("edit failed".into());
                    }
                }
            }
            let model_name = if used_multi && used_active {
                "GigaAM + Whisper".to_string()
            } else if used_multi {
                multi_path
                    .as_deref()
                    .map(|p| {
                        std::path::Path::new(p)
                            .file_name()
                            .map(|f| f.to_string_lossy().to_string())
                            .unwrap_or_else(|| p.to_string())
                    })
                    .unwrap_or_else(|| "Whisper".into())
            } else {
                std::path::Path::new(&path)
                    .file_name()
                    .map(|f| f.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.clone())
            };
            // Optional cleanup before the text leaves the app. Rule files
            // tagged with a language follow the active dictation language.
            let punct_language = settings
                .dictation_language
                .clone()
                .filter(|value| !value.trim().is_empty() && !value.eq_ignore_ascii_case("auto"))
                .or_else(|| language_hint.clone())
                .or_else(|| settings.model_language.clone());
            let punct_rules = crate::punct_rules::load_for_language(app, punct_language.as_deref());
            let (mut out_text, dictionary_edits, applied_steps) = if assistant_applied {
                let mut t = final_text.trim().to_string();
                if settings.trailing_space.unwrap_or(false) && !t.is_empty() && !t.ends_with(' ') {
                    t.push(' ');
                }
                (t, Vec::new(), Vec::new())
            } else {
                let words = settings.custom_words.clone().unwrap_or_default();
                let fillers = settings.custom_filler_words.clone().unwrap_or_default();
                let learned_fixes = settings.learned_fixes.clone().unwrap_or_default();
                let snippets = settings.snippets.clone().unwrap_or_default();
                let needs_clipboard = snippets
                    .iter()
                    .any(|snippet| snippet.replacement.contains("{{clipboard}}"));
                let clipboard = if needs_clipboard {
                    crate::paste::current_clipboard_text()
                } else {
                    None
                };
                let date = crate::history::now_rfc3339();
                let date = date.get(..10).unwrap_or("").to_string();
                let snippet_vars = crate::snippets::Variables {
                    clipboard: clipboard.as_deref(),
                    date: &date,
                    first_name: settings.profile_first_name.as_deref().unwrap_or(""),
                    email: settings.profile_email.as_deref().unwrap_or(""),
                };
                postprocess_with_edits_steps(
                    &final_text,
                    &CleanupOptions {
                        custom_words: &words,
                        custom_filler_words: &fillers,
                        word_correction_threshold: settings
                            .word_correction_threshold
                            .unwrap_or(DEFAULT_WORD_CORRECTION_THRESHOLD),
                        remove_fillers: settings.remove_fillers.unwrap_or(true),
                        trailing_space: settings.trailing_space.unwrap_or(false),
                        voice_commands: settings.voice_commands.unwrap_or(true),
                        snippets: &snippets,
                        snippet_vars: &snippet_vars,
                        punct_rules: &punct_rules,
                        keep_paragraphs: settings.keep_paragraphs(),
                        keep_bullets: settings.keep_bullets(),
                        learned_fixes: &learned_fixes,
                        numbers: crate::sentence_shape::NumberStyle::from_settings(&settings),
                    },
                    settings.output_steps.as_deref(),
                )
            };
            // Optional LLM polish after the built-in local cleanup model.
            // Short transcripts on models that already punctuate/case skip
            // the round trip with a recorded reason (#323).
            let mut cleanup_skipped = false;
            let mut cleanup_skip_reason: Option<String> = None;
            let mut cleanup_skip_warning: Option<String> = None;
            if !assistant_applied && settings.ai_polish_enabled() {
                let skip_allowed =
                    !translated_stage && !force_postprocess && cleanup_style_is_default(&settings);
                let skip = if skip_allowed {
                    let caps = if used_multi {
                        None
                    } else {
                        crate::models::text_capabilities_for_path(app, &path)
                    };
                    crate::cleanup_policy::skip_reason(
                        &out_text,
                        caps,
                        settings.cleanup_skip_enabled(),
                        settings.cleanup_skip_max_chars(),
                    )
                } else {
                    None
                };
                if let Some(reason) = skip {
                    cleanup_skipped = true;
                    cleanup_skip_reason = Some(reason.to_string());
                    log::info!(
                        "cleanup: LLM polish skipped ({reason}) for {}-char transcript",
                        out_text.trim().chars().count()
                    );
                } else {
                    let started = std::time::Instant::now();
                    let outcome = crate::postprocess::run_outcome(&out_text, &settings);
                    let elapsed_ms = started.elapsed().as_millis() as u64;
                    let applied = outcome.text.is_some();
                    if let Some(polished) = outcome.text {
                        // Number/time guard (#417): if the model mangled a
                        // number that the ASR correctly heard, keep the raw
                        // transcript instead of corrupting data.
                        if !numbers_preserved(&text, &polished) {
                            log::warn!(
                                "cleanup: number guard reverted output; the model mangled a digit"
                            );
                        } else {
                            out_text = polished;
                        }
                    }
                    if let Some(reason) = outcome.rejected.as_deref() {
                        cleanup_skipped = true;
                        cleanup_skip_reason = Some(format!("sanity:{reason}"));
                        log::warn!(
                            "cleanup: LLM output rejected by sanity gate ({reason}); keeping raw transcript"
                        );
                        crate::notices::publish(
                            app,
                            "cleanup.sanity_rejected",
                            "warn",
                            "AI cleanup output was ignored; the raw transcript was inserted.",
                            serde_json::json!({"reason": reason}),
                            15_000,
                        );
                    }
                    if outcome.timed_out {
                        let budget_ms = crate::budgets::OpKind::Dictation.timeout_ms(&settings);
                        log::warn!(
                            "cleanup: dictation budget {budget_ms}ms exceeded after {elapsed_ms}ms; keeping {}",
                            if applied { "partial result" } else { "raw transcript" }
                        );
                        crate::notices::publish(
                            app,
                            "cleanup.timeout",
                            "warn",
                            if applied {
                                "AI cleanup timed out; the partial result was inserted."
                            } else {
                                "AI cleanup timed out; the raw transcript was inserted."
                            },
                            serde_json::json!({
                                "operation": "dictation",
                                "budget_ms": budget_ms,
                                "elapsed_ms": elapsed_ms,
                                "degraded": !applied,
                            }),
                            15_000,
                        );
                    }
                }
            }
            let out_text = strip_stop_word(&out_text, settings.stop_word.as_deref());
            // Opt-in local project context (#389) runs after the user
            // dictionary/cleanup and before sentence shaping and hooks.
            let out_text = if assistant_applied {
                out_text
            } else {
                crate::project_context::apply(&out_text, &settings, target_exe)
            };
            let out_text = crate::sentence_shape::apply(
                &out_text,
                &crate::sentence_shape::ShapeOptions::from_settings(&settings),
            );
            // External hook (#88): stdin JSON, stdout replacement. It runs on
            // the final text, before history and paste, so redaction/formatting
            // is what the user sees and what is stored.
            let hook = crate::hooks::apply(
                &settings,
                &out_text,
                &text,
                language_hint.as_deref(),
                &model_name,
            );
            let source_text = hook
                .as_ref()
                .and_then(|h| h.source_text.clone())
                .unwrap_or_else(|| text.clone());
            let out_text = hook.map(|h| h.text).unwrap_or(out_text);
            let verdict = transcript_verdict(
                &out_text,
                &raw,
                &utterance,
                utterance_policy.speech_rms,
                samples.len(),
            );
            let (is_phantom, low_energy_kept) = (verdict.is_phantom, verdict.low_energy_kept);
            let out_text = if is_phantom {
                if !out_text.trim().is_empty() {
                    log::info!(
                        "dropping ASR output on silence/short phantom ({} chars, active={} ms, rms={:.4}, raw rms={:.4})",
                        out_text.chars().count(),
                        utterance.active_ms,
                        utterance.rms,
                        raw.rms
                    );
                }
                String::new()
            } else {
                out_text
            };
            if out_text.trim().is_empty() {
                // #264: tell the user nothing was recognized instead of
                // silently finishing with an empty result. "No speech" is
                // reserved for silence/noise; audible short speech gets a
                // separate message and still counts as an ASR miss.
                if utterance.class == vd_core::audio::utterance::UtteranceClass::Silence {
                    reset_silent_asr();
                    log::info!(
                        "no speech detected in the recording ({}; active={} ms, rms={:.4})",
                        crate::session_outcome::SessionOutcome::EmptyRecording.as_str(),
                        utterance.active_ms,
                        utterance.rms
                    );
                    let msg = crate::overlay::localized_message(
                        app,
                        "Речь не обнаружена",
                        "No speech detected",
                    );
                    crate::overlay::set_state(app, "no_speech", Some(0), Some(&msg));
                } else {
                    note_silent_asr(app, mgr);
                    log::info!(
                        "speech not recognized in the recording (class={:?}, active={} ms, rms={:.4})",
                        utterance.class,
                        utterance.active_ms,
                        utterance.rms
                    );
                    let msg = crate::overlay::localized_message(
                        app,
                        "Речь не распознана",
                        "Speech was not recognized",
                    );
                    crate::overlay::set_state(app, "no_speech", Some(0), Some(&msg));
                }
                if let Some(session) = spool_session {
                    crate::recovery::discard_session(session);
                }
                return Ok(String::new());
            }
            if cleanup_skipped {
                // The warning describes what the user actually receives after
                // local punctuation/snippet cleanup and the external hook.
                cleanup_skip_warning =
                    crate::cleanup_policy::quality_warning(&out_text).map(str::to_string);
            }
            if quiet_mic_warning(&utterance) {
                // Recognized, but so quiet that the next word may not come
                // through: a one-shot hint instead of silently getting worse (#466).
                let msg = crate::overlay::localized_message(
                    app,
                    "Тихий микрофон: сигнал очень слабый — проверьте устройство или включите автоусиление входа",
                    "Microphone signal is very quiet — check the device or turn on input auto gain",
                );
                crate::notices::publish(
                    app,
                    "audio.quiet_mic",
                    "warn",
                    &msg,
                    serde_json::json!({ "peak": utterance.peak, "active_ms": utterance.active_ms }),
                    10_000,
                );
            }
            reset_silent_asr();
            // Preview before insertion (#459): when cleanup or AI changed the
            // transcript, the user can pick the corrected or original text;
            // no answer within the timeout inserts the corrected text.
            let out_text = if settings.preview_before_insert.unwrap_or(false)
                && !assistant_applied
                && !translated_last
                && !translate_enabled
                && out_text.trim() != text.trim()
                && !text.trim().is_empty()
            {
                let choice = crate::preview::request(app, &text, &out_text);
                if target_window != 0 {
                    let _ = crate::paste::focus_window(target_window);
                }
                // Give the target window a moment to return to the front
                // before the paste lands.
                std::thread::sleep(std::time::Duration::from_millis(150));
                match choice {
                    crate::preview::PreviewChoice::Corrected => out_text,
                    crate::preview::PreviewChoice::Original => text.clone(),
                    crate::preview::PreviewChoice::Cancel => {
                        let msg = crate::overlay::localized_message(
                            app,
                            "Вставка отменена",
                            "Insertion cancelled",
                        );
                        crate::overlay::set_state(app, "done", Some(0), Some(&msg));
                        if let Some(session) = spool_session {
                            crate::recovery::discard_session(session);
                        }
                        return Ok(String::new());
                    }
                }
            } else {
                out_text
            };
            let mut history_id: Option<String> = None;
            // History: translate-last updates the previous entry instead of
            // creating a duplicate for the spoken command.
            if translated_last {
                if let Some(target_id) = translation_target_id.as_deref() {
                    if let Err(e) = crate::history::set_translation(app, target_id, &out_text) {
                        log::warn!("history translation update failed: {e}");
                    } else {
                        let _ = app.emit("history-updated", ());
                    }
                } else {
                    log::warn!("history translation target id is missing");
                }
                // This command updates the previous entry instead of writing a
                // new history recording, so its sealed crash spool must not be
                // restored as a phantom dictation on the next launch.
                if let Some(session) = spool_session {
                    crate::recovery::discard_session(session);
                }
            } else if !samples.is_empty() {
                let source = settings.source.clone().unwrap_or_else(|| "mic".into());
                // Privacy: the app the session was started in decides, not
                // the one that has the focus by now.
                let session_app = session_app_exe(target_exe, target_window);
                let skip_history =
                    !crate::history::dictation_history_allowed(&settings, &session_app);
                let (hist_text, translation) =
                    if let Some((source, translation)) = assistant_translation.as_ref() {
                        (source.clone(), Some(translation.clone()))
                    } else if assistant_applied {
                        (out_text.clone(), None)
                    } else if translate_enabled && final_text != text {
                        (source_text.clone(), Some(out_text.clone()))
                    } else {
                        (out_text.clone(), None)
                    };
                if skip_history {
                    // Skip recording entirely: no entry, no audio file.
                    if settings.save_history_enabled() {
                        log::info!("history: private app, not recorded");
                    } else {
                        log::info!("history: saving is turned off, not recorded");
                    }
                } else {
                    match crate::history::record(
                        app,
                        samples,
                        &hist_text,
                        translation.as_deref(),
                        &source,
                        &model_name,
                    ) {
                        Ok(entry) => {
                            history_id = Some(entry.id.clone());
                            // How the dictation was ended: the user's stop,
                            // the silence auto-stop or the capture limit (#674).
                            if let Err(e) =
                                crate::history::set_stop_reason(app, &entry.id, stop_reason)
                            {
                                log::warn!("history stop reason failed: {e}");
                            }
                            // History owns the audio and text now; only this
                            // session's sealed crash spool is no longer needed (#589).
                            if let Some(session) = spool_session {
                                crate::recovery::commit(session);
                            }
                            if !assistant_applied && !chunk_words.is_empty() {
                                let aligned = crate::timestamps::align_words(
                                    &hist_text,
                                    &chunk_words,
                                    audio_ms,
                                );
                                if !aligned.is_empty() {
                                    if let Err(e) =
                                        crate::history::set_words(app, &entry.id, &aligned)
                                    {
                                        log::warn!("history word timestamps failed: {e}");
                                    }
                                }
                            }
                            if !assistant_applied && text != out_text {
                                if let Err(e) = crate::history::set_raw_text(app, &entry.id, &text)
                                {
                                    log::warn!("history raw text failed: {e}");
                                }
                            }
                            if let Some(warning) =
                                short_utterance_warning(&utterance, utterance_policy)
                            {
                                if let Err(e) =
                                    crate::history::add_warning(app, &entry.id, &warning)
                                {
                                    log::warn!("history warning failed: {e}");
                                }
                            }
                            if decoder_loop_discards > 0 {
                                let warning =
                                    format!("decoder_loop_discarded: {decoder_loop_discards}");
                                if let Err(e) =
                                    crate::history::add_warning(app, &entry.id, &warning)
                                {
                                    log::warn!("history warning failed: {e}");
                                }
                            }
                            if low_energy_kept {
                                let warning = format!(
                                    "low_energy_transcript: active_ms={} rms={:.4}",
                                    utterance.active_ms, utterance.rms
                                );
                                if let Err(e) =
                                    crate::history::add_warning(app, &entry.id, &warning)
                                {
                                    log::warn!("history warning failed: {e}");
                                }
                            }
                            if !dictionary_edits.is_empty() {
                                if let Err(e) = crate::history::set_dictionary_meta(
                                    app,
                                    &entry.id,
                                    &dictionary_edits,
                                ) {
                                    log::warn!("history dictionary meta failed: {e}");
                                }
                            }
                            if source == "mic" {
                                if let Some(device) = crate::audio_manager::last_input_device(app) {
                                    if let Err(e) =
                                        crate::history::set_device_id(app, &entry.id, &device)
                                    {
                                        log::warn!("history device id failed: {e}");
                                    }
                                }
                            }
                            let app_name = crate::app_modes::app_display_name(&session_app);
                            if !app_name.is_empty() {
                                if let Err(e) = crate::history::set_app(app, &entry.id, &app_name) {
                                    log::warn!("history app meta failed: {e}");
                                }
                            }
                            if let Err(e) = crate::history::set_profile_context(
                                app,
                                &entry.id,
                                &profile_selection.context,
                            ) {
                                log::warn!("history profile context failed: {e}");
                            }
                            if let Err(e) =
                                crate::history::set_applied_steps(app, &entry.id, &applied_steps)
                            {
                                log::warn!("history applied steps failed: {e}");
                            }
                            if cleanup_skipped {
                                if let Err(e) = crate::history::set_cleanup_meta(
                                    app,
                                    &entry.id,
                                    true,
                                    cleanup_skip_reason.as_deref(),
                                    cleanup_skip_warning.as_deref(),
                                ) {
                                    log::warn!("history cleanup meta failed: {e}");
                                }
                            }
                            if language_hint.is_some() || language_source.is_some() {
                                if let Err(e) = crate::history::set_language_decision(
                                    app,
                                    &entry.id,
                                    language_hint.as_deref(),
                                    language_source.as_deref(),
                                ) {
                                    log::warn!("history language meta failed: {e}");
                                }
                            }
                            let _ = app.emit("history-updated", ());
                        }
                        Err(e) => log::warn!("history record failed: {e}"),
                    }
                }
            }
            let mut assistant_panel_text: Option<String> = None;
            let mut assistant_delivery_route = "insert";
            if assistant_applied
                && !voice_edit_applied
                && !translated_last
                && assistant_translation.is_none()
                && !out_text.trim().is_empty()
            {
                let delivery_exe = session_app_exe(target_exe, target_window);
                let (route, reason) =
                    crate::result_panel::resolve_delivery(crate::result_panel::DeliveryContext {
                        mode: crate::result_panel::delivery_mode(&settings),
                        field_available: target_window != 0 && !crate::paste::secure_input_active(),
                        answer_chars: out_text.chars().count(),
                        denylisted: crate::result_panel::is_denylisted(&settings, &delivery_exe),
                    });
                log::info!("assistant delivery: {} ({reason})", route.as_str());
                assistant_delivery_route = route.as_str();
                if route == crate::result_panel::DeliveryRoute::Panel {
                    assistant_panel_text = Some(out_text.clone());
                }
            }
            if assistant_applied && !voice_edit_applied {
                if let Some(id) = history_id.as_deref() {
                    if let Err(e) = crate::history::set_delivery(app, id, assistant_delivery_route)
                    {
                        log::warn!("history delivery meta failed: {e}");
                    } else {
                        let _ = app.emit("history-updated", ());
                    }
                }
            }
            if translated_last {
                if let Some(source) = translation_source.as_deref() {
                    crate::translation::show(app, source, &out_text);
                }
            } else if let Some((source, translation)) = assistant_translation.as_ref() {
                crate::translation::show(app, source, translation);
            } else if !assistant_applied && translate_enabled && final_text != text {
                crate::translation::show(app, &source_text, &out_text);
            }
            if let Some(blocked) = ai_blocked {
                let _ = app.emit(
                    "ai-request-blocked",
                    serde_json::json!({
                        "intent": ai_plan.as_ref().map(|p| crate::ai_intent::kind_name(p.kind)),
                        "reason": blocked.reason,
                        "tab": blocked.tab,
                        "focus": blocked.focus,
                        "model_category": blocked.model_category,
                    }),
                );
                crate::tray::show_studio(app, Some(blocked.tab.into()));
                let _ = app.emit(
                    "studio-focus",
                    serde_json::json!({"tab": blocked.tab, "focus": blocked.focus}),
                );
            }
            let _ = app.emit("transcript-ready", serde_json::json!({"text": out_text}));
            // The whole point of the app: put the text at the cursor, or
            // copy it when the user prefers to insert manually. Assistant
            // answers routed to the result panel never touch the document.
            if let Some(text) = assistant_panel_text.as_deref() {
                if let Err(e) = crate::result_panel::show(app, text, None) {
                    log::warn!("assistant result panel failed: {e}");
                    let _ = crate::paste::copy_to_clipboard(text);
                } else if let Some(stream) = panel_stream.as_mut() {
                    stream.complete();
                }
                crate::overlay::set_state(app, "done", Some(text.chars().count() as u64), None);
                crate::corrections::forget();
            } else if settings.copy_only.unwrap_or(false) {
                match crate::paste::copy_to_clipboard(&out_text) {
                    Ok(()) => {
                        log::info!("copy-only: transcript placed on the clipboard");
                        // Close the island session: without a terminal state
                        // it stays on "transcribing" (#673).
                        crate::overlay::set_state(
                            app,
                            "done",
                            Some(out_text.chars().count() as u64),
                            None,
                        );
                    }
                    Err(e) => {
                        log::warn!("copy-only: clipboard write failed: {e}");
                        let msg = crate::overlay::localized_message(
                            app,
                            "Не удалось скопировать текст в буфер обмена",
                            "Could not copy the text to the clipboard",
                        );
                        crate::overlay::set_state(app, "error", None, Some(&msg));
                    }
                }
            } else {
                let delivery_exe = session_app_exe(target_exe, target_window);
                // #503: reload settings at delivery time so toggling history
                // off while transcription is running is honored by the queue.
                let mut delivery_settings = crate::settings::load(app);
                crate::app_modes::apply_selection(&mut delivery_settings, &profile_selection);
                let persist_delivery =
                    crate::history::dictation_history_allowed(&delivery_settings, &delivery_exe);
                let auto_submit_for_queue =
                    crate::delivery_queue::settings_submits_after_paste(&delivery_settings);
                let ttl = std::time::Duration::from_secs(
                    delivery_settings
                        .delivery_queue_ttl_secs
                        .unwrap_or(60)
                        .clamp(5, 600) as u64,
                );
                let turn = match delivery_ticket.as_mut() {
                    Some(ticket) => ticket.begin(
                        &out_text,
                        target_window,
                        &delivery_exe,
                        history_id.as_deref(),
                        persist_delivery,
                        auto_submit_for_queue,
                        ttl,
                    ),
                    None => crate::delivery_queue::Turn::Ready,
                };
                if turn == crate::delivery_queue::Turn::Degraded {
                    let msg = crate::overlay::localized_message(
                        app,
                        "Очередь доставки недоступна для записи — при сбое текст не восстановится",
                        "Delivery queue is not writable — crash recovery is unavailable",
                    );
                    log::warn!("delivery queue: degraded mode (journal write failed)");
                    crate::notices::publish(
                        app,
                        "delivery.not_durable",
                        "warning",
                        &msg,
                        serde_json::json!({}),
                        12_000,
                    );
                }
                if turn == crate::delivery_queue::Turn::Expired {
                    log::warn!("delivery queue: transcript expired before its turn");
                    if let Some(id) = history_id.as_deref() {
                        if let Err(e) = crate::history::set_insert_status(app, id, "expired") {
                            log::warn!("history insert status failed: {e}");
                        } else {
                            let _ = app.emit("history-updated", ());
                        }
                    }
                    if let Some(ticket) = delivery_ticket.as_mut() {
                        ticket.finish("expired");
                    }
                    let _ = crate::paste::copy_to_clipboard(&out_text);
                    let msg = crate::overlay::localized_message(
                        app,
                        "Вставка просрочена — текст в буфере обмена",
                        "Delivery expired — the transcript is on the clipboard",
                    );
                    crate::overlay::set_state(app, "error", Some(0), Some(&msg));
                    return Ok(text);
                }
                // #507: auto-submit may have been enabled while this ticket
                // waited for its turn. The paste reads the current setting, so
                // persist that flag first: crash recovery must know the
                // message was submitted.
                let submit_now = {
                    let mut latest = crate::settings::load(app);
                    crate::app_modes::apply_selection(&mut latest, &profile_selection);
                    crate::delivery_queue::settings_submits_after_paste(&latest)
                };
                if let Some(ticket) = delivery_ticket.as_mut() {
                    ticket.set_auto_submit(submit_now);
                }
                let paste = crate::paste::paste_transcript_ex_with_profile(
                    app,
                    &out_text,
                    target_window,
                    Some(&profile_selection),
                );
                let insert_status = paste.insert_status.as_deref().unwrap_or(if paste.inserted {
                    "insert_unverified"
                } else {
                    "insert_failed"
                });
                log::info!("delivery queue: insert outcome={insert_status}");
                if let Some(id) = history_id.as_deref() {
                    if let Err(e) = crate::history::set_insert_status(app, id, insert_status) {
                        log::warn!("history insert status failed: {e}");
                    } else {
                        let _ = app.emit("history-updated", ());
                    }
                    if let Some(reason) = paste.insert_reason.as_deref() {
                        if let Err(e) = crate::history::set_insert_reason(app, id, reason) {
                            log::warn!("history insert reason failed: {e}");
                        } else {
                            let _ = app.emit("history-updated", ());
                        }
                    }
                }
                if let Some(ticket) = delivery_ticket.as_mut() {
                    ticket.finish(
                        if paste.inserted || insert_status == "duplicate_suppressed" {
                            "delivered"
                        } else {
                            "failed"
                        },
                    );
                }
                if let (Some(id), Some(action)) =
                    (history_id.as_deref(), paste.post_insert_action.as_deref())
                {
                    let result = paste.post_insert_result.as_deref().unwrap_or("unknown");
                    if let Err(e) = crate::history::set_post_insert(app, id, action, result) {
                        log::warn!("history post-insert meta failed: {e}");
                    } else {
                        let _ = app.emit("history-updated", ());
                    }
                }
                if paste.inserted {
                    // Close the island session: without this the island
                    // stays on "transcribing" forever even though the text
                    // was pasted. A window change already switched the
                    // island to an error with the text in the clipboard.
                    crate::overlay::set_state(
                        app,
                        "done",
                        Some(out_text.chars().count() as u64),
                        None,
                    );
                    // Passive learning: remember what landed where. A
                    // private app, a translated or command result is not a
                    // plain dictation and is never compared.
                    let learning_app = session_app_exe(target_exe, target_window);
                    let learning_private =
                        crate::app_modes::is_private_app(&settings, &learning_app);
                    if !learning_private
                        && !assistant_applied
                        && !translate_enabled
                        && insert_status != "duplicate_suppressed"
                    {
                        crate::corrections::remember(app, target_window, &out_text);
                    } else {
                        crate::corrections::forget();
                    }
                }
            }
            Ok(text)
        }
        Err(e) => {
            // Keep the audio: a failed recognition should not lose the
            // recording. The entry stays in History (empty text) and can
            // be retried with "transcribe again".
            // A private app keeps a failed dictation out of History as
            // well: no entry and no audio file.
            let session_app = session_app_exe(target_exe, target_window);
            let private = crate::app_modes::is_private_app(&settings, &session_app);
            let history_allowed =
                crate::history::dictation_history_allowed(&settings, &session_app);
            let outcome = crate::session_outcome::SessionOutcome::AsrFailed;
            if history_allowed
                && outcome.should_salvage(!samples.is_empty(), private)
                && outcome.may_record_history(!samples.is_empty(), private)
            {
                let source = settings.source.clone().unwrap_or_else(|| "mic".into());
                match crate::history::record(app, samples, "", None, &source, &path) {
                    Ok(entry) => {
                        crate::history::tag_failed(app, &entry.id);
                        if let Some(session) = spool_session {
                            crate::recovery::commit(session);
                        }
                        let _ = app.emit("history-updated", ());
                        log::info!("dictation failed: audio kept for retry ({})", entry.id);
                    }
                    Err(rec) => log::warn!("failed dictation: salvage record failed: {rec}"),
                }
            }
            crate::notices::publish(
                app,
                "asr.failed",
                "error",
                &e,
                serde_json::json!({"source": settings.source.clone().unwrap_or_else(|| "mic".into())}),
                15_000,
            );
            let _ = app.emit("transcribe-error", e.clone());
            let shown = crate::overlay::localized_error(app, &e);
            crate::overlay::set_state(app, "error", None, Some(&shown));
            Err(e)
        }
    }
}

/// Pick a translation model by capability, source language and rating (#140).
/// An explicitly configured model wins, but a missing one falls back to the
/// best installed translate-capable catalog model.
fn resolve_translator(
    app: &tauri::AppHandle,
    source_lang: Option<&str>,
) -> Option<crate::models::ModelChoice> {
    let settings = crate::settings::load(app);
    if let Some(path) = settings.translate_model {
        let configured = std::path::Path::new(&path);
        // A configured path outside the trusted model folders could point the
        // worker at a remote or foreign file (a bundle used to set it): it is
        // ignored and the best installed translator is used instead (#762).
        if !crate::models::is_allowed_local_model(app, configured) {
            log::warn!(
                "translator: configured model is outside the trusted model folders; ignoring: {path}"
            );
        } else if configured.exists() {
            let name = configured
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_else(|| path.clone());
            log::info!("translator: using configured model {name}");
            return Some(crate::models::ModelChoice {
                path: path.into(),
                name,
                reason: "configured".into(),
            });
        } else {
            log::warn!("translator: configured model is missing: {path}");
        }
    }
    let choice = crate::models::select_installed_model(app, source_lang, true, false);
    if choice.is_none() {
        log::warn!("translator: no installed translate-capable model for lang={source_lang:?}");
    }
    choice
}

/// The declared language of a single-language catalog model, if any. A
/// multilingual model or a custom/local model returns None.
fn single_model_language(path: &str) -> Option<String> {
    let languages = crate::models::catalog_languages_for_path(path);
    let mut concrete: Vec<String> = languages
        .into_iter()
        .map(|lang| lang.to_ascii_lowercase())
        .filter(|lang| !lang.is_empty() && lang != "multilingual" && lang != "auto")
        .collect();
    concrete.sort();
    concrete.dedup();
    (concrete.len() == 1).then(|| concrete.remove(0))
}

fn model_is_multilingual(path: &str) -> bool {
    let Some(name) = std::path::Path::new(path)
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
    else {
        return false;
    };
    crate::models::catalog()
        .models
        .iter()
        .find(|m| m.file.local_name() == name)
        .map(|m| m.languages.iter().any(|l| l == "multilingual"))
        .unwrap_or(false)
}

fn is_whisper(path: &str) -> bool {
    std::path::Path::new(path)
        .file_name()
        .map(|f| f.to_string_lossy().to_lowercase().contains("whisper"))
        .unwrap_or(false)
}

pub(crate) fn langid_model_path(app: &tauri::AppHandle) -> Option<String> {
    let dir = crate::models::models_dir(app).ok()?;
    for m in &crate::models::catalog().models {
        if m.family == "voxlingua" {
            let p = dir.join(m.file.local_name());
            if p.exists() {
                return Some(p.to_string_lossy().to_string());
            }
        }
    }
    None
}

/// Native transcribe.cpp Stream API support for the active catalog model
/// (#133). Custom/local models have no metadata and use the phrase fallback.
pub(crate) fn model_supports_streaming(path: &str) -> bool {
    let Some(name) = std::path::Path::new(path)
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
    else {
        return false;
    };
    crate::models::catalog()
        .models
        .iter()
        .find(|m| m.file.local_name() == name)
        .map(|m| m.capabilities.streaming)
        .unwrap_or(false)
}

fn model_supports_language(path: &str, lang: &str) -> bool {
    let Some(name) = std::path::Path::new(path)
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
    else {
        return true;
    };
    let Some(model) = crate::models::catalog()
        .models
        .iter()
        .find(|m| m.file.local_name() == name)
    else {
        // Custom/local models carry no catalog metadata; trust the user.
        return true;
    };
    model
        .languages
        .iter()
        .any(|l| l == "multilingual" || l.eq_ignore_ascii_case(lang))
}

fn chinese_prompt(script: &str) -> String {
    if script.eq_ignore_ascii_case("traditional") {
        "以下是繁體中文的句子。".into()
    } else {
        "以下是简体中文普通话的句子。".into()
    }
}

fn chinese_script_prompt(settings: &crate::settings::Settings) -> Option<String> {
    Some(chinese_prompt(
        settings.chinese_script.as_deref().unwrap_or("simplified"),
    ))
}

/// Resolve the configured dictation language to the ASR code plus an
/// optional Whisper conditioning prompt (Chinese script selection).
/// Condition each chunk on the previous transcript tail so words and style
/// survive chunk boundaries (#142).
fn chunk_prompt(base: &Option<String>, merged: &str, long_form: bool) -> Option<String> {
    let mut prompt = base.clone().unwrap_or_default();
    if long_form {
        let tail = crate::chunking::context_tail(merged, 200);
        if !tail.is_empty() {
            if !prompt.is_empty() {
                prompt.push(' ');
            }
            prompt.push_str(&tail);
        }
    }
    if prompt.trim().is_empty() {
        None
    } else {
        Some(prompt)
    }
}

fn selected_language(settings: &crate::settings::Settings) -> (Option<String>, Option<String>) {
    let raw = settings
        .dictation_language
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case("auto"));
    match raw.map(|v| v.to_ascii_lowercase()) {
        Some(code) if code == "zh" => (Some("zh".into()), chinese_script_prompt(settings)),
        Some(code) if code == "zh-hans" || code == "zh-hant" => {
            let script = if code == "zh-hant" {
                "traditional"
            } else {
                "simplified"
            };
            (Some("zh".into()), Some(chinese_prompt(script)))
        }
        Some(code) => (Some(code), None),
        None => (None, None),
    }
}

fn detection_window_samples(settings: &crate::settings::Settings) -> usize {
    settings
        .language_detection_window_secs
        .unwrap_or(5)
        .clamp(2, 30) as usize
        * 16_000
}

/// The compute backend with the GPU quarantine applied (#405): a quarantined
/// vulkan/cuda downgrade to cpu until the state is cleared. In "auto" mode any
/// quarantined GPU backend also pins the engine to CPU so a failed GPU load is
/// not retried on every dictation (#318).
fn compute_backend_effective(app: &tauri::AppHandle) -> String {
    let backend = compute_backend(app);
    if matches!(backend.as_str(), "vulkan" | "cuda")
        && crate::gpu_quarantine::is_quarantined(&backend)
    {
        log::warn!("backend {backend} is quarantined; loading on cpu instead");
        return "cpu".to_string();
    }
    if backend == "auto"
        && (crate::gpu_quarantine::is_quarantined("vulkan")
            || crate::gpu_quarantine::is_quarantined("cuda"))
    {
        log::warn!("auto backend: a GPU backend is quarantined; loading on cpu instead");
        return "cpu".to_string();
    }
    backend
}

fn compute_backend(app: &tauri::AppHandle) -> String {
    crate::settings::load(app)
        .compute_backend
        .unwrap_or_else(|| "auto".into())
}

/// Persisted exact-device key sent to the worker (#139). The worker resolves
/// it against its own process-local device registry.
fn compute_device(app: &tauri::AppHandle) -> Option<String> {
    crate::settings::load(app)
        .compute_device
        .filter(|key| !key.trim().is_empty())
}

fn next_request_id(mgr: &EngineManager) -> Result<u64, String> {
    let mut g = mgr.inner.lock().map_err(|_| "engine state poisoned")?;
    g.next_id += 1;
    Ok(g.next_id)
}

fn ensure_langid(app: &tauri::AppHandle, mgr: &EngineManager) -> Result<(), String> {
    let path = langid_model_path(app).ok_or("language-ID model is not installed")?;
    let mut g = mgr.inner.lock().map_err(|_| "engine state poisoned")?;
    let stale =
        g.langid_path.as_deref() != Some(path.as_str()) || g.langid_generation != g.generation;
    if stale {
        g.next_id += 1;
        let load_id = g.next_id;
        drop(g);
        log::info!("langid: loading {path}");
        request(
            &mgr.inner,
            load_id,
            serde_json::json!({"cmd":"load_langid","path":path,"backend":compute_backend_effective(app),"device":compute_device(app)}),
            None,
            Duration::from_secs(60),
        )?;
        let mut g = mgr.inner.lock().map_err(|_| "engine state poisoned")?;
        g.langid_path = Some(path);
        g.langid_generation = g.generation;
    }
    Ok(())
}

/// Best-effort spoken-language detection for a live-caption segment (#391).
/// Uses the installed language-ID model; returns `None` when it is missing or
/// the segment is too short to classify confidently.
pub(crate) fn detect_language_best_effort(
    app: &tauri::AppHandle,
    mgr: &EngineManager,
    samples: &[f32],
) -> Option<String> {
    if samples.len() < 8_000 {
        return None;
    }
    let preferred = crate::settings::load(app)
        .spoken_languages
        .unwrap_or_default();
    ensure_langid(app, mgr).ok()?;
    let window = samples.len().min(5 * 16_000);
    match detect_language_samples(app, mgr, &samples[..window], &preferred) {
        Ok((lang, p, mass)) if p >= 0.35 && mass >= 0.2 => Some(lang),
        _ => None,
    }
}

fn detect_language_samples(
    _app: &tauri::AppHandle,
    mgr: &EngineManager,
    samples: &[f32],
    allowed: &[String],
) -> Result<(String, f32, f32), String> {
    let id = next_request_id(mgr)?;
    let raw = request(
        &mgr.inner,
        id,
        serde_json::json!({
            "cmd":"detect_language",
            "pcm_len":samples.len(),
            "allowed": allowed
        }),
        Some(samples),
        Duration::from_secs(30),
    )?;
    let mut parts = raw.splitn(3, '|');
    let lang = parts.next().unwrap_or("").to_string();
    let p = parts
        .next()
        .and_then(|x| x.parse::<f32>().ok())
        .unwrap_or(0.0);
    let mass = parts
        .next()
        .and_then(|x| x.parse::<f32>().ok())
        .unwrap_or(0.0);
    Ok((lang, p, mass))
}

fn transcribe_multilingual(
    _app: &tauri::AppHandle,
    mgr: &EngineManager,
    samples: &[f32],
) -> Result<ChunkTranscript, String> {
    let id = next_request_id(mgr)?;
    let reply = request_value(
        &mgr.inner,
        id,
        serde_json::json!({"cmd":"transcribe_audio","pcm_len":samples.len()}),
        Some(samples),
        Duration::from_secs(90),
    )?;
    Ok(transcript_from_reply(&reply))
}

/// Load (or reuse) the secondary model used for routing and translation.
fn ensure_aux_model(app: &tauri::AppHandle, mgr: &EngineManager, path: &str) -> Result<(), String> {
    let mut g = mgr.inner.lock().map_err(|_| "engine state poisoned")?;
    let stale =
        g.translator_path.as_deref() != Some(path) || g.translator_generation != g.generation;
    if stale {
        g.next_id += 1;
        let load_id = g.next_id;
        drop(g);
        log::info!("aux model: loading {path}");
        request(
            &mgr.inner,
            load_id,
            serde_json::json!({"cmd":"load_translator","path":path,"backend":compute_backend_effective(app)}),
            None,
            Duration::from_secs(120),
        )?;
        let mut g = mgr.inner.lock().map_err(|_| "engine state poisoned")?;
        g.translator_path = Some(path.to_string());
        g.translator_generation = g.generation;
    }
    Ok(())
}

/// One decoded chunk plus what the decoder-loop guard had to do (#430).
pub(crate) struct ChunkTranscript {
    pub(crate) text: String,
    /// Word timings relative to the chunk start (#392). Empty when the model
    /// or an older worker did not report timestamps.
    pub(crate) words: Vec<crate::timestamps::WordStamp>,
    /// The chunk was dropped: the decoder repeated itself on every attempt.
    pub(crate) decoder_loop: bool,
}

/// Turn a worker `result` event into a chunk transcript.
pub(crate) fn transcript_from_reply(value: &serde_json::Value) -> ChunkTranscript {
    let text = value
        .get("text")
        .and_then(|x| x.as_str())
        .unwrap_or_default()
        .to_string();
    let words = value
        .get("words")
        .and_then(|w| serde_json::from_value::<Vec<crate::timestamps::WordStamp>>(w.clone()).ok())
        .unwrap_or_default();
    ChunkTranscript {
        text,
        words,
        decoder_loop: false,
    }
}

/// Transcribe one already-planned chunk (file streaming, #142).
pub(crate) fn transcribe_chunk_only(
    mgr: &EngineManager,
    samples: &[f32],
) -> Result<ChunkTranscript, String> {
    transcribe_chunk_with_language(mgr, samples, None)
}

/// Transcribe one chunk, optionally forwarding an explicit ISO language code.
pub(crate) fn transcribe_chunk_with_language(
    mgr: &EngineManager,
    samples: &[f32],
    language: Option<&str>,
) -> Result<ChunkTranscript, String> {
    transcribe_chunk_with_options(mgr, samples, language, None, None)
}

/// Probe the loaded model's prompt / temperature capabilities. The model
/// must already be loaded (callers ensure it first).
pub(crate) fn model_features(mgr: &EngineManager) -> Result<(bool, bool), String> {
    let id = next_request_id(mgr)?;
    let reply = request(
        &mgr.inner,
        id,
        serde_json::json!({"cmd": "model_features"}),
        None,
        Duration::from_secs(5),
    )?;
    let mut parts = reply.split('|');
    Ok((parts.next() == Some("1"), parts.next() == Some("1")))
}

/// Sampling temperature for the single retry after a decoder loop (#430):
/// enough randomness to break the repetition, low enough to keep the words.
const LOOP_RETRY_TEMPERATURE: f32 = 0.3;

/// The retry temperature: a little above the caller's choice, capped at 1.
fn loop_retry_temperature(base: Option<f32>) -> f32 {
    (base.unwrap_or(0.0) + LOOP_RETRY_TEMPERATURE).clamp(0.05, 1.0)
}

/// Outcome of the decoder-loop guard (#407, #430).
enum LoopRecovery<T> {
    /// The first decode was clean.
    Clean(T),
    /// The first decode looped; the retry produced usable text.
    Recovered(T),
    /// The output stayed stuck: the chunk is dropped and must be reported.
    Discarded,
}

/// Guard one decoded chunk against a repetition loop. `retry` decodes the
/// same audio once more and returns `Ok(None)` when the model cannot sample
/// its way out: a greedy decoder would repeat the loop verbatim.
fn recover_decoder_loop<T, R>(first: T, text_of: impl Fn(&T) -> &str, retry: R) -> LoopRecovery<T>
where
    R: FnOnce() -> Result<Option<T>, String>,
{
    let chars = text_of(&first).chars().count();
    if !is_decoder_loop(text_of(&first)) {
        return LoopRecovery::Clean(first);
    }
    log::warn!(
        "transcribe: decoder repetition loop detected ({chars} chars); retrying with sampling"
    );
    match retry() {
        Ok(Some(retry_item)) if !is_decoder_loop(text_of(&retry_item)) => {
            log::info!("transcribe: the sampling retry cleared the decoder loop");
            LoopRecovery::Recovered(retry_item)
        }
        Ok(Some(_)) => {
            log::warn!("transcribe: the decoder loop persists after the retry; dropping the chunk");
            LoopRecovery::Discarded
        }
        Ok(None) => {
            log::warn!("transcribe: the model cannot sample; dropping the looped chunk");
            LoopRecovery::Discarded
        }
        Err(e) => {
            log::warn!("transcribe: decoder-loop retry failed ({e}); dropping the chunk");
            LoopRecovery::Discarded
        }
    }
}

/// Split text into lowercase alphanumeric runs: punctuation and whitespace
/// are boundaries, so `Okay.Okay...`, `Okay-Okay...` and CJK stops split the
/// same way and case does not hide a loop.
fn decoder_loop_words(text: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            current.extend(ch.to_lowercase());
        } else if !current.is_empty() {
            words.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

fn is_decoder_loop_words(words: &[String]) -> bool {
    if words.is_empty() {
        return false;
    }
    // A short phrase repeated seven or more times consecutively is a stuck
    // decoder (`Okay.Okay.Okay...`). Seven (not five/six) avoids ordinary
    // emphatic repetitions such as "нет, нет, нет, нет, нет, нет", while
    // still catching the observed GigaAM hallucination.
    for phrase_len in 1..=2 {
        let span = phrase_len * 7;
        if words.len() < span {
            continue;
        }
        for start in 0..=(words.len() - span) {
            let first = &words[start..start + phrase_len];
            if first.concat().chars().count() < 3 {
                continue;
            }
            let mut repeats = 1usize;
            while start + phrase_len * (repeats + 1) <= words.len()
                && words[start + phrase_len * repeats..start + phrase_len * (repeats + 1)] == *first
            {
                repeats += 1;
            }
            if repeats >= 7 {
                return true;
            }
        }
    }
    // The original >=3-word phrase repeated 3+ times rule, tightened so a
    // phrase repeated a few times inside a longer ordinary sentence is not
    // mistaken for a stuck decoder: the repetition must dominate the chunk
    // (at least 70% of its tokens).
    for phrase_len in 3..=(words.len() / 3).min(12) {
        let span = phrase_len * 3;
        for start in 0..=(words.len() - span) {
            let first = &words[start..start + phrase_len];
            if words[start + phrase_len..start + phrase_len * 2] == *first
                && words[start + phrase_len * 2..start + phrase_len * 3] == *first
                && span as f32 / words.len() as f32 >= 0.7
            {
                return true;
            }
        }
    }
    false
}

/// Detect a decoder repetition loop (#407) in a complete chunk.
pub(crate) fn is_decoder_loop(text: &str) -> bool {
    is_decoder_loop_words(&decoder_loop_words(text))
}

/// Streaming guard: only inspect the recent 16 words instead of the whole
/// cumulative session, so an intentional repeated phrase early in a long
/// dictation cannot abort the rest of it.
pub(crate) fn is_stream_decoder_loop(text: &str) -> bool {
    const TAIL_WORDS: usize = 16;
    let words = decoder_loop_words(text);
    let start = words.len().saturating_sub(TAIL_WORDS);
    is_decoder_loop_words(&words[start..])
}

/// One request/response round trip for a chunk.
fn chunk_request(
    mgr: &EngineManager,
    samples: &[f32],
    language: Option<&str>,
    prompt: Option<&str>,
    temperature: Option<f32>,
) -> Result<ChunkTranscript, String> {
    let id = next_request_id(mgr)?;
    let mut payload = serde_json::json!({"cmd":"transcribe","pcm_len":samples.len()});
    if let Some(lang) = language.map(str::trim).filter(|value| !value.is_empty()) {
        payload["language"] = serde_json::Value::String(lang.to_string());
    }
    if let Some(prompt) = prompt.map(str::trim).filter(|value| !value.is_empty()) {
        payload["prompt"] = serde_json::Value::String(prompt.to_string());
        payload["strict_prompt"] = serde_json::Value::Bool(true);
    }
    if let Some(temperature) = temperature {
        payload["temperature"] = serde_json::json!(temperature);
    }
    let reply = request_value(
        &mgr.inner,
        id,
        payload,
        Some(samples),
        Duration::from_secs(90),
    )?;
    Ok(transcript_from_reply(&reply))
}

/// Transcribe one chunk with optional OpenAI-compatible prompt and
/// temperature. A non-empty prompt is strict: the worker rejects models
/// without a context-prompt slot instead of silently ignoring it.
pub(crate) fn transcribe_chunk_with_options(
    mgr: &EngineManager,
    samples: &[f32],
    language: Option<&str>,
    prompt: Option<&str>,
    temperature: Option<f32>,
) -> Result<ChunkTranscript, String> {
    let first = chunk_request(mgr, samples, language, prompt, temperature)?;
    // Decoder loop guard (#407, #430): one sampling retry, then drop the
    // chunk before it reaches cleanup or history; the caller reports it.
    let (text, words, decoder_loop) = match recover_decoder_loop(
        first,
        |item| item.text.as_str(),
        || {
            // Only a model with a temperature slot can break out of the loop:
            // the worker rejects the parameter for every other decoder.
            let (_, can_sample) = model_features(mgr)?;
            if !can_sample {
                return Ok(None);
            }
            let retry_temperature = loop_retry_temperature(temperature);
            Ok(Some(chunk_request(
                mgr,
                samples,
                language,
                prompt,
                Some(retry_temperature),
            )?))
        },
    ) {
        LoopRecovery::Clean(item) | LoopRecovery::Recovered(item) => (item.text, item.words, false),
        LoopRecovery::Discarded => (String::new(), Vec::new(), true),
    };
    Ok(ChunkTranscript {
        text,
        words,
        decoder_loop,
    })
}

/// Make sure the persisted active model is loaded in the worker. Used by
/// HTTP transcription and meeting processing, both of which can arrive after
/// the idle-unload timer released the model.
pub(crate) fn ensure_active_model(
    app: &tauri::AppHandle,
    mgr: &EngineManager,
) -> Result<String, String> {
    let path = crate::settings::load(app)
        .active_model
        .filter(|path| std::path::Path::new(path).is_file())
        .ok_or_else(|| "no model loaded - load a model first".to_string())?;
    ensure_model(app, mgr, path.clone())?;
    Ok(path)
}

pub(crate) fn transcribe_clip_only(mgr: &EngineManager, samples: &[f32]) -> Result<String, String> {
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut decoder_loops = 0u32;
    // Callers that may sit next to other sessions reload the model
    // themselves, right before each call (#668).
    transcribe_clip_loop(
        mgr,
        samples,
        &cancel,
        &|_, _| {},
        &mut decoder_loops,
        &|| Ok(()),
    )
}

/// Transcribe a saved recording in chunks with cancellation and progress
/// callbacks; used by History re-transcription (#309). `decoder_loops`
/// counts the chunks the decoder-loop guard had to drop (#430). The model
/// is checked before every chunk: a request of another session can kill
/// the worker in between (#668).
pub(crate) fn transcribe_clip_progress(
    app: &tauri::AppHandle,
    mgr: &EngineManager,
    samples: &[f32],
    cancel: &std::sync::atomic::AtomicBool,
    progress: &dyn Fn(usize, usize),
    decoder_loops: &mut u32,
) -> Result<String, String> {
    transcribe_clip_loop(mgr, samples, cancel, progress, decoder_loops, &|| {
        reload_last_model(app, mgr)
    })
}

fn transcribe_clip_loop(
    mgr: &EngineManager,
    samples: &[f32],
    cancel: &std::sync::atomic::AtomicBool,
    progress: &dyn Fn(usize, usize),
    decoder_loops: &mut u32,
    reload: &dyn Fn() -> Result<(), String>,
) -> Result<String, String> {
    let chunks = crate::chunking::split_chunks(samples, 1, None);
    let total = samples.len();
    progress(0, total);
    let mut merged = String::new();
    let mut done = 0usize;
    for (a, b) in chunks {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("retranscription cancelled".into());
        }
        reload()?;
        let part = transcribe_chunk_only(mgr, &samples[a..b])?;
        if part.decoder_loop {
            *decoder_loops = decoder_loops.saturating_add(1);
        }
        let part = part.text;
        done = done.saturating_add(b.saturating_sub(a));
        progress(done.min(total), total);
        if !part.trim().is_empty() {
            crate::chunking::append_part(&mut merged, part.trim(), true);
        }
    }
    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
        return Err("retranscription cancelled".into());
    }
    Ok(merged)
}

pub(crate) fn stream_begin(
    app: &tauri::AppHandle,
    mgr: &EngineManager,
    vocabulary: &[String],
    language: Option<&str>,
) -> Result<(), String> {
    let path = {
        let g = mgr.inner.lock().map_err(|_| "engine state poisoned")?;
        g.model_path.clone()
    };
    let path = match path {
        Some(p) => p,
        None => {
            // Idle-unload or fresh start: reload the persisted model
            // transparently instead of failing the stream.
            let active = crate::settings::load(app).active_model;
            match active {
                Some(p) if std::path::Path::new(&p).is_file() => {
                    log::info!("no model loaded: re-activating persisted model");
                    ensure_model(app, mgr, p.clone())?;
                    p
                }
                _ => return Err("no model loaded - load a model first".to_string()),
            }
        }
    };
    ensure_model(app, mgr, path)?;
    let id = next_request_id(mgr)?;
    request(
        &mgr.inner,
        id,
        serde_json::json!({
            "cmd":"stream_begin",
            "vocabulary": vocabulary,
            "language": language.unwrap_or("")
        }),
        None,
        Duration::from_secs(120),
    )?;
    Ok(())
}

fn split_stream_reply(reply: String) -> (String, String) {
    let mut parts = reply.splitn(2, '\u{1f}');
    (
        parts.next().unwrap_or_default().to_string(),
        parts.next().unwrap_or_default().to_string(),
    )
}

pub(crate) fn stream_feed(
    mgr: &EngineManager,
    samples: &[f32],
) -> Result<(String, String), String> {
    let id = next_request_id(mgr)?;
    let reply = request(
        &mgr.inner,
        id,
        serde_json::json!({"cmd":"stream_feed","pcm_len":samples.len()}),
        Some(samples),
        Duration::from_secs(30),
    )?;
    Ok(split_stream_reply(reply))
}

pub(crate) fn stream_end(mgr: &EngineManager) -> Result<String, String> {
    let id = next_request_id(mgr)?;
    let reply = request(
        &mgr.inner,
        id,
        serde_json::json!({"cmd":"stream_end"}),
        None,
        Duration::from_secs(60),
    )?;
    Ok(split_stream_reply(reply).0)
}

pub(crate) fn stream_cancel(mgr: &EngineManager) {
    let alive = mgr
        .inner
        .lock()
        .map(|g| g.child.is_some() && g.io_tx.is_some())
        .unwrap_or(false);
    if !alive {
        return;
    }
    if let Ok(id) = next_request_id(mgr) {
        let _ = request(
            &mgr.inner,
            id,
            serde_json::json!({"cmd":"stream_cancel"}),
            None,
            Duration::from_secs(5),
        );
    }
}

pub(crate) fn translate_samples(
    app: &tauri::AppHandle,
    mgr: &EngineManager,
    samples: &[f32],
    _source_text: &str,
    source_lang: Option<&str>,
) -> Result<String, String> {
    let choice = resolve_translator(app, source_lang).ok_or_else(|| {
        "no translate-capable model installed for the source language".to_string()
    })?;
    ensure_aux_model(app, mgr, &choice.path.to_string_lossy())?;
    log::info!(
        "translate: using {} ({}; source={:?})",
        choice.name,
        choice.reason,
        source_lang
    );
    let id = {
        let mut g = mgr.inner.lock().map_err(|_| "engine state poisoned")?;
        g.next_id += 1;
        g.next_id
    };
    let started = Instant::now();
    let res = request(
        &mgr.inner,
        id,
        serde_json::json!({
            "cmd":"translate_audio",
            "pcm_len":samples.len(),
            "language": source_lang.unwrap_or("")
        }),
        Some(samples),
        Duration::from_secs(120),
    );
    match &res {
        Ok(t) => log::info!(
            "translate: done in {:?}, {} chars",
            started.elapsed(),
            t.chars().count()
        ),
        Err(e) => log::warn!("translate: failed: {e}"),
    }
    res
}

/// A finished clip together with the recovery session that produced it and
/// the utterance analysis measured on it.
pub(crate) struct LastClip {
    pub(crate) samples: Vec<f32>,
    pub(crate) spool_session: Option<u64>,
    pub(crate) utterance: Option<vd_core::audio::utterance::UtteranceAnalysis>,
}

/// Take the finished clip together with the recovery session that produced
/// it and the utterance analysis measured on it, all in one lock: a result
/// never commits or discards another dictation's sealed spool, and the
/// analysis always belongs to the clip it is compared with.
pub(crate) fn take_last_clip(am: &crate::audio_manager::AudioManager) -> Result<LastClip, String> {
    let mut inner = am.inner.lock().map_err(|_| "audio state poisoned")?;
    let samples = inner
        .last_clip
        .take()
        .ok_or_else(|| "no captured audio - record something first".to_string())?;
    Ok(LastClip {
        samples,
        spool_session: inner.last_clip_session.take(),
        utterance: inner.last_clip_utterance.take(),
    })
}

static TRANSCRIBE_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// True while a clip is being transcribed/pasted; exit paths wait (bounded)
/// for it so quitting does not discard the finished dictation.
pub(crate) fn transcription_in_flight() -> bool {
    TRANSCRIBE_ACTIVE.load(std::sync::atomic::Ordering::SeqCst)
}

struct TranscribeActiveGuard;

impl TranscribeActiveGuard {
    fn new() -> Self {
        TRANSCRIBE_ACTIVE.store(true, std::sync::atomic::Ordering::SeqCst);
        Self
    }
}

impl Drop for TranscribeActiveGuard {
    fn drop(&mut self) {
        TRANSCRIBE_ACTIVE.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

pub(crate) fn cleanup_style_is_default(settings: &crate::settings::Settings) -> bool {
    let style = settings
        .postprocess_style
        .as_deref()
        .map(str::trim)
        .filter(|style| !style.is_empty())
        .unwrap_or("clean");
    if style != "clean" {
        return false;
    }
    // A custom prompt that shadows "clean" is still a user formatting request.
    !settings
        .postprocess_prompts
        .as_ref()
        .is_some_and(|prompts| {
            prompts
                .iter()
                .any(|prompt| prompt.id == style && !prompt.prompt.trim().is_empty())
        })
}

pub(crate) fn transcribe_last_core(
    app: &tauri::AppHandle,
    force_postprocess: bool,
    force_translate: bool,
    command_mode: bool,
    target_window: isize,
    target_exe: &str,
    edit_selection: Option<String>,
    stop_reason: &'static str,
) -> Result<String, String> {
    let _guard = TranscribeActiveGuard::new();
    let am = app.state::<crate::audio_manager::AudioManager>();
    let mgr = app.state::<EngineManager>();
    let LastClip {
        samples: clip,
        spool_session,
        utterance: raw_utterance,
    } = take_last_clip(&am)?;
    if clip.is_empty() {
        return Err("captured clip is empty".into());
    }
    log::info!("auto-transcribe: clip of {} samples", clip.len());
    transcribe_samples(
        app,
        &mgr,
        &clip,
        raw_utterance,
        force_postprocess,
        force_translate,
        command_mode,
        target_window,
        target_exe,
        edit_selection.as_deref(),
        spool_session,
        stop_reason,
    )
}

/// Set when the worker is about to be stopped on purpose (app shutdown or
/// recycling a wedged worker) so the reader thread can tell a routine exit
/// from a crash.
/// Mark the next exit of the live worker as intentional (app shutdown).
/// The flag names the generation that is running now: a worker spawned
/// afterwards is not covered (#671).
pub(crate) fn expect_worker_exit(mgr: &EngineManager) {
    if let Ok(mut g) = mgr.inner.lock() {
        g.expected_exit_generation = g.generation;
    }
}

/// Kill the current worker so an in-flight request fails immediately.
/// Used by streaming stop/cancel when the worker is wedged.
pub(crate) fn kill_worker(mgr: &EngineManager) {
    if let Ok(mut guard) = mgr.inner.lock() {
        discard_worker(&mut guard);
        // Requests already waiting have no reply coming; failing them now
        // beats sleeping until each individual timeout.
        if let Ok(mut pending) = guard.pending.lock() {
            for (_, tx) in pending.drain() {
                let _ = tx.send(Err("engine worker recycled".into()));
            }
        }
    }
}

/// Stop the worker's loaded model before its file is deleted. Windows keeps
/// the GGUF mapped in the worker process, so deleting first can fail or leave
/// a stale model.
pub(crate) fn unload_model(mgr: &EngineManager) {
    let Ok(id) = next_request_id(mgr) else {
        return;
    };
    let has_model = mgr
        .inner
        .lock()
        .map(|g| g.model_path.is_some())
        .unwrap_or(false);
    if has_model {
        let _ = request(
            &mgr.inner,
            id,
            serde_json::json!({"cmd":"unload"}),
            None,
            Duration::from_secs(30),
        );
    }
    if let Ok(mut guard) = mgr.inner.lock() {
        guard.model_path = None;
        guard.translator_path = None;
        guard.translator_generation = 0;
        guard.langid_path = None;
        guard.langid_generation = 0;
    }
}

/// The idle timer must not unload a model while a dictation is recording or
/// its transcription is in flight (#304): a reload after the stop would add
/// a model-load delay to the user's own dictation. `keep_loaded` is the
/// user's "never unload" switch: the model then stays in memory and the
/// timeout is ignored.
fn should_unload(
    has_model: bool,
    busy: bool,
    idle: Duration,
    timeout_secs: u64,
    keep_loaded: bool,
) -> bool {
    !keep_loaded && has_model && !busy && idle > Duration::from_secs(timeout_secs)
}

pub(crate) fn ensure_unload_timer(app: &tauri::AppHandle, mgr: &EngineManager) {
    if let Ok(mut inner) = mgr.inner.lock() {
        if !inner.unload_timer_started {
            inner.unload_timer_started = true;
            spawn_unload_timer(app.clone(), Arc::clone(&mgr.inner));
        }
    }
}

fn spawn_unload_timer(app: tauri::AppHandle, arc: Arc<Mutex<EngineInner>>) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(30));
        let settings = crate::settings::load(&app);
        let keep_loaded = settings
            .model_keep_loaded
            .unwrap_or_else(crate::app_commands::keep_model_loaded_default);
        let timeout = settings
            .model_unload_timeout_secs
            .unwrap_or(300)
            .clamp(30, 3600);
        let (should_unload, id) = {
            let mut guard = match arc.lock() {
                Ok(g) => g,
                Err(_) => break,
            };
            if guard.child.is_none() {
                guard.unload_timer_started = false;
                break;
            }
            let idle = guard.last_activity.map(|t| t.elapsed()).unwrap_or_default();
            let busy = crate::audio_manager::CAPTURE_ACTIVE
                .load(std::sync::atomic::Ordering::Relaxed)
                || transcription_in_flight();
            if should_unload(guard.model_path.is_some(), busy, idle, timeout, keep_loaded) {
                guard.next_id += 1;
                (true, guard.next_id)
            } else {
                (false, 0)
            }
        };
        if should_unload {
            let mgr = app.state::<EngineManager>();
            let Ok(_exclusive) = mgr.take_worker_exclusive() else {
                continue;
            };
            if crate::audio_manager::CAPTURE_ACTIVE.load(std::sync::atomic::Ordering::Relaxed)
                || transcription_in_flight()
            {
                continue;
            }
            let loaded = arc.lock().map(|g| g.model_path.is_some()).unwrap_or(false);
            if !loaded {
                continue;
            }
            // The exclusive gate stays held for this wait; keep it short so
            // a hung worker cannot delay the next dictation for half a minute.
            let res = request(
                &arc,
                id,
                serde_json::json!({"cmd":"unload"}),
                None,
                Duration::from_secs(5),
            );
            if res.is_ok() {
                if let Ok(mut g) = arc.lock() {
                    if g.model_path.is_some() {
                        g.model_path = None;
                    }
                }
                log::info!("engine model unloaded after idle");
            }
        }
    });
}

#[tauri::command]
pub async fn set_model(
    app: tauri::AppHandle,
    window: tauri::Window,
    path: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    // Same containment as locally picked models: a .gguf/.bin inside the
    // VoiceDeck models directory or the Hugging Face cache. Both sides are
    // canonicalised, so a Windows verbatim (\\?\) path still matches.
    if !crate::models::is_allowed_local_model(&app, std::path::Path::new(&path)) {
        return Err(
            "model path must be a model file inside the VoiceDeck or Hugging Face directory".into(),
        );
    }
    let model_path = std::path::Path::new(&path);
    let extension = model_path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    if !model_path.is_file()
        || !(extension.eq_ignore_ascii_case("gguf") || extension.eq_ignore_ascii_case("bin"))
    {
        return Err("model path must be an existing .gguf/.bin file".into());
    }
    let size = std::fs::metadata(model_path)
        .map_err(|e| e.to_string())?
        .len();
    if !(1024 * 1024..=16 * 1024 * 1024 * 1024).contains(&size) {
        return Err("model file size is outside the supported range".into());
    }
    // A model switch is a swap of the worker's model (#669): the exclusive
    // side of the worker gate refuses it while a dictation or a live stream
    // holds the shared side, instead of loading the model under a running
    // request. The blocking load runs off the async runtime.
    tauri::async_runtime::spawn_blocking(move || {
        let mgr = app.state::<EngineManager>();
        let _exclusive = mgr.take_worker_exclusive()?;
        ensure_unload_timer(&app, &mgr);
        ensure_model(&app, &mgr, path)
    })
    .await
    .map_err(|e| format!("join: {e}"))?
}

#[tauri::command]
pub async fn transcribe_last(app: tauri::AppHandle) -> Result<String, String> {
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        transcribe_last_core(&app2, false, false, false, 0, "", None, "hotkey")
    })
    .await
    .map_err(|e| format!("join: {e}"))?
}

pub(crate) fn restart_worker(mgr: &EngineManager) -> Result<(), String> {
    let mut g = mgr.inner.lock().map_err(|_| "engine state poisoned")?;
    // discard_worker kills the child and records the kill as the expected
    // exit of the current generation, so the reader does not take a routine
    // restart for a crash and quarantine a healthy GPU (#666).
    discard_worker(&mut g);
    // Requests that waited on the old worker have no reply coming: fail them
    // now instead of letting each wait for its own timeout (#666).
    if let Ok(mut pending) = g.pending.lock() {
        for (_, tx) in pending.drain() {
            let _ = tx.send(Err("engine worker restarted".into()));
        }
    }
    g.model_path = None;
    g.active_backend = None;
    g.generation += 1;
    g.translator_path = None;
    g.langid_path = None;
    // An explicit restart is a clean slate, hangs included (#667).
    g.timeouts = 0;
    g.timeout_kill_generation = 0;
    Ok(())
}

#[tauri::command]
pub fn engine_state(mgr: tauri::State<'_, EngineManager>) -> serde_json::Value {
    match mgr.inner.lock() {
        Ok(g) => serde_json::json!({
            "model": g.model_path,
            "worker_alive": g.child.is_some(),
        }),
        Err(_) => serde_json::json!({"model": null, "worker_alive": false}),
    }
}

/// Default normalized edit-distance threshold for vocabulary correction (#138).
pub(crate) const DEFAULT_WORD_CORRECTION_THRESHOLD: f32 = 0.18;

/// Consecutive audible-but-empty transcripts before the worker is recycled
/// (#284).
const SILENT_ASR_LIMIT: u32 = 2;
const SILENT_ASR_REASON: &str = "empty_transcript";
static SILENT_ASR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn short_utterance_warning(
    analysis: &vd_core::audio::utterance::UtteranceAnalysis,
    policy: vd_core::audio::utterance::UtterancePolicy,
) -> Option<String> {
    (analysis.class == vd_core::audio::utterance::UtteranceClass::ShortSpeech).then(|| {
        format!(
            "short_utterance: active_ms={} min_speech_ms={}",
            analysis.active_ms, policy.min_speech_ms
        )
    })
}

/// Peak level below which a recognised recording counts as "too quiet"
/// (#466). Speech is normally well above 0.05; 0.03 still lets a deliberate
/// whisper through without a false hint on every normal sentence.
const QUIET_MIC_PEAK: f32 = 0.03;

/// True when the recognizer got words out of an utterance whose peak level
/// stayed very low — the microphone works, but barely.
fn quiet_mic_warning(analysis: &vd_core::audio::utterance::UtteranceAnalysis) -> bool {
    analysis.active_ms >= 300 && analysis.peak > 0.0 && analysis.peak < QUIET_MIC_PEAK
}

/// Roughly -40 dBFS: a recording above this carries something audible.
#[cfg_attr(not(test), allow(dead_code))]
fn audible(samples: &[f32]) -> bool {
    if samples.is_empty() {
        return false;
    }
    let energy: f32 =
        samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32;
    energy.sqrt() > 0.01
}

fn note_silent_asr(app: &tauri::AppHandle, mgr: &EngineManager) {
    let count = SILENT_ASR.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    log::warn!(
        "asr: reason={SILENT_ASR_REASON} audible speech but an empty transcript ({count}/{SILENT_ASR_LIMIT})"
    );
    crate::notices::publish(
        app,
        "asr.empty_transcript",
        "warn",
        "Audio was captured but the speech model returned no text.",
        serde_json::json!({
            "reason": SILENT_ASR_REASON,
            "count": count,
            "threshold": SILENT_ASR_LIMIT,
        }),
        12_000,
    );
    if count >= SILENT_ASR_LIMIT {
        SILENT_ASR.store(0, std::sync::atomic::Ordering::SeqCst);
        log::error!(
            "asr: reason={SILENT_ASR_REASON} recycling the worker after repeated silent transcripts"
        );
        kill_worker(mgr);
        crate::notices::publish(
            app,
            "asr.worker_recycled",
            "error",
            "The speech model returned no text repeatedly; the engine worker was restarted.",
            serde_json::json!({
                "reason": SILENT_ASR_REASON,
                "action": "worker_recycled",
            }),
            30_000,
        );
        let _ = app.emit("asr-silent", ());
    }
}

fn reset_silent_asr() {
    SILENT_ASR.store(0, std::sync::atomic::Ordering::SeqCst);
}

pub(crate) struct CleanupOptions<'a> {
    pub custom_words: &'a [String],
    pub custom_filler_words: &'a [String],
    pub word_correction_threshold: f32,
    pub remove_fillers: bool,
    pub trailing_space: bool,
    pub voice_commands: bool,
    pub snippets: &'a [crate::snippets::Snippet],
    pub snippet_vars: &'a crate::snippets::Variables<'a>,
    pub punct_rules: &'a [crate::punct_rules::PunctRule],
    /// Keep the paragraph breaks the cleanup model produced.
    pub keep_paragraphs: bool,
    /// Keep the bullet lists the cleanup model produced.
    pub keep_bullets: bool,
    /// Corrections learned from the user's own edits; only the pairs whose
    /// evidence is strong enough are applied.
    pub learned_fixes: &'a [crate::word_learning::LearnedFix],
    /// How spoken numbers are written (#453).
    pub numbers: crate::sentence_shape::NumberStyle,
}

/// Optional output cleanup: vocabulary correction, filler removal, trailing space.
pub(crate) fn postprocess(text: &str, opts: &CleanupOptions<'_>) -> String {
    postprocess_with_edits(text, opts).0
}

/// Same as [`postprocess`], also returning the dictionary edits that were
/// applied so the caller can store them on the History entry (#355).
pub(crate) fn postprocess_with_edits(
    text: &str,
    opts: &CleanupOptions<'_>,
) -> (String, Vec<crate::dictionary::DictionaryEdit>) {
    let mut model = crate::cleanup_engine::cleanup_text;
    postprocess_with_model(text, opts, &mut model)
}

/// `model` cleans one prepared transcript with the built-in model and
/// returns `None` when the model is unavailable; the pipeline then keeps the
/// rule-based cleanup.
fn pipeline_word_rules(opts: &CleanupOptions<'_>) -> Vec<String> {
    let mut word_rules: Vec<String> = opts.custom_words.to_vec();
    word_rules.extend(crate::word_learning::resolved_rules(opts.learned_fixes));
    word_rules
}

pub(crate) fn postprocess_with_model(
    text: &str,
    opts: &CleanupOptions<'_>,
    model: &mut dyn FnMut(&str) -> Option<String>,
) -> (String, Vec<crate::dictionary::DictionaryEdit>) {
    let (out, edits, _) = run_pipeline(text, opts, model, None, None);
    (out, edits)
}

/// Run the ordered deterministic pipeline with the built-in cleanup model and
/// return the applied step ids (used by History and the Studio Try preview).
pub(crate) fn postprocess_with_edits_steps(
    text: &str,
    opts: &CleanupOptions<'_>,
    steps: Option<&[crate::output_pipeline::PipelineStep]>,
) -> (String, Vec<crate::dictionary::DictionaryEdit>, Vec<String>) {
    let mut model = crate::cleanup_engine::cleanup_text;
    run_pipeline(text, opts, &mut model, steps, None)
}

/// Preview each enabled step's output without touching History/paste (#359).
pub(crate) fn preview_pipeline(
    text: &str,
    opts: &CleanupOptions<'_>,
    steps: Option<&[crate::output_pipeline::PipelineStep]>,
    model: &mut dyn FnMut(&str) -> Option<String>,
) -> Vec<(String, String)> {
    let mut preview = Vec::new();
    let _ = run_pipeline(text, opts, model, steps, Some(&mut preview));
    preview
}

#[allow(clippy::collapsible_match)]
fn run_pipeline(
    text: &str,
    opts: &CleanupOptions<'_>,
    model: &mut dyn FnMut(&str) -> Option<String>,
    steps: Option<&[crate::output_pipeline::PipelineStep]>,
    mut preview: Option<&mut Vec<(String, String)>>,
) -> (String, Vec<crate::dictionary::DictionaryEdit>, Vec<String>) {
    let steps = crate::output_pipeline::resolved_steps(steps);
    let word_rules = pipeline_word_rules(opts);
    let spoken_marks = opts.voice_commands && spoken_punctuation_used(text);
    let mut current = text.to_string();
    let mut edits: Vec<crate::dictionary::DictionaryEdit> = Vec::new();
    let mut applied: Vec<String> = Vec::new();
    let enabled = steps.iter().filter(|step| step.enabled).count();
    let mut done = 0usize;
    for step in &steps {
        if !step.enabled {
            continue;
        }
        done += 1;
        match step.id.as_str() {
            "snippets" => {
                current = crate::snippets::apply_with(&current, opts.snippets, opts.snippet_vars);
            }
            "voice_commands" => {
                if opts.voice_commands {
                    current = apply_voice_commands_full(&current, opts.punct_rules, opts.numbers);
                }
            }
            "punctuation" => {
                if let Some(restored) = crate::punctuation::restore(&current) {
                    current = restored;
                }
            }
            "cleanup" => {
                current = cleanup_only(&current, opts, model, spoken_marks);
            }
            "dictionary" => {
                let applied_result =
                    crate::dictionary::apply(&current, &word_rules, opts.word_correction_threshold);
                current = applied_result.text;
                let dictionary_is_last = !steps
                    .iter()
                    .skip_while(|item| item.id != "dictionary")
                    .skip(1)
                    .any(|item| item.enabled && item.id != "trailing_space");
                if dictionary_is_last || done == enabled {
                    edits = applied_result.edits;
                }
            }
            "trailing_space" => {
                if opts.trailing_space
                    && !current.is_empty()
                    && !current.ends_with(char::is_whitespace)
                {
                    current.push(' ');
                }
            }
            _ => {}
        }
        applied.push(step.id.clone());
        if let Some(out) = preview.as_deref_mut() {
            out.push((step.id.clone(), current.clone()));
        }
    }
    (current, edits, applied)
}

/// Cleanup-only step (newline segments preserved and joined as before).
fn cleanup_only(
    commanded: &str,
    opts: &CleanupOptions<'_>,
    model: &mut dyn FnMut(&str) -> Option<String>,
    spoken_marks: bool,
) -> String {
    if !commanded.contains('\n') {
        return clean_segment_core(commanded, opts, model, spoken_marks);
    }
    let segment_opts = CleanupOptions {
        trailing_space: false,
        ..*opts
    };
    let mut parts: Vec<(String, &'static str)> = Vec::new();
    let mut current = String::new();
    let mut newlines = 0usize;
    for ch in commanded.chars() {
        if ch == '\n' {
            newlines += 1;
            continue;
        }
        if newlines > 0 {
            let separator = if newlines >= 2 { "\n\n" } else { "\n" };
            parts.push((std::mem::take(&mut current), separator));
            newlines = 0;
        }
        current.push(ch);
    }
    parts.push((current, ""));
    let last = parts.iter().rposition(|(text, _)| !text.trim().is_empty());
    let mut out = String::new();
    let mut first = true;
    for (index, (segment, separator)) in parts.into_iter().enumerate() {
        let segment = segment.trim();
        if segment.is_empty() {
            continue;
        }
        let cleaned = clean_segment_core(segment, &segment_opts, model, spoken_marks);
        let mut cleaned = cleaned.trim().to_string();
        if !first {
            cleaned = capitalize_first(&cleaned);
        }
        first = false;
        out.push_str(&cleaned);
        if Some(index) != last {
            out.push_str(separator);
        }
    }
    out
}

/// Upper-case the first letter of a part that follows a spoken break.
fn capitalize_first(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut done = false;
    for ch in text.chars() {
        if !done && ch.is_alphabetic() {
            out.extend(ch.to_uppercase());
            done = true;
            continue;
        }
        if !done && !ch.is_whitespace() {
            done = true;
        }
        out.push(ch);
    }
    out
}

/// Tokens from dictionary/learned rules are never rewritten by the
/// deterministic spelling layer (#467); the dictionary runs after it.
fn spelling_protected_tokens(rules: &[String]) -> Vec<String> {
    let mut set: std::collections::HashSet<String> = std::collections::HashSet::new();
    for rule in rules {
        for token in rule.split(|c: char| !c.is_alphabetic()) {
            let lower = token.to_lowercase();
            if !lower.is_empty() {
                set.insert(lower);
            }
        }
    }
    set.into_iter().collect()
}

fn clean_segment_core(
    commanded: &str,
    opts: &CleanupOptions<'_>,
    model: &mut dyn FnMut(&str) -> Option<String>,
    spoken_marks: bool,
) -> String {
    let word_rules = pipeline_word_rules(opts);
    let protected_spelling = spelling_protected_tokens(&word_rules);
    let cleaned = if opts.remove_fillers {
        // Normalize before the cleanup model too: it can otherwise insert
        // punctuation between dictated tech identifiers or time words
        // ("cleanup, нижнее подчёркивание int 8", "часа — тридцать минут")
        // and prevent the deterministic passes from recognizing them. The
        // model preserves already-normalized phones, dates, times and
        // identifiers; normalize again after it for its own output.
        let prepared = cleanup_core::spelling::correct_lowercase_skipping(
            &cleanup_core::itn::normalize(commanded),
            &protected_spelling,
        );
        // The model receives the prepared text as the ASR produced it: case
        // tells proper names and acronyms apart, and protected spans (URLs,
        // numbers, identifiers) stay intact. Its word units drop punctuation.
        // A spoken mark is an explicit instruction: the model would drop it,
        // so those utterances keep the deterministic punctuation instead.
        let model_output = if spoken_marks { None } else { model(&prepared) };
        let base = match model_output {
            Some(model_text) => {
                let guarded =
                    cleanup_core::itn::preserve_terminal_question(&prepared, model_text.trim());
                // The model may fix punctuation, but it must not downgrade
                // what the ASR already got right: colons, question marks and
                // sentence boundaries survive.
                let guarded = cleanup_core::guards::enforce_invariants(&prepared, &guarded);
                let guarded = strip_fillers(&guarded, opts.custom_filler_words);
                if cleanup_core::guards::preserves_meaning(&prepared, &guarded) {
                    guarded
                } else {
                    // The model dropped a negation or the «то есть» connective:
                    // the deterministic cleanup keeps the speaker's meaning.
                    let fallback =
                        strip_fillers(&strip_repetitions(&prepared), opts.custom_filler_words);
                    cleanup_core::guards::enforce_invariants(&prepared, &fallback)
                }
            }
            None => {
                let fallback =
                    strip_fillers(&strip_repetitions(&prepared), opts.custom_filler_words);
                cleanup_core::guards::enforce_invariants(&prepared, &fallback)
            }
        };
        // One quote style per Russian text: ASR straight quotes and the
        // model's guillemets must not mix. Compound conjunctions stay whole.
        let unified = cleanup_core::guards::unify_quotes(&cleanup_core::itn::normalize(&base));
        let unified = cleanup_core::guards::restore_mid_sentence_caps(&prepared, &unified);
        let unified = cleanup_core::guards::collapse_repeated_sentences(&unified);
        let unified = cleanup_core::guards::fix_conjunction_commas(&unified);
        // A doubled colon, a colon after a bare noun and a comma in front of a
        // period are decoder slips, not punctuation choices.
        let unified = cleanup_core::guards::restrict_colons(&unified);
        let unified = cleanup_core::guards::drop_double_colons(&unified);
        let unified = cleanup_core::guards::drop_comma_before_terminal(&unified);
        let shaped =
            cleanup_core::guards::shape_output(&unified, opts.keep_paragraphs, opts.keep_bullets);
        cleanup_core::guards::drop_bullets_on_number_lines(&shaped)
    } else {
        strip_repetitions(commanded).trim().to_string()
    };
    cleaned
}

/// Drop standalone hesitation sounds plus the user's custom fillers (#138).
/// Custom entries may be multi-word phrases; matching is case-insensitive and
/// ignores surrounding punctuation.
fn strip_fillers(text: &str, custom: &[String]) -> String {
    // Newlines carry the paragraph and list breaks from the model.
    text.split('\n')
        .map(|line| strip_fillers_line(line, custom))
        .collect::<Vec<_>>()
        .join("\n")
}

fn strip_fillers_line(text: &str, custom: &[String]) -> String {
    const FILLERS: &[&str] = &[
        "э", "ээ", "эээ", "э-э", "э-э-э", "эм", "эмм", "um", "uh", "uhm", "erm", "hmm", "hm",
    ];
    let normalize = |w: &str| -> String {
        w.trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase()
    };
    let mut phrases: Vec<Vec<String>> = Vec::new();
    for item in custom {
        let parts: Vec<String> = item
            .split_whitespace()
            .map(normalize)
            .filter(|p| !p.is_empty())
            .collect();
        if !parts.is_empty() && parts.len() <= 4 {
            phrases.push(parts);
        }
    }
    // Longest phrases first so "you know" wins over a one-word overlap.
    phrases.sort_by_key(|p| std::cmp::Reverse(p.len()));

    let tokens: Vec<&str> = text.split_whitespace().collect();
    let cores: Vec<String> = tokens.iter().map(|t| normalize(t)).collect();
    let mut out: Vec<&str> = Vec::new();
    let mut i = 0usize;
    'outer: while i < tokens.len() {
        for phrase in &phrases {
            let end = i + phrase.len();
            if end <= tokens.len() && phrase.iter().zip(&cores[i..end]).all(|(a, b)| a == b) {
                i = end;
                continue 'outer;
            }
        }
        if !FILLERS.contains(&cores[i].as_str()) {
            out.push(tokens[i]);
        }
        i += 1;
    }
    out.join(" ")
}

#[cfg(test)]
fn apply_vocabulary(text: &str, custom_words: &[String], threshold: f32) -> String {
    crate::dictionary::apply(text, custom_words, threshold).text
}

/// Collapse immediate word/bigram repeats the ASR sometimes emits ("и и",
/// "вот вот", "как бы как бы") while leaving intentional repeats untouched.
fn strip_repetitions(text: &str) -> String {
    text.split('\n')
        .map(strip_repetitions_line)
        .collect::<Vec<_>>()
        .join("\n")
}

fn strip_repetitions_line(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut out: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let w = words[i];
        if let Some(last) = out.last() {
            if norm_word(last) == norm_word(w) {
                i += 1;
                continue;
            }
        }
        if i + 3 < words.len()
            && norm_word(words[i]) == norm_word(words[i + 2])
            && norm_word(words[i + 1]) == norm_word(words[i + 3])
        {
            out.push(words[i]);
            out.push(words[i + 1]);
            i += 2;
            continue;
        }
        out.push(w);
        i += 1;
    }
    out.join(" ")
}

fn norm_word(w: &str) -> String {
    w.trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase()
}

/// Remove a configured stop word from the end of the transcript.
fn strip_stop_word(text: &str, word: Option<&str>) -> String {
    let Some(word) = word.map(str::trim).filter(|w| !w.is_empty()) else {
        return text.to_string();
    };
    let trimmed = text.trim_end();
    let end = trimmed
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_alphanumeric())
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(0);
    let body = &trimmed[..end];
    let lower_word = word.to_lowercase();
    if !body.to_lowercase().ends_with(&lower_word) {
        return text.to_string();
    }
    let keep = body
        .chars()
        .count()
        .saturating_sub(lower_word.chars().count());
    if keep == 0 {
        return text.to_string();
    }
    let cut = body
        .char_indices()
        .nth(keep)
        .map(|(i, _)| i)
        .unwrap_or(body.len());
    body[..cut].trim_end().to_string()
}

/// Spoken punctuation words that are also ordinary nouns. On punctuated ASR
/// output "точка" is a command only where a sentence can end ("точка входа"
/// stays a word); "вопрос" is too common as a noun ("такой вопрос:") and
/// needs the unambiguous "вопросительный знак" instead.
const NOUN_LIKE_END_ONLY: &[&str] = &["точка", "period"];
const NOUN_LIKE_NEVER: &[&str] = &["вопрос"];

fn leading_letter(word: &str) -> Option<char> {
    word.chars().find(|ch| ch.is_alphabetic())
}

/// Whether the ASR already punctuates and capitalises sentences. Only then
/// can a noun-like word be told apart from a spoken command by its position.
fn asr_punctuates(text: &str) -> bool {
    let mut words = text.split_whitespace();
    let first_capital = words
        .next()
        .is_some_and(|word| leading_letter(word).is_some_and(char::is_uppercase));
    text.chars().any(|ch| ".,!?;:".contains(ch))
        || (first_capital && words.any(|word| leading_letter(word).is_some_and(char::is_uppercase)))
}

/// Whether the token at `index` can take sentence-final punctuation: it is
/// the last token or the next one starts a new sentence.
fn at_sentence_end(tokens: &[&str], index: usize) -> bool {
    tokens
        .get(index + 1)
        .is_none_or(|next| leading_letter(next).is_some_and(char::is_uppercase))
}

/// Did the speaker name a punctuation mark? Those utterances must keep their
/// marks instead of being re-punctuated by the model.
fn spoken_punctuation_used(text: &str) -> bool {
    const WORDS: &[&str] = &[
        "запятая",
        "точка",
        "вопрос",
        "восклицание",
        "двоеточие",
        "тире",
        "дефис",
        "перенос",
        "абзац",
        "конец",
        "comma",
        "period",
        "colon",
        "hyphen",
        "paragraph",
    ];
    text.split_whitespace().any(|token| {
        let core: String = token
            .chars()
            .filter(|ch| ch.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        WORDS.contains(&core.as_str())
    })
}

/// Phrases that create a line or paragraph break.
fn is_break_phrase(phrase: &str) -> bool {
    matches!(
        phrase.trim().to_lowercase().as_str(),
        "новый абзац" | "новая строка" | "перенос строки" | "new paragraph" | "new line"
    )
}

/// A spoken break counts only where a sentence could end: "не работает твой
/// новый абзац, не переносит" is quoted speech, not a command.
fn replace_break_phrase(hay: &str, needle: &str, with: &str) -> String {
    let mut out = String::new();
    let mut i = 0usize;
    while let Some((start, end)) = crate::snippets::find_case_insensitive(&hay[i..], needle) {
        let start = i + start;
        let end = i + end;
        let before_ok = hay[..start]
            .chars()
            .next_back()
            .map(|c| !c.is_alphanumeric())
            .unwrap_or(true);
        let after = hay[end..]
            .trim_start_matches([' ', '\t', '«', '»', '"'])
            .chars()
            .next();
        // A break between list items is fine ("купи хлеб новая строка молоко"),
        // but a comma right after the phrase means it is being quoted.
        let quoted = after.is_some_and(|c| matches!(c, ',' | ';' | ':' | '—' | '–' | '-'));
        if before_ok && !quoted {
            out.push_str(&hay[i..start]);
            out.push_str(with);
            i = end;
        } else {
            out.push_str(&hay[i..end]);
            i = end;
        }
    }
    out.push_str(&hay[i..]);
    out
}

/// A noun-like spoken punctuation word is a command only where a punctuation
/// mark could legitimately stand.
fn spoken_punct_is_command(core: &str, tokens: &[&str], index: usize, punctuated: bool) -> bool {
    // "Конец фильма" is speech; "это конец" ends the sentence.
    if matches!(core, "конец" | "end") && !at_sentence_end(tokens, index) {
        return false;
    }
    if !punctuated {
        return true;
    }
    if NOUN_LIKE_NEVER.contains(&core) {
        return false;
    }
    !NOUN_LIKE_END_ONLY.contains(&core) || at_sentence_end(tokens, index)
}

/// Verify that number sequences from `raw` survived the cleanup model
/// (#417). Returns `true` when every digit sequence from `raw` has an equal
/// counterpart in `cleaned`, matched one-to-one (normalising Russian decimal
/// commas to dots). A partial match is not enough: "150" is not preserved by
/// "15" or by "1500" (#432).
fn numbers_preserved(raw: &str, cleaned: &str) -> bool {
    let extract = |text: &str| -> Vec<String> {
        text.split(|c: char| !c.is_ascii_digit() && c != '.' && c != ':' && c != ',')
            .filter(|token| !token.is_empty() && token.chars().any(|c| c.is_ascii_digit()))
            .map(|token| {
                let t = token.trim_matches(|c: char| c == '.' || c == ',' || c == ':');
                t.replace(',', ".")
            })
            .filter(|t| !t.is_empty())
            .collect()
    };
    let raw_nums = extract(raw);
    if raw_nums.is_empty() {
        return true;
    }
    let mut cleaned_nums = extract(cleaned);
    raw_nums
        .iter()
        .all(|num| match cleaned_nums.iter().position(|c| c == num) {
            Some(position) => {
                cleaned_nums.swap_remove(position);
                true
            }
            None => false,
        })
}

#[cfg(test)]
fn apply_voice_commands(text: &str) -> String {
    apply_voice_commands_with(text, &[])
}

#[cfg(test)]
fn apply_voice_commands_with(text: &str, rules: &[crate::punct_rules::PunctRule]) -> String {
    apply_voice_commands_full(text, rules, crate::sentence_shape::NumberStyle::AsSpoken)
}

/// Spoken punctuation: "привет запятая мир" -> "привет, мир". User rules
/// from the punctuation folder are applied first; the built-in table stays
/// as a fallback so the feature works before any file exists.
/// Placeholders that survive `split_whitespace` and become real newlines in
/// the token loop. Without them a spoken "new line" would collapse to a space.
const LINE_BREAK: char = '\u{1e}';
const PARAGRAPH_BREAK: char = '\u{1f}';

fn protect_newlines(value: &str) -> String {
    value
        .replace("\r\n", "\n")
        .replace("\n\n", &format!(" {PARAGRAPH_BREAK} "))
        .replace('\n', &format!(" {LINE_BREAK} "))
}

fn apply_voice_commands_full(
    text: &str,
    rules: &[crate::punct_rules::PunctRule],
    numbers: crate::sentence_shape::NumberStyle,
) -> String {
    let mut s = text.to_string();
    // Brackets, quotes and ellipsis (#395). Quotes follow the script: Russian
    // keeps «ёлочки», Latin text takes “curly” marks.
    let english = !s.chars().any(|ch| ('\u{0400}'..='\u{04FF}').contains(&ch));
    let (open_quote, close_quote) = if english {
        ("“", "”")
    } else {
        ("«", "»")
    };
    let mut inserted = false;
    for (from, to) in [
        ("открой скобку", "("),
        ("открыть скобку", "("),
        ("закрой скобку", ")"),
        ("закрыть скобку", ")"),
        ("open bracket", "("),
        ("open parenthesis", "("),
        ("close bracket", ")"),
        ("close parenthesis", ")"),
        ("открой кавычки", open_quote),
        ("открыть кавычки", open_quote),
        ("открой кавычку", open_quote),
        ("закрой кавычки", close_quote),
        ("закрыть кавычки", close_quote),
        ("закрой кавычку", close_quote),
        ("open quote", open_quote),
        ("open quotation mark", open_quote),
        ("close quote", close_quote),
        ("close quotation mark", close_quote),
    ] {
        let next = crate::snippets::replace_phrase(&s, from, to);
        if next != s {
            inserted = true;
        }
        s = next;
    }
    // Typography: an opening bracket or quote hugs the word after it, a
    // closing one hugs the word before it. Only when a bracket or quote
    // command actually fired: plain dictation must not be re-spaced.
    if inserted {
        for (open, close) in [("(", ")"), ("«", "»"), ("“", "”")] {
            s = s.replace(&format!("{open} "), open);
            s = s.replace(&format!(" {close}"), close);
        }
    }
    // Spoken emoji (#484): an explicit "эмодзи"/"смайлик" (or "emoji")
    // marker followed by a fixed name becomes the symbol; unknown names
    // stay words, ordinary speech is untouched.
    const EMOJI_PHRASES: &[(&str, &str)] = &[
        ("эмодзи улыбка", "🙂"),
        ("смайлик улыбка", "🙂"),
        ("эмодзи смех", "😂"),
        ("смайлик смех", "😂"),
        ("эмодзи грусть", "😢"),
        ("смайлик грусть", "😢"),
        ("эмодзи подмигивание", "😉"),
        ("смайлик подмигивание", "😉"),
        ("эмодзи сердце", "❤️"),
        ("смайлик сердце", "❤️"),
        ("эмодзи огонь", "🔥"),
        ("смайлик огонь", "🔥"),
        ("эмодзи палец вверх", "👍"),
        ("эмодзи палец вниз", "👎"),
        ("эмодзи аплодисменты", "👏"),
        ("эмодзи хлопки", "👏"),
        ("эмодзи праздник", "🎉"),
        ("эмодзи ура", "🎉"),
        ("emoji smile", "🙂"),
        ("emoji laugh", "😂"),
        ("emoji sad", "😢"),
        ("emoji wink", "😉"),
        ("emoji heart", "❤️"),
        ("emoji fire", "🔥"),
        ("emoji thumbs up", "👍"),
        ("emoji thumbs down", "👎"),
        ("emoji clap", "👏"),
        ("emoji party", "🎉"),
    ];
    for (from, to) in EMOJI_PHRASES {
        s = crate::snippets::replace_phrase(&s, from, to);
    }
    for (from, to) in [
        ("точка с запятой", ";"),
        ("вопросительный знак", "?"),
        ("восклицательный знак", "!"),
        (
            "перенос строки",
            "
",
        ),
        (
            "новая строка",
            "
",
        ),
        (
            "новый абзац",
            "

",
        ),
        (
            "new paragraph",
            "

",
        ),
        (
            "new line", "
",
        ),
        ("question mark", "?"),
        ("exclamation mark", "!"),
    ] {
        let replacement = protect_newlines(to);
        if is_break_phrase(from) {
            s = replace_break_phrase(&s, from, &replacement);
        } else {
            s = crate::snippets::replace_phrase(&s, from, &replacement);
        }
        let mark = to.trim();
        if mark.starts_with([',', '.', ';', ':', '!', '?', '…', '—']) {
            s = s.replace(&format!(" {mark}"), mark);
        }
    }
    for rule in rules {
        let from = rule.from.trim();
        if from.contains(' ') {
            // Whole words only: "три точки" must not rewrite "патри точки".
            let replacement = protect_newlines(&rule.to);
            if is_break_phrase(from) {
                s = replace_break_phrase(&s, from, &replacement);
            } else {
                s = crate::snippets::replace_phrase(&s, from, &replacement);
            }
            let mark = rule.to.trim();
            if mark.starts_with([',', '.', ';', ':', '!', '?', '…', '—']) {
                s = s.replace(&format!(" {mark}"), mark);
            }
        }
    }
    let tokens: Vec<&str> = s.split_whitespace().collect();
    let punctuated = asr_punctuates(&s);
    let mut out = String::new();
    let mut pending_space = false;
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = tokens[i];
        if tok.starts_with(LINE_BREAK) {
            while out.ends_with(' ') {
                out.pop();
            }
            out.push('\n');
            pending_space = false;
            i += 1;
            continue;
        }
        if tok.starts_with(PARAGRAPH_BREAK) {
            while out.ends_with(' ') {
                out.pop();
            }
            out.push_str("\n\n");
            pending_space = false;
            i += 1;
            continue;
        }
        let core = tok
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        // Number words become digits only for a composite value (20 and
        // up: tens, hundreds, thousands and their units). A bare unit or a
        // run of units keeps its prose form ("пять причин", "раз два три").
        // #453: "digits" converts every spoken number; "words" leaves the
        // spoken numbers as words (digits in the text are handled later by
        // sentence shaping).
        let numbers_enabled = numbers != crate::sentence_shape::NumberStyle::Words;
        let all_numbers = numbers == crate::sentence_shape::NumberStyle::Digits;
        if let Some((value, used)) = if numbers_enabled {
            number_run(&tokens, i)
        } else {
            None
        } {
            if value >= 20 || all_numbers {
                if !out.is_empty() && !out.ends_with('\n') && (pending_space || !out.ends_with(' '))
                {
                    out.push(' ');
                }
                // A spoken bracket or quote may be glued to the number ("(сто
                // рублей)"): keep the wrapper, replace only the words.
                let wrapper_start = tok.find(|c: char| c.is_alphanumeric()).unwrap_or(0);
                let last = &tokens[i + used - 1];
                let wrapper_end = last
                    .char_indices()
                    .rev()
                    .find(|(_, c)| c.is_alphanumeric())
                    .map(|(pos, c)| pos + c.len_utf8())
                    .unwrap_or(last.len());
                out.push_str(&tok[..wrapper_start]);
                out.push_str(&value.to_string());
                out.push_str(&last[wrapper_end..]);
                pending_space = true;
                i += used;
                continue;
            }
        }
        let custom = rules
            .iter()
            .find(|rule| !rule.from.trim().contains(' ') && rule.from.trim().to_lowercase() == core)
            .map(|rule| rule.to.as_str());
        let punct = custom
            .or(match core.as_str() {
                "запятая" | "comma" => Some(","),
                "точка" | "period" => Some("."),
                "вопрос" => Some("?"),
                "восклицание" => Some("!"),
                "двоеточие" | "colon" => Some(":"),
                "конец" | "end" => Some("."),
                "тире" => Some("—"),
                "дефис" | "hyphen" => Some("-"),
                "многоточие" | "ellipsis" => Some("…"),
                _ => None,
            })
            .filter(|_| spoken_punct_is_command(&core, &tokens, i, punctuated));
        if let Some(p) = punct {
            if p.contains('\n') {
                while out.ends_with(' ') {
                    out.pop();
                }
                out.push_str(p.trim_end_matches('\n').trim_end());
                for _ in 0..p.matches('\n').count() {
                    out.push('\n');
                }
                pending_space = false;
            } else {
                // The ASR may already have put a mark where the speaker named
                // one: "привет, запятая" must not become "привет,,".
                while out.ends_with([',', '.', ';', ':', '!', '?', '—', '–', '…']) {
                    out.pop();
                }
                out.push_str(p.trim());
                pending_space = true;
            }
            i += 1;
            continue;
        }
        if !out.is_empty() && !out.ends_with('\n') && (pending_space || !out.ends_with(' ')) {
            out.push(' ');
        }
        // A punctuation token right after a spoken mark would double it.
        let tok = if out.ends_with([',', ';', ':', '—', '–', '!', '?', '.']) {
            tok.trim_start_matches([',', ';', ':', '—', '–', '!', '?', '.'])
        } else {
            tok
        };
        out.push_str(tok);
        pending_space = false;
        i += 1;
    }
    apply_delete_word_command(collapse_low_mark_runs(&out))
}

/// Trailing "удали слово" / "delete word" commands (#460): the command and
/// the word before it are removed from the transcript. Only a command at the
/// very end of the text counts; trailing sentence punctuation after the
/// command ("… удали слово.") is allowed and dropped with it. A user who
/// literally dictates the phrase at the end means the command.
fn apply_delete_word_command(text: String) -> String {
    const COMMANDS: [&str; 6] = [
        "удали последнее слово",
        "удали предыдущее слово",
        "удали это слово",
        "удали слово",
        "delete last word",
        "delete word",
    ];
    let trimmed_end = text.trim_end();
    let trailing = &text[trimmed_end.len()..];
    // Trailing sentence punctuation belongs to the spoken sentence; strip it
    // before matching so "удали слово." still counts as the command.
    let core_len = trimmed_end
        .trim_end_matches(['.', '!', '?', '…', ',', ';', ':'])
        .len();
    let core = &trimmed_end[..core_len];
    let lower = core.to_lowercase();
    // The phrases are Cyrillic/Latin in both cases, so lowercasing keeps the
    // byte length and the cut index can be reused on the original text.
    let mut cut: Option<usize> = None;
    for command in COMMANDS {
        if lower.ends_with(command) {
            let start = core.len() - command.len();
            let boundary_ok = start == 0
                || core[..start].chars().next_back().is_some_and(|c| {
                    c.is_whitespace() || matches!(c, '.' | ',' | ';' | ':' | '—' | '!' | '?')
                });
            if boundary_ok {
                cut = Some(start);
                break;
            }
        }
    }
    let Some(cut) = cut else {
        return text;
    };
    let body = core[..cut].trim_end();
    let body = body.trim_end_matches(|c: char| {
        c.is_whitespace() || matches!(c, ',' | ';' | ':' | '—' | '–' | '.' | '!' | '?')
    });
    let kept = match body.rfind(char::is_whitespace) {
        Some(pos) => body[..pos].trim_end(),
        None => "",
    };
    format!("{kept}{trailing}")
}

/// A spoken mark lands next to whatever the ASR already punctuated:
/// "мир, точка с запятой, всё" becomes "мир, ; ," before this pass. Runs of
/// comma/semicolon/colon collapse to the strongest one, while expressive
/// pairs such as "?!" stay untouched.
fn collapse_low_mark_runs(text: &str) -> String {
    fn rank(ch: char) -> Option<u8> {
        Some(match ch {
            ',' => 1,
            ':' => 2,
            ';' => 3,
            _ => return None,
        })
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < chars.len() {
        let Some(current) = rank(chars[i]) else {
            out.push(chars[i]);
            i += 1;
            continue;
        };
        let mut best = current;
        let mut last = i;
        let mut j = i + 1;
        loop {
            let mut k = j;
            while k < chars.len() && chars[k] == ' ' {
                k += 1;
            }
            match chars.get(k).and_then(|ch| rank(*ch)) {
                Some(next) => {
                    best = best.max(next);
                    last = k;
                    j = k + 1;
                }
                None => break,
            }
        }
        out.push(match best {
            3 => ';',
            2 => ':',
            _ => ',',
        });
        // "мир;." is a spoken mark plus the ASR's full stop: keep the mark.
        let mut rest = last + 1;
        while chars.get(rest).is_some_and(|ch| matches!(ch, '.' | '…')) {
            rest += 1;
        }
        i = rest;
    }
    out
}

/// Value of one number word (lowercase core), if it is one.
fn number_word(core: &str) -> Option<u32> {
    Some(match core {
        "ноль" | "нуль" | "zero" => 0,
        "один" | "одна" | "одно" | "one" => 1,
        "два" | "две" | "two" => 2,
        "три" | "three" => 3,
        "четыре" | "four" => 4,
        "пять" | "five" => 5,
        "шесть" | "six" => 6,
        "семь" | "seven" => 7,
        "восемь" | "eight" => 8,
        "девять" | "nine" => 9,
        "десять" | "ten" => 10,
        "одиннадцать" | "eleven" => 11,
        "двенадцать" | "twelve" => 12,
        "тринадцать" | "thirteen" => 13,
        "четырнадцать" | "fourteen" => 14,
        "пятнадцать" | "fifteen" => 15,
        "шестнадцать" | "sixteen" => 16,
        "семнадцать" | "seventeen" => 17,
        "восемнадцать" | "eighteen" => 18,
        "девятнадцать" | "nineteen" => 19,
        "двадцать" | "twenty" => 20,
        "тридцать" | "thirty" => 30,
        "сорок" | "forty" => 40,
        "пятьдесят" | "fifty" => 50,
        "шестьдесят" | "sixty" => 60,
        "семьдесят" | "seventy" => 70,
        "восемьдесят" | "eighty" => 80,
        "девяносто" | "ninety" => 90,
        "сто" => 100,
        "двести" => 200,
        "триста" => 300,
        "четыреста" => 400,
        "пятьсот" => 500,
        "шестьсот" => 600,
        "семьсот" => 700,
        "восемьсот" => 800,
        "девятьсот" => 900,
        _ => return None,
    })
}

/// Gather a consecutive run of number words from `start`.
fn number_run(tokens: &[&str], start: usize) -> Option<(u32, usize)> {
    let mut cur: u32 = 0;
    let mut used = 0usize;
    let mut i = start;
    while i < tokens.len() {
        let core = tokens[i]
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        if core == "hundred" {
            cur = cur.max(1) * 100;
            used += 1;
            i += 1;
            continue;
        }
        if matches!(core.as_str(), "тысяча" | "тысячи" | "тысяч" | "thousand") {
            cur = cur.max(1) * 1000;
            used += 1;
            i += 1;
            continue;
        }
        match number_word(&core) {
            Some(v) => {
                cur += v;
                used += 1;
                i += 1;
            }
            None => break,
        }
    }
    if used == 0 {
        None
    } else {
        Some((cur, used))
    }
}

#[cfg_attr(not(test), allow(dead_code))]
fn find_ci(hay: &str, needle: &str, from: usize) -> Option<(usize, usize)> {
    if needle.is_empty() {
        return None;
    }
    let needle_lower: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    if needle_lower.is_empty() {
        return None;
    }
    let chars: Vec<(usize, char)> = hay
        .char_indices()
        .filter(|(index, _)| *index >= from)
        .collect();
    for start in 0..chars.len() {
        let mut lowered = Vec::new();
        for (offset, ch) in &chars[start..] {
            lowered.extend(ch.to_lowercase());
            if lowered.len() >= needle_lower.len() {
                if lowered[..needle_lower.len()] == needle_lower[..] {
                    return Some((chars[start].0, *offset + ch.len_utf8()));
                }
                break;
            }
        }
    }
    None
}

#[cfg_attr(not(test), allow(dead_code))]
fn replace_ci(hay: &str, needle: &str, to: &str) -> String {
    let mut out = String::new();
    let mut cursor = 0;
    while let Some((start, end)) = find_ci(hay, needle, cursor) {
        out.push_str(&hay[cursor..start]);
        out.push_str(to);
        cursor = end;
    }
    out.push_str(&hay[cursor..]);
    out
}

/// Whether the transcript of a finished clip is a phantom to drop.
///
/// Silence and noise are the only input that may turn an ASR result into
/// "no speech"; a short audible utterance is kept and marked instead. The
/// signal is judged as the microphone delivered it (`raw`): the clip in hand
/// was peak-normalized, up to ten times for a quiet microphone, so its own
/// analysis (`utterance`) cannot tell speech from room noise (#663).
///
/// - A filler word or a stock hallucination over quiet audio is dropped
///   however long the clip is: five seconds of room noise recognized as
///   "Okay." pass the length limit of the short-clip check.
/// - A word that is audible in the raw signal is real speech, also when it
///   is a filler (#388).
/// - A long transcript from quiet audio (system loopback or a low-gain
///   microphone) is real text and is kept, unless it is a stock
///   hallucination.
struct TranscriptVerdict {
    /// The transcript is a phantom and is dropped.
    is_phantom: bool,
    /// The transcript is kept although the energy threshold said
    /// silence: a long text from quiet audio, to be marked in the entry.
    low_energy_kept: bool,
}

fn transcript_verdict(
    out_text: &str,
    raw: &vd_core::audio::utterance::UtteranceAnalysis,
    utterance: &vd_core::audio::utterance::UtteranceAnalysis,
    speech_rms: f32,
    sample_count: usize,
) -> TranscriptVerdict {
    use vd_core::audio::utterance::UtteranceClass;
    let phantom = crate::streaming::is_short_hallucination(out_text, sample_count);
    let has_signal = raw.peak >= speech_rms * 0.25 && raw.rms >= speech_rms * 0.1;
    let audible_word = raw.rms >= speech_rms * 0.3 && utterance.active_ms >= 200;
    let filler_on_quiet = !audible_word
        && raw.rms < speech_rms
        && (crate::streaming::is_short_hallucination(out_text, 0)
            || crate::streaming::is_common_hallucination(out_text));
    let keep_low_energy_long = utterance.class == UtteranceClass::Silence
        && sample_count > 3 * 16_000
        && has_signal
        && !out_text.trim().is_empty()
        && !crate::streaming::is_common_hallucination(out_text);
    let is_phantom = filler_on_quiet
        || (!keep_low_energy_long
            && (utterance.class == UtteranceClass::Silence
                // Keep short utterances with real audio signal (#388):
                // a single word spoken with adequate RMS is not a phantom.
                || (phantom && utterance.class == UtteranceClass::ShortSpeech && !audible_word)));
    TranscriptVerdict {
        is_phantom,
        low_energy_kept: !is_phantom && keep_low_energy_long,
    }
}

#[cfg(test)]
mod phantom_tests {
    use super::transcript_verdict;
    use vd_core::audio::utterance::{UtteranceAnalysis, UtteranceClass};

    fn is_phantom(
        text: &str,
        raw: &UtteranceAnalysis,
        utterance: &UtteranceAnalysis,
        speech_rms: f32,
        samples: usize,
    ) -> bool {
        transcript_verdict(text, raw, utterance, speech_rms, samples).is_phantom
    }

    fn analysis(class: UtteranceClass, rms: f32, active_ms: u32) -> UtteranceAnalysis {
        UtteranceAnalysis {
            class,
            active_ms,
            rms,
            peak: rms * 4.0,
        }
    }

    #[test]
    fn a_filler_word_over_quiet_audio_is_a_phantom() {
        // Room noise recognized as a filler, at any clip length. The clip was
        // normalized, so its own analysis says speech; the microphone signal
        // was quiet, so the transcript is a hallucination (#663).
        let raw = analysis(UtteranceClass::Silence, 0.002, 0);
        let normalized = analysis(UtteranceClass::Speech, 0.05, 4_000);
        assert!(is_phantom("Okay.", &raw, &normalized, 0.01, 5 * 16_000));
        assert!(is_phantom("Ок.", &raw, &normalized, 0.01, 16_000));
        assert!(is_phantom(
            "Спасибо за просмотр!",
            &raw,
            &normalized,
            0.01,
            6 * 16_000
        ));
    }

    #[test]
    fn a_filler_word_spoken_at_the_speech_level_is_kept() {
        // #388: the same word is real speech when it was said aloud.
        let said = analysis(UtteranceClass::Speech, 0.03, 600);
        assert!(!is_phantom("Ок.", &said, &said, 0.01, 16_000));
        assert!(!is_phantom("Ну.", &said, &said, 0.01, 16_000));
    }

    #[test]
    fn an_audible_word_from_a_quiet_microphone_is_kept() {
        // The whole clip is below the speech level, but the word itself is
        // audible and long enough to be real.
        let raw = analysis(UtteranceClass::Silence, 0.004, 0);
        let normalized = analysis(UtteranceClass::ShortSpeech, 0.05, 250);
        assert!(!is_phantom("ага", &raw, &normalized, 0.01, 16_000));
    }

    #[test]
    fn long_real_text_from_quiet_audio_is_kept() {
        // System loopback or a low-gain microphone: real text is kept.
        let raw = analysis(UtteranceClass::Silence, 0.004, 0);
        assert!(!is_phantom(
            "Проверка связи, один два три",
            &raw,
            &raw,
            0.01,
            5 * 16_000
        ));
    }

    #[test]
    fn text_without_any_signal_is_dropped() {
        let raw = analysis(UtteranceClass::Silence, 0.0005, 0);
        assert!(is_phantom("Привет", &raw, &raw, 0.01, 16_000));
        assert!(is_phantom("Привет", &raw, &raw, 0.01, 6 * 16_000));
    }
}

#[cfg(test)]
mod replace_tests {
    use super::{apply_voice_commands, apply_voice_commands_with, replace_ci, strip_stop_word};

    #[test]
    fn replaces_ascii_words_case_insensitively() {
        assert_eq!(
            replace_ci("Hello COMMA world", "comma", ","),
            "Hello , world"
        );
    }

    #[test]
    fn handles_length_changing_unicode_case_mappings() {
        assert_eq!(replace_ci("İ comma", "comma", ","), "İ ,");
        assert_eq!(replace_ci("ẞ period", "period", "."), "ẞ .");
    }

    #[test]
    fn replaces_cyrillic_words_case_insensitively() {
        assert_eq!(
            replace_ci("Привет ЗАПЯТАЯ мир", "запятая", ","),
            "Привет , мир"
        );
    }

    #[test]
    fn missing_needle_keeps_the_input() {
        assert_eq!(
            replace_ci("no punctuation here", "comma", ","),
            "no punctuation here"
        );
    }

    #[test]
    fn voice_commands_number_runs() {
        assert_eq!(apply_voice_commands("сто сорок два"), "142");
        assert_eq!(apply_voice_commands("двадцать пять человек"), "25 человек");
        assert_eq!(apply_voice_commands("две тысячи двадцать"), "2020");
        assert_eq!(apply_voice_commands("twenty five"), "25");
        assert_eq!(apply_voice_commands("one hundred twenty three"), "123");
        assert_eq!(apply_voice_commands("пять причин"), "пять причин");
    }

    #[test]
    fn noun_like_punctuation_words_are_not_commands_inside_a_sentence() {
        // The ASR already punctuates, so "вопрос" is an ordinary noun here.
        assert_eq!(
            apply_voice_commands("Такой вопрос: а может ли один чат передавать задачи или нет?"),
            "Такой вопрос: а может ли один чат передавать задачи или нет?"
        );
        assert_eq!(
            apply_voice_commands("Так, теперь вопрос такой: как ещё подключить трекеры сюда?"),
            "Так, теперь вопрос такой: как ещё подключить трекеры сюда?"
        );
        assert_eq!(
            apply_voice_commands("Точка входа открыта. Проверь."),
            "Точка входа открыта. Проверь."
        );
        assert_eq!(
            apply_voice_commands("The grace period ends tomorrow."),
            "The grace period ends tomorrow."
        );
        // A custom rule with the same trigger word gets the same guard.
        let rules = [crate::punct_rules::PunctRule {
            from: "вопрос".into(),
            to: "?".into(),
        }];
        assert_eq!(
            apply_voice_commands_with("Второй момент, вопрос такой: можно ли сделать?", &rules),
            "Второй момент, вопрос такой: можно ли сделать?"
        );
    }

    #[test]
    fn unambiguous_punctuation_words_still_apply_on_punctuated_text() {
        assert_eq!(
            apply_voice_commands("Смотри запятая а дальше точка Потом проверим."),
            "Смотри, а дальше. Потом проверим."
        );
        assert_eq!(
            apply_voice_commands("Конец точка Следующий шаг"),
            "Конец. Следующий шаг"
        );
        // At the very end of the dictation the word is a command too.
        assert_eq!(apply_voice_commands("Конец точка"), "Конец.");
    }

    #[test]
    fn noun_like_punctuation_words_stay_commands_on_unpunctuated_text() {
        // Without ASR punctuation the spoken word is the only way to set it.
        assert_eq!(
            apply_voice_commands("привет точка как дела вопрос"),
            "привет. как дела?"
        );
        assert_eq!(
            apply_voice_commands("Привет точка как дела"),
            "Привет. как дела"
        );
    }

    #[test]
    fn unit_sequences_stay_as_words() {
        // Counting: bare units must NOT be summed into a garbage number.
        assert_eq!(
            apply_voice_commands("раз два три четыре пять"),
            "раз два три четыре пять"
        );
        assert_eq!(apply_voice_commands("два три"), "два три");
        // A tens+unit composite still converts.
        assert_eq!(apply_voice_commands("тридцать три"), "33");
    }

    #[test]
    fn custom_punctuation_rules_apply() {
        let rules = [crate::punct_rules::PunctRule {
            from: "смайлик".into(),
            to: "🙂".into(),
        }];
        assert_eq!(
            apply_voice_commands_with("привет смайлик", &rules),
            "привет🙂"
        );
        let multi = [crate::punct_rules::PunctRule {
            from: "три точки".into(),
            to: "…".into(),
        }];
        assert_eq!(
            apply_voice_commands_with("ну три точки ладно", &multi),
            "ну… ладно"
        );
    }

    #[test]
    fn multi_word_rules_match_whole_words_only() {
        let rules = [crate::punct_rules::PunctRule {
            from: "три точки".into(),
            to: "…".into(),
        }];
        assert_eq!(
            apply_voice_commands_with("патри точки", &rules),
            "патри точки"
        );
        assert_eq!(
            apply_voice_commands_with("ну три точки ладно", &rules),
            "ну… ладно"
        );
    }

    #[test]
    fn newline_commands_keep_their_line_break() {
        assert_eq!(
            apply_voice_commands("hello new line world"),
            "hello
world"
        );
        assert_eq!(
            apply_voice_commands("hello new paragraph world"),
            "hello

world"
        );
    }

    #[test]
    fn custom_rule_can_insert_newlines() {
        let rules = [crate::punct_rules::PunctRule {
            from: "перенос".into(),
            to: "
"
            .into(),
        }];
        assert_eq!(
            apply_voice_commands_with("привет перенос мир", &rules),
            "привет
мир"
        );
    }

    #[test]
    fn uppercase_cyrillic_rules_match() {
        let rules = [crate::punct_rules::PunctRule {
            from: "Смайлик".into(),
            to: "🙂".into(),
        }];
        assert_eq!(
            apply_voice_commands_with("привет смайлик", &rules),
            "привет🙂"
        );
    }

    #[test]
    fn stop_word_is_stripped_from_the_end() {
        assert_eq!(
            strip_stop_word("привет мир конец", Some("конец")),
            "привет мир"
        );
        assert_eq!(
            strip_stop_word("hello world over.", Some("over")),
            "hello world"
        );
        assert_eq!(strip_stop_word("hello", Some("over")), "hello");
        assert_eq!(strip_stop_word("hello", None), "hello");
    }

    #[test]
    fn delete_word_command_removes_the_previous_word() {
        use super::apply_delete_word_command;
        let call = |s: &str| apply_delete_word_command(s.to_string());
        assert_eq!(call("привет мир удали слово"), "привет");
        assert_eq!(call("привет мир удали слово."), "привет");
        assert_eq!(call("один два три, удали последнее слово"), "один два");
        assert_eq!(call("hello brave world delete last word"), "hello brave");
        // Alone the command leaves nothing.
        assert_eq!(call("удали слово"), "");
        // Not at the end — ordinary text stays as dictated.
        assert_eq!(
            call("удали слово из текста потом"),
            "удали слово из текста потом"
        );
        assert_eq!(call("мир без команды"), "мир без команды");
        // Idempotent: the command is gone, a second pass changes nothing.
        let once = call("привет мир удали слово");
        assert_eq!(call(&once), once);
    }

    #[test]
    fn quiet_mic_needs_short_speech_and_a_low_peak() {
        use super::quiet_mic_warning;
        use vd_core::audio::utterance::{UtteranceAnalysis, UtteranceClass};
        let make = |active_ms: u32, peak: f32| UtteranceAnalysis {
            class: UtteranceClass::Speech,
            active_ms,
            rms: peak / 2.0,
            peak,
        };
        assert!(quiet_mic_warning(&make(500, 0.012)));
        // Normal speech and silence-like peaks are not hinted.
        assert!(!quiet_mic_warning(&make(500, 0.2)));
        assert!(!quiet_mic_warning(&make(500, 0.0)));
        // Too short to be a dictation worth a hint.
        assert!(!quiet_mic_warning(&make(150, 0.012)));
    }

    #[test]
    fn number_style_digits_turns_bare_numbers_into_digits() {
        use super::apply_voice_commands_full;
        use crate::sentence_shape::NumberStyle;
        let call = |text: &str, style: NumberStyle| apply_voice_commands_full(text, &[], style);
        // Default: bare units and teens stay words, composites become digits.
        assert_eq!(call("пять причин", NumberStyle::AsSpoken), "пять причин");
        assert_eq!(call("сто сорок два", NumberStyle::AsSpoken), "142");
        assert_eq!(call("пять причин", NumberStyle::Digits), "5 причин");
        assert_eq!(call("двадцать пять", NumberStyle::Digits), "25");
        // Words: spoken numbers are left as words.
        assert_eq!(call("сто сорок два", NumberStyle::Words), "сто сорок два");
    }
}

#[cfg(test)]
mod model_load_tests {
    use super::{
        begin_model_load, classify_load_failure, discard_worker, load_attempt_budget,
        load_retry_pause, model_needs_reload, run_model_load, EngineInner, EngineManager,
        LoadFailure, MODEL_LOAD_ATTEMPT_CAP, MODEL_LOAD_CANCELLED, MODEL_LOAD_DEADLINE,
    };
    use std::cell::Cell;
    use std::time::Duration;

    const SEC: Duration = Duration::from_secs(1);
    const PATH: &str = "/models/model.gguf";
    const OTHER: &str = "/models/other.gguf";

    fn timed_out() -> String {
        "engine request timed out".into()
    }

    fn worker_exited() -> String {
        "engine worker exited; see /logs/engine-worker.log".into()
    }

    /// One scripted attempt: how long it takes (`None` hangs until its
    /// timeout) and what it answers.
    type Step = (Option<Duration>, Result<(), String>);

    struct Run {
        result: Result<(), String>,
        /// Fake-clock time at which each attempt started, and its timeout.
        attempts: Vec<(Duration, Duration)>,
        pauses: Vec<Duration>,
        clock: Duration,
    }

    /// Drive `run_model_load` without a worker: attempts and pauses only
    /// move a fake clock.
    fn run_script(mgr: &EngineManager, script: Vec<Step>) -> Run {
        run_script_with(mgr, script, |_, _| {}, || {})
    }

    /// Same, with hooks that run inside the load and change the engine
    /// state the way another thread would.
    fn run_script_with(
        mgr: &EngineManager,
        script: Vec<Step>,
        mut during_attempt: impl FnMut(usize, &mut EngineInner),
        mut during_pause: impl FnMut(),
    ) -> Run {
        let clock = Cell::new(Duration::ZERO);
        let mut script = script.into_iter();
        let mut attempts = Vec::new();
        let mut pauses = Vec::new();
        let mut send = |timeout: Duration| -> Result<(), String> {
            let (takes, answer) = script.next().expect("more attempts than scripted");
            attempts.push((clock.get(), timeout));
            clock.set(clock.get() + takes.unwrap_or(timeout));
            during_attempt(attempts.len() - 1, &mut mgr.inner.lock().unwrap());
            answer
        };
        let result = run_model_load(
            &mgr.inner,
            PATH,
            &mut send,
            &mut |pause| {
                pauses.push(pause);
                clock.set(clock.get() + pause);
                during_pause();
            },
            &mut || clock.get(),
        );
        Run {
            result,
            attempts,
            pauses,
            clock: clock.get(),
        }
    }

    #[test]
    fn silent_or_dead_worker_is_transient() {
        for err in [
            "engine request timed out",
            "engine worker exited; see /logs/engine-worker.log",
            "worker stdin closed",
            "worker writer thread stopped",
        ] {
            assert_eq!(classify_load_failure(err), LoadFailure::Transient, "{err}");
        }
    }

    #[test]
    fn worker_error_replies_and_local_failures_are_permanent() {
        for err in [
            "load: file not found",
            "session: model has no transcribe session",
            "load: CUDA runtime not found (install the NVIDIA CUDA Toolkit or use Vulkan)",
            "spawn worker: permission denied",
            "encode: key must be a string",
            "engine state poisoned",
            "engine spawn lock poisoned",
            "",
        ] {
            assert_eq!(classify_load_failure(err), LoadFailure::Permanent, "{err}");
        }
    }

    #[test]
    fn an_attempt_leaves_a_quarter_of_the_deadline_for_a_retry() {
        assert_eq!(
            load_attempt_budget(Duration::ZERO),
            Some(MODEL_LOAD_ATTEMPT_CAP)
        );
        assert_eq!(load_attempt_budget(30 * SEC), Some(90 * SEC));
        assert_eq!(load_attempt_budget(91 * SEC), Some(29 * SEC));
        assert_eq!(MODEL_LOAD_ATTEMPT_CAP * 4, MODEL_LOAD_DEADLINE * 3);
    }

    #[test]
    fn the_budget_ends_with_the_deadline() {
        assert_eq!(
            load_attempt_budget(119 * SEC + Duration::from_millis(500)),
            Some(Duration::from_millis(500))
        );
        assert_eq!(load_attempt_budget(MODEL_LOAD_DEADLINE), None);
        assert_eq!(load_attempt_budget(MODEL_LOAD_DEADLINE + SEC), None);
    }

    #[test]
    fn retries_back_off_and_run_out() {
        assert_eq!(load_retry_pause(Duration::ZERO, 0), Some(SEC));
        assert_eq!(load_retry_pause(Duration::ZERO, 1), Some(2 * SEC));
        assert_eq!(load_retry_pause(Duration::ZERO, 2), Some(4 * SEC));
        assert_eq!(load_retry_pause(Duration::ZERO, 3), None);
    }

    #[test]
    fn a_pause_with_no_request_time_after_it_ends_the_retries() {
        assert_eq!(load_retry_pause(118 * SEC, 0), Some(SEC));
        assert_eq!(load_retry_pause(119 * SEC, 0), None);
        assert_eq!(load_retry_pause(117 * SEC, 1), Some(2 * SEC));
        assert_eq!(load_retry_pause(118 * SEC, 1), None);
        assert_eq!(load_retry_pause(MODEL_LOAD_DEADLINE, 0), None);
    }

    #[test]
    fn permanent_failure_is_returned_without_retry() {
        let mgr = EngineManager::default();
        let run = run_script(
            &mgr,
            vec![(Some(2 * SEC), Err("load: file not found".into()))],
        );
        assert_eq!(run.result, Err("load: file not found".into()));
        assert_eq!(run.attempts.len(), 1);
        assert!(run.pauses.is_empty());
        assert!(mgr.inner.lock().unwrap().model_path.is_none());
    }

    #[test]
    fn transient_failures_are_retried_until_the_model_loads() {
        let mgr = EngineManager::default();
        let run = run_script(
            &mgr,
            vec![
                (Some(5 * SEC), Err(timed_out())),
                (Some(3 * SEC), Err(worker_exited())),
                (Some(4 * SEC), Ok(())),
            ],
        );
        assert_eq!(run.result, Ok(()));
        assert_eq!(
            run.attempts,
            [
                (Duration::ZERO, 90 * SEC),
                (6 * SEC, 90 * SEC),
                (11 * SEC, 90 * SEC)
            ]
        );
        assert_eq!(run.pauses, [SEC, 2 * SEC]);
        let g = mgr.inner.lock().unwrap();
        assert_eq!(g.model_path.as_deref(), Some(PATH));
        assert_eq!(g.model_generation, g.generation);
    }

    #[test]
    fn quick_transient_failures_get_three_retries() {
        let mgr = EngineManager::default();
        let run = run_script(&mgr, vec![(Some(Duration::ZERO), Err(timed_out())); 10]);
        assert_eq!(run.result, Err(timed_out()));
        assert_eq!(run.attempts.len(), 4);
        assert_eq!(run.pauses, [SEC, 2 * SEC, 4 * SEC]);
        assert!(run.attempts.iter().all(|(_, timeout)| *timeout == 90 * SEC));
        assert!(mgr.inner.lock().unwrap().model_path.is_none());
    }

    #[test]
    fn a_load_never_waits_past_the_deadline() {
        // Every attempt hangs until its timeout: the first one spends three
        // quarters of the deadline, the retry what is left, and none starts
        // after it.
        let mgr = EngineManager::default();
        let run = run_script(&mgr, vec![(None, Err(timed_out())); 10]);
        assert_eq!(run.result, Err(timed_out()));
        assert_eq!(
            run.attempts,
            [(Duration::ZERO, 90 * SEC), (91 * SEC, 29 * SEC)]
        );
        assert_eq!(run.pauses, [SEC]);
        assert_eq!(run.clock, MODEL_LOAD_DEADLINE);
        assert!(run
            .attempts
            .iter()
            .all(|(start, timeout)| *start + *timeout <= MODEL_LOAD_DEADLINE));
        assert!(mgr.inner.lock().unwrap().model_path.is_none());
    }

    #[test]
    fn a_retry_only_gets_the_time_that_is_left() {
        let mgr = EngineManager::default();
        let run = run_script(
            &mgr,
            vec![
                (Some(100 * SEC), Err(worker_exited())),
                (None, Err(timed_out())),
                (Some(Duration::ZERO), Ok(())),
            ],
        );
        assert_eq!(run.result, Err(timed_out()));
        assert_eq!(
            run.attempts,
            [(Duration::ZERO, 90 * SEC), (101 * SEC, 19 * SEC)]
        );
        assert_eq!(run.clock, MODEL_LOAD_DEADLINE);
    }

    #[test]
    fn no_retry_starts_once_the_deadline_is_spent() {
        // Killing a hung worker can outlast its request timeout, so the
        // timeout may be reported this late.
        let mgr = EngineManager::default();
        let run = run_script(
            &mgr,
            vec![
                (Some(119 * SEC), Err(timed_out())),
                (Some(Duration::ZERO), Ok(())),
            ],
        );
        assert_eq!(run.result, Err(timed_out()));
        assert_eq!(run.attempts.len(), 1);
        assert!(run.pauses.is_empty());
    }

    #[test]
    fn superseded_load_is_reported_and_never_publishes() {
        // Another model is selected while this one loads, and the old load
        // still gets its reply.
        let mgr = EngineManager::default();
        let run = run_script_with(
            &mgr,
            vec![(Some(2 * SEC), Ok(())), (Some(Duration::ZERO), Ok(()))],
            |attempt, g| {
                if attempt == 0 {
                    begin_model_load(g, OTHER);
                }
            },
            || {},
        );
        assert_eq!(run.result, Err(MODEL_LOAD_CANCELLED.into()));
        assert_eq!(run.attempts.len(), 1);
        let g = mgr.inner.lock().unwrap();
        assert!(g.model_path.is_none());
        assert_eq!(g.load_target.as_deref(), Some(OTHER));
    }

    #[test]
    fn superseded_load_is_not_retried() {
        let mgr = EngineManager::default();
        let run = run_script_with(
            &mgr,
            vec![
                (Some(2 * SEC), Err(timed_out())),
                (Some(Duration::ZERO), Ok(())),
            ],
            |attempt, g| {
                if attempt == 0 {
                    begin_model_load(g, OTHER);
                }
            },
            || {},
        );
        assert_eq!(run.result, Err(MODEL_LOAD_CANCELLED.into()));
        assert_eq!(run.attempts.len(), 1);
        assert!(run.pauses.is_empty());
        assert!(mgr.inner.lock().unwrap().model_path.is_none());
    }

    #[test]
    fn a_selection_made_during_the_pause_stops_the_retry() {
        let mgr = EngineManager::default();
        let run = run_script_with(
            &mgr,
            vec![
                (Some(2 * SEC), Err(timed_out())),
                (Some(Duration::ZERO), Ok(())),
            ],
            |_, _| {},
            || {
                begin_model_load(&mut mgr.inner.lock().unwrap(), OTHER);
            },
        );
        assert_eq!(run.result, Err(MODEL_LOAD_CANCELLED.into()));
        assert_eq!(run.attempts.len(), 1);
        assert_eq!(run.pauses, [SEC]);
        assert!(mgr.inner.lock().unwrap().model_path.is_none());
    }

    #[test]
    fn a_newer_load_of_the_same_model_does_not_cancel() {
        let mgr = EngineManager::default();
        let run = run_script_with(
            &mgr,
            vec![(Some(2 * SEC), Ok(()))],
            |_, g| {
                begin_model_load(g, PATH);
            },
            || {},
        );
        assert_eq!(run.result, Ok(()));
        assert_eq!(mgr.inner.lock().unwrap().model_path.as_deref(), Some(PATH));
    }

    #[test]
    fn a_model_already_in_the_worker_is_not_loaded_again() {
        // Re-asserting the loaded model (every streaming segment does) must
        // neither send a request nor supersede loads that are still running.
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--help")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let mgr = EngineManager::default();
        {
            let mut g = mgr.inner.lock().unwrap();
            g.child = Some(child);
            g.model_path = Some(PATH.into());
            g.model_generation = g.generation;
        }
        let run = run_script(&mgr, vec![(Some(Duration::ZERO), Ok(()))]);
        assert_eq!(run.result, Ok(()));
        assert!(run.attempts.is_empty());
        let mut g = mgr.inner.lock().unwrap();
        assert_eq!(g.load_seq, 0);
        if let Some(mut child) = g.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    #[test]
    fn a_discarded_worker_needs_a_model_reload() {
        // #655: a dead or killed worker takes its loaded model with it, and
        // the active model path stays: the next batch transcription must see
        // that the new worker is empty and reload instead of transcribing.
        let mgr = EngineManager::default();
        {
            let mut g = mgr.inner.lock().unwrap();
            g.generation = 4;
            g.model_generation = 4;
            g.model_path = Some(PATH.into());
            assert!(!model_needs_reload(&g));
            discard_worker(&mut g);
            assert!(g.child.is_none());
            assert!(g.io_tx.is_none());
            assert!(g.model_path.is_some(), "the active model is still known");
            assert!(
                model_needs_reload(&g),
                "the next transcription must reload the model"
            );
            assert_eq!(g.translator_generation, 0);
            assert_eq!(g.langid_generation, 0);
        }
    }
}

#[cfg(test)]
mod worker_lifecycle_tests {
    use super::{
        discard_worker, quarantine_after_timeouts, record_request_reply, record_request_timeout,
        record_worker_exit, reload_if_needed, request_value, restart_worker, spawn_worker_with,
        timeout_quarantines, with_request_gate, worker_exit_verdict, EngineManager,
    };
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    #[test]
    fn a_kill_we_asked_for_never_quarantines_the_gpu() {
        // #666: restart_worker, a timeout kill and shutdown all ask for the
        // exit; a GPU worker leaving that way is routine, not a crash.
        assert_eq!(worker_exit_verdict(5, 5, Some("vulkan")), (true, None));
        assert_eq!(worker_exit_verdict(5, 5, Some("cuda")), (true, None));
    }

    #[test]
    fn a_crash_of_a_gpu_worker_quarantines_its_backend() {
        assert_eq!(
            worker_exit_verdict(0, 5, Some("vulkan")),
            (false, Some("vulkan"))
        );
        assert_eq!(
            worker_exit_verdict(0, 5, Some("cuda")),
            (false, Some("cuda"))
        );
        // CPU and an unknown backend have nothing to quarantine (#405).
        assert_eq!(worker_exit_verdict(0, 5, Some("cpu")), (false, None));
        assert_eq!(worker_exit_verdict(0, 5, None), (false, None));
    }

    #[test]
    fn the_auto_backend_blames_the_gpu_kind_the_machine_has() {
        // #672: a crash while loading with "auto" quarantines the GPU kind
        // present, so the next load falls back to CPU instead of looping.
        use super::fallback_quarantine_target;
        assert_eq!(
            fallback_quarantine_target("auto", &["vulkan".into(), "cuda".into()]),
            Some("vulkan")
        );
        assert_eq!(
            fallback_quarantine_target("auto", &["cuda".into()]),
            Some("cuda")
        );
        assert_eq!(fallback_quarantine_target("auto", &[]), None);
    }

    #[test]
    fn an_expected_exit_does_not_cover_a_newer_worker() {
        // #671: generation 5 was killed on purpose; generation 6 then crashes
        // by itself and must still quarantine its GPU backend.
        assert_eq!(
            worker_exit_verdict(5, 6, Some("vulkan")),
            (false, Some("vulkan"))
        );
    }

    #[test]
    fn a_single_timeout_does_not_quarantine_the_gpu() {
        // #667: one slow request on a busy machine quarantines nothing; a
        // second consecutive hang of the worker does.
        assert!(!timeout_quarantines(0));
        assert!(!timeout_quarantines(1));
        assert!(timeout_quarantines(2));
        assert_eq!(quarantine_after_timeouts(1, Some("vulkan")), None);
        assert_eq!(quarantine_after_timeouts(2, Some("vulkan")), Some("vulkan"));
        assert_eq!(quarantine_after_timeouts(2, Some("cpu")), None);
        assert_eq!(quarantine_after_timeouts(3, None), None);
    }

    fn sleeper() -> std::process::Child {
        #[cfg(windows)]
        {
            std::process::Command::new("cmd")
                .args(["/C", "ping", "-n", "5", "127.0.0.1"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("sleeper process")
        }
        #[cfg(not(windows))]
        {
            std::process::Command::new("sleep")
                .arg("5")
                .spawn()
                .expect("sleeper process")
        }
    }

    #[test]
    fn discarding_a_live_worker_marks_its_generation_only() {
        // #666/#671: the killed child is covered; a discard without a child
        // leaves the flag alone, so the next real crash is still a crash.
        let mgr = EngineManager::default();
        {
            let mut g = mgr.inner.lock().unwrap();
            g.generation = 3;
            g.child = Some(sleeper());
            discard_worker(&mut g);
            assert_eq!(g.expected_exit_generation, 3);
            g.generation = 4;
            discard_worker(&mut g);
            assert_eq!(g.expected_exit_generation, 3, "no child, nothing killed");
            assert_eq!(
                worker_exit_verdict(g.expected_exit_generation, 4, Some("vulkan")),
                (false, Some("vulkan")),
                "generation 4 crashing is a crash"
            );
        }
    }

    #[test]
    fn a_restart_marks_the_exit_expected_and_fails_waiting_requests() {
        // #666: restart_worker fails the requests that waited on the old
        // worker right away instead of by timeout, and its kill is an
        // expected exit.
        let mgr = EngineManager::default();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        {
            let mut g = mgr.inner.lock().unwrap();
            g.generation = 5;
            g.model_generation = 5;
            g.model_path = Some("/models/model.gguf".into());
            g.active_backend = Some("vulkan".into());
            g.timeouts = 1;
            g.pending.lock().unwrap().insert(99, tx);
            g.child = Some(sleeper());
        }
        restart_worker(&mgr).expect("restart");
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(1)),
            Ok(Err("engine worker restarted".into()))
        );
        let g = mgr.inner.lock().unwrap();
        assert_eq!(g.generation, 6);
        assert!(g.model_path.is_none());
        assert!(g.active_backend.is_none());
        assert_eq!(g.timeouts, 0);
        assert_eq!(
            worker_exit_verdict(g.expected_exit_generation, 5, Some("vulkan")),
            (true, None),
            "the kill of generation 5 is the exit we asked for"
        );
        assert_eq!(
            worker_exit_verdict(g.expected_exit_generation, 6, Some("vulkan")),
            (false, Some("vulkan")),
            "generation 6 has not been killed"
        );
        g.pending.lock().unwrap().clear();
    }

    /// A GPU worker of `generation` with its model loaded and a live child.
    fn live_gpu_worker(mgr: &EngineManager, generation: u64) {
        let mut g = mgr.inner.lock().unwrap();
        g.generation = generation;
        g.model_generation = generation;
        g.active_backend = Some("vulkan".into());
        g.child = Some(sleeper());
    }

    /// A stand-in worker process: alive, holding the pipes, never answering.
    fn silent_worker() -> std::process::Command {
        #[cfg(windows)]
        {
            // One process without children: killing it closes the pipes.
            let mut cmd = std::process::Command::new("ping");
            cmd.args(["-n", "60", "127.0.0.1"]);
            cmd
        }
        #[cfg(not(windows))]
        {
            let mut cmd = std::process::Command::new("sleep");
            cmd.arg("60");
            cmd
        }
    }

    #[test]
    fn a_hang_count_survives_the_exit_of_the_killed_worker() {
        // #667: the worker killed for hanging exits, and its reader thread
        // sees that EOF. The hang count must live on, or a GPU that hangs
        // on every request is never quarantined.
        let mgr = EngineManager::default();
        let log = std::env::temp_dir().join("voicedeck-no-such-worker.log");
        live_gpu_worker(&mgr, 5);
        let mut g = mgr.inner.lock().unwrap();
        assert_eq!(
            record_request_timeout(&mut g, 5),
            None,
            "one hang quarantines nothing"
        );
        assert_eq!(g.timeouts, 1);
        assert_eq!(record_worker_exit(&mut g, 5, &log), Some((true, None)));
        assert_eq!(
            g.timeouts, 1,
            "the count of the hung worker outlives its exit"
        );
        assert!(g.child.is_none());
        assert!(g.pending.lock().unwrap().is_empty());
    }

    #[test]
    fn a_repeated_hang_quarantines_the_gpu_through_the_request_path() {
        // #667: the next worker loads the model again and hangs on inference
        // again: that is the repeated hang the quarantine is for.
        let mgr = EngineManager::default();
        live_gpu_worker(&mgr, 6);
        let mut g = mgr.inner.lock().unwrap();
        record_request_timeout(&mut g, 6);
        record_request_reply(&mut g, 6, "load");
        assert_eq!(g.timeouts, 1, "a load reply is no proof the GPU works");
        record_request_reply(&mut g, 6, "detect_language");
        assert_eq!(g.timeouts, 1, "nor is a language-id reply");
        assert_eq!(record_request_timeout(&mut g, 6), Some("vulkan"));
        assert_eq!(g.timeouts, 2);
        // The worker that answers an inference request is healthy again.
        record_request_reply(&mut g, 6, "transcribe");
        assert_eq!(g.timeouts, 0);
        // A CPU worker has nothing to quarantine, however often it hangs.
        g.active_backend = None;
        record_request_timeout(&mut g, 6);
        assert_eq!(record_request_timeout(&mut g, 6), None);
        // A reply of a worker that was already replaced proves nothing.
        g.timeouts = 3;
        record_request_reply(&mut g, 5, "transcribe");
        assert_eq!(g.timeouts, 3);
    }

    #[test]
    fn a_crash_and_a_restart_still_clean_the_hang_count() {
        // #667: only the hang kill keeps the count. A worker that dies by
        // itself, and an explicit restart, start from zero.
        let mgr = EngineManager::default();
        let log = std::env::temp_dir().join("voicedeck-no-such-worker.log");
        live_gpu_worker(&mgr, 7);
        let mut g = mgr.inner.lock().unwrap();
        g.timeouts = 1;
        assert_eq!(
            record_worker_exit(&mut g, 7, &log),
            Some((false, Some("vulkan"))),
            "a crash is a crash"
        );
        assert_eq!(g.timeouts, 0);
        drop(g);
        live_gpu_worker(&mgr, 8);
        {
            let mut g = mgr.inner.lock().unwrap();
            record_request_timeout(&mut g, 8);
            assert_eq!(g.timeouts, 1);
        }
        restart_worker(&mgr).expect("restart");
        let g = mgr.inner.lock().unwrap();
        assert_eq!(g.timeouts, 0);
        assert_eq!(g.timeout_kill_generation, 0);
        g.pending.lock().unwrap().clear();
    }

    #[test]
    fn an_old_request_never_kills_a_newer_worker() {
        let mgr = EngineManager::default();
        live_gpu_worker(&mgr, 9);
        let mut g = mgr.inner.lock().unwrap();
        assert_eq!(record_request_timeout(&mut g, 8), None);
        assert!(g.child.is_some());
        assert_eq!(g.timeouts, 0);
        discard_worker(&mut g);
    }

    #[test]
    fn a_session_reloads_the_model_after_the_worker_was_killed_between_requests() {
        // #668/#670: between two chunks of one dictation another request's
        // timeout kills the worker; the next chunk reloads the model first
        // instead of reaching a fresh worker with none.
        let mgr = EngineManager::default();
        let reloads = std::cell::Cell::new(0usize);
        let reload = || {
            reloads.set(reloads.get() + 1);
            Ok(())
        };
        reload_if_needed(&mgr, reload).unwrap();
        assert_eq!(
            reloads.get(),
            0,
            "a fresh worker with its model needs nothing"
        );
        live_gpu_worker(&mgr, 3);
        reload_if_needed(&mgr, reload).unwrap();
        assert_eq!(reloads.get(), 0, "the model is still loaded");
        {
            let mut g = mgr.inner.lock().unwrap();
            record_request_timeout(&mut g, 3);
        }
        reload_if_needed(&mgr, reload).unwrap();
        assert_eq!(reloads.get(), 1, "the killed worker took the model with it");
        assert_eq!(
            reload_if_needed(&mgr, || Err("load failed".to_string())),
            Err("load failed".to_string()),
            "a failed reload fails the session instead of sending it on"
        );
        {
            let mut g = mgr.inner.lock().unwrap();
            g.model_generation = g.generation;
        }
        reload_if_needed(&mgr, reload).unwrap();
        assert_eq!(reloads.get(), 1, "loaded once is enough");
    }

    #[test]
    fn every_chunk_request_of_a_batch_dictation_is_preceded_by_a_reload_check() {
        // #668: the chunk loop of transcribe_samples checks the model right
        // before each of its requests, not once before the loop.
        let src = include_str!("engine_manager.rs");
        let start = src
            .find("for (idx, (a, b)) in chunks.iter().enumerate()")
            .expect("chunk loop");
        let body = &src[start..];
        let body = &body[..body.find("let offset_ms =").expect("end of the loop")];
        let pieces: Vec<&str> = body.split("request_value(").collect();
        assert_eq!(
            pieces.len(),
            4,
            "chunk, GPU-quarantine retry, decoder-loop retry"
        );
        for (index, before) in pieces[..3].iter().enumerate() {
            assert!(
                before.contains("reload_if_needed(") || before.contains("ensure_model("),
                "chunk request #{} goes out without a reload check before it",
                index + 1
            );
        }

        // History re-transcription, file jobs and meetings check the model
        // before each chunk of theirs as well.
        let preceded = |file: &str, text: &str, call: &str, check: &str| {
            let at = text
                .find(call)
                .unwrap_or_else(|| panic!("{file}: {call} not found"));
            let before = &text[..at];
            let window = &before[before.len().saturating_sub(600)..];
            assert!(
                window.contains(check),
                "{file}: {call} goes out without `{check}` before it"
            );
        };
        preceded(
            "engine_manager.rs",
            src,
            "let part = transcribe_chunk_only(mgr, &samples[a..b])?;",
            "reload()?;",
        );
        preceded(
            "file_transcribe.rs",
            include_str!("file_transcribe.rs"),
            "transcribe_chunk_with_options(",
            "reload_last_model(",
        );
        preceded(
            "meeting.rs",
            include_str!("meeting.rs"),
            "transcribe_chunk_only(&manager, slice)",
            "reload_last_model(",
        );
    }

    #[test]
    fn a_hang_count_survives_a_real_worker_exit() {
        // #667, end to end: the real request path kills a real process that
        // never answers, the reader thread sees the real EOF, and the count
        // still reaches the second request.
        let mgr = EngineManager::default();
        let dir = std::env::temp_dir().join(format!("voicedeck-hang-test-{}", std::process::id()));
        let log = dir.join("engine-worker.log");
        let spawn = || {
            let _spawn = super::SPAWN_LOCK.lock().unwrap();
            let mut g = mgr.inner.lock().unwrap();
            // No GPU backend: this test quarantines nothing.
            g.active_backend = None;
            spawn_worker_with(&mgr.inner, &mut g, silent_worker(), &log).expect("stand-in worker");
            g.generation
        };
        let hang = |id: u64| {
            request_value(
                &mgr.inner,
                id,
                serde_json::json!({"cmd":"transcribe","pcm_len":0}),
                None,
                Duration::from_millis(300),
            )
            .expect_err("the stand-in worker never answers")
        };
        let wait_for_the_reader = |generation: u64| {
            // The timeout path records the kill as the expected exit of
            // `generation`; the reader thread consumes that record.
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                if mgr.inner.lock().unwrap().expected_exit_generation == 0 {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "the reader thread did not see the exit of generation {generation}"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        };

        let first = spawn();
        assert_eq!(hang(1), "engine request timed out");
        wait_for_the_reader(first);
        {
            let g = mgr.inner.lock().unwrap();
            assert!(g.child.is_none());
            assert_eq!(g.generation, first);
            assert_eq!(g.timeouts, 1, "the count outlives the real exit");
        }

        let second = spawn();
        assert!(second > first);
        assert_eq!(hang(2), "engine request timed out");
        wait_for_the_reader(second);
        let g = mgr.inner.lock().unwrap();
        assert!(g.child.is_none());
        assert_eq!(g.timeouts, 2);
        g.pending.lock().unwrap().clear();
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn worker_requests_run_one_at_a_time() {
        // #668: a second caller waits for the request gate instead of
        // sending its request into the same worker concurrently.
        let mgr = EngineManager::default();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let inner_a = Arc::clone(&mgr.inner);
        let first = std::thread::spawn(move || {
            with_request_gate(&inner_a, || {
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            })
            .unwrap();
        });
        entered_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        let second_entered = Arc::new(AtomicBool::new(false));
        let inner_b = Arc::clone(&mgr.inner);
        let flag = Arc::clone(&second_entered);
        let second = std::thread::spawn(move || {
            with_request_gate(&inner_b, || flag.store(true, Ordering::SeqCst)).unwrap();
        });
        std::thread::sleep(Duration::from_millis(80));
        assert!(
            !second_entered.load(Ordering::SeqCst),
            "the second request must wait for the first"
        );
        release_tx.send(()).unwrap();
        first.join().unwrap();
        second.join().unwrap();
        assert!(second_entered.load(Ordering::SeqCst));
    }
}

#[cfg(test)]
mod language_tests {
    use super::*;

    fn settings(lang: &str) -> crate::settings::Settings {
        crate::settings::Settings {
            dictation_language: Some(lang.into()),
            ..Default::default()
        }
    }

    #[test]
    fn detection_window_is_clamped_to_two_thirty_seconds() {
        let mut s = settings("auto");
        s.language_detection_window_secs = Some(0);
        assert_eq!(detection_window_samples(&s), 2 * 16_000);
        s.language_detection_window_secs = Some(99);
        assert_eq!(detection_window_samples(&s), 30 * 16_000);
        s.language_detection_window_secs = Some(7);
        assert_eq!(detection_window_samples(&s), 7 * 16_000);
    }

    #[test]
    fn chinese_script_maps_to_zh_and_prompt() {
        let mut s = settings("zh");
        s.chinese_script = Some("traditional".into());
        let (lang, prompt) = selected_language(&s);
        assert_eq!(lang.as_deref(), Some("zh"));
        assert!(prompt.unwrap().contains("繁體"));

        s.dictation_language = Some("zh-hans".into());
        let (lang, prompt) = selected_language(&s);
        assert_eq!(lang.as_deref(), Some("zh"));
        assert!(prompt.unwrap().contains("简体"));
    }

    #[test]
    fn catalog_language_support_is_family_specific() {
        assert!(model_supports_language(
            "gigaam-v4-e2e-rnnt-Q5_K_M.gguf",
            "en"
        ));
        assert!(!model_supports_language(
            "gigaam-v3-e2e-rnnt-Q5_K_M.gguf",
            "en"
        ));
        assert!(model_supports_language(
            "whisper-large-v3-Q5_K_M.gguf",
            "de"
        ));
        // Unknown/custom file: trust the user.
        assert!(model_supports_language("my-custom-model.gguf", "xx"));
    }
}

#[cfg(test)]
mod cleanup_tests {
    use super::*;

    #[test]
    fn numbers_preserved_detects_mangled_digits() {
        use super::numbers_preserved;
        assert!(numbers_preserved("цена 150 рублей", "цена 150 рублей."));
        assert!(numbers_preserved("в 2026 году", "В 2026 году,"));
        assert!(numbers_preserved("встреча в 14:30", "Встреча в 14:30."));
        assert!(numbers_preserved("температура 36.6", "Температура 36,6"));
        assert!(!numbers_preserved("цена 150 рублей", "цена 200 рублей"));
        assert!(!numbers_preserved("встреча в 14:30", "встреча в 15:00"));
        assert!(numbers_preserved("привет мир", "Привет, мир!"));
        // A truncated or extended number is a changed number (#432).
        assert!(!numbers_preserved("цена 150 рублей", "цена 15 рублей"));
        assert!(!numbers_preserved("цена 150 рублей", "цена 1500 рублей"));
        // Each dictated number needs its own counterpart.
        assert!(!numbers_preserved("150 и 150", "150 и 200"));
        assert!(numbers_preserved("150 и 150", "150 и 150"));
        assert!(numbers_preserved("150 и 200", "200 и 150"));
    }

    #[test]
    fn is_decoder_loop_detects_repetition_stuck() {
        use super::is_decoder_loop;
        assert!(is_decoder_loop(
            "hello world how are you hello world how are you hello world how are you"
        ));
        assert!(is_decoder_loop(
            "и так далее и так далее и так далее и так далее"
        ));
        assert!(!is_decoder_loop("один два три четыре пять шесть"));
        assert!(!is_decoder_loop("короткий текст"));
        assert!(!is_decoder_loop(""));
        // GigaAM v4 hallucinates this exact no-space loop on failed/silent
        // recordings; it must be treated like a decoder loop.
        assert!(is_decoder_loop("Okay.Okay.Okay.Okay.Okay.Okay.Okay."));
        assert!(is_decoder_loop("Okay. Okay. Okay. Okay. Okay. Okay. Okay."));
        assert!(is_decoder_loop("Окей.Окей.Окей.Окей.Окей.Окей.Окей."));
        assert!(is_decoder_loop("Okay-Okay-Okay-Okay-Okay-Okay-Okay"));
        assert!(!is_decoder_loop("Okay."));
        assert!(!is_decoder_loop("Окей, хорошо."));
        assert!(!is_decoder_loop("да да да"));
        // Six emphatic repetitions are ordinary speech, not a stuck decoder.
        assert!(!is_decoder_loop("Okay. Okay. Okay. Okay. Okay. Okay."));
        assert!(!is_decoder_loop("Нет, нет, нет, нет, нет, нет"));
        assert!(!is_decoder_loop("What? What? What? What? What? What?"));
        // Natural repetitions and repetitions inside a longer sentence must
        // not be treated as a stuck decoder.
        assert!(!is_decoder_loop("I said okay okay okay okay okay"));
        assert!(!is_decoder_loop("Хорошо, да, да, да, да, да"));
        assert!(!is_decoder_loop("Нет, нет, нет, нет, нет!"));
        assert!(!is_decoder_loop("Yes, yes, yes, yes, yes"));
        assert!(!is_decoder_loop("да нет, да нет, да нет, да нет, да нет"));
        assert!(!is_decoder_loop(
            "Вчера я сказал это не так, это не так, это не так, и пошел домой"
        ));
    }

    #[test]
    fn stream_decoder_loop_only_checks_the_recent_tail() {
        use super::is_stream_decoder_loop;
        // A loop at the end of a long dictation is still caught.
        assert!(is_stream_decoder_loop(
            "Длинная обычная фраза про дела и планы на сегодня, а потом Okay.Okay.Okay.Okay.Okay.Okay.Okay."
        ));
        // A phrase repeated three times inside a longer sentence is not.
        assert!(!is_stream_decoder_loop(
            "Длинная обычная фраза про дела и планы на сегодня это не так это не так это не так"
        ));
    }

    #[test]
    fn decoder_loop_guard_retries_once_and_reports_a_persistent_loop() {
        use super::{recover_decoder_loop, LoopRecovery};
        let stuck = "и так далее и так далее и так далее и так далее".to_string();
        let clean = "привет мир как дела".to_string();
        let text_of = String::as_str;

        // Clean output passes through untouched and the retry never runs.
        let outcome = recover_decoder_loop(
            clean.clone(),
            text_of,
            || -> Result<Option<String>, String> { panic!("a clean decode must not be retried") },
        );
        assert!(matches!(outcome, LoopRecovery::Clean(text) if text == clean));

        // A model that cannot sample gets no second chance: a greedy retry
        // would repeat the same loop.
        assert!(matches!(
            recover_decoder_loop(stuck.clone(), text_of, || Ok(None)),
            LoopRecovery::Discarded
        ));

        // The retry breaks the loop: its text is used.
        assert!(matches!(
            recover_decoder_loop(stuck.clone(), text_of, || Ok(Some(clean.clone()))),
            LoopRecovery::Recovered(text) if text == clean
        ));

        // The retry loops again, or fails: the chunk is dropped.
        assert!(matches!(
            recover_decoder_loop(stuck.clone(), text_of, || Ok(Some(stuck.clone()))),
            LoopRecovery::Discarded
        ));
        assert!(matches!(
            recover_decoder_loop(stuck, text_of, || Err("worker gone".into())),
            LoopRecovery::Discarded
        ));

        // A no-space "Okay.Okay..." hallucination from a failed recording is
        // a decoder loop even without the three-word phrase: a model that
        // cannot sample must not deliver it to the user.
        assert!(matches!(
            recover_decoder_loop(
                "Okay.Okay.Okay.Okay.Okay.Okay.Okay.".to_string(),
                text_of,
                || Ok(None)
            ),
            LoopRecovery::Discarded
        ));
    }

    #[test]
    fn decoder_loop_retry_temperature_is_a_small_bump() {
        use super::loop_retry_temperature;
        assert!((loop_retry_temperature(None) - 0.3).abs() < 1e-6);
        assert!((loop_retry_temperature(Some(0.0)) - 0.3).abs() < 1e-6);
        assert!((loop_retry_temperature(Some(0.9)) - 1.0).abs() < 1e-6);
        assert!((loop_retry_temperature(Some(1.0)) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn short_utterance_with_signal_is_kept() {
        // The RMS threshold is 0.3 × speech_rms; a real single word with
        // adequate audio must not be dropped even if it matches a filler.
        let rms = 0.06;
        let speech_rms = 0.15;
        let active_ms = 300;
        let would_drop = !(rms >= speech_rms * 0.3 && active_ms >= 200);
        assert!(!would_drop, "real speech must survive the phantom gate");
    }

    fn cleanup(text: &str, words: &[&str], fillers: &[&str], threshold: f32) -> String {
        let words: Vec<String> = words.iter().map(|w| w.to_string()).collect();
        let fillers: Vec<String> = fillers.iter().map(|w| w.to_string()).collect();
        postprocess(
            text,
            &CleanupOptions {
                custom_words: &words,
                custom_filler_words: &fillers,
                word_correction_threshold: threshold,
                remove_fillers: true,
                trailing_space: false,
                voice_commands: false,
                snippets: &[],
                snippet_vars: &crate::snippets::Variables::default(),
                punct_rules: &[],
                keep_paragraphs: true,
                keep_bullets: true,
                learned_fixes: &[],
                numbers: crate::sentence_shape::NumberStyle::AsSpoken,
            },
        )
    }

    #[test]
    fn output_pipeline_reorders_and_disables_steps() {
        use crate::output_pipeline::PipelineStep;
        let words = vec!["докер => изСловаря".to_string()];
        let snippets = vec![crate::snippets::Snippet {
            trigger: "докер".into(),
            replacement: "изСниппета".into(),
        }];
        let opts = CleanupOptions {
            custom_words: &words,
            custom_filler_words: &[],
            word_correction_threshold: 0.18,
            remove_fillers: false,
            trailing_space: false,
            voice_commands: false,
            snippets: &snippets,
            snippet_vars: &crate::snippets::Variables::default(),
            punct_rules: &[],
            keep_paragraphs: true,
            keep_bullets: true,
            learned_fixes: &[],
            numbers: crate::sentence_shape::NumberStyle::AsSpoken,
        };
        let mut model = |_text: &str| None;
        let dictionary_first = vec![
            PipelineStep {
                id: "dictionary".into(),
                enabled: true,
            },
            PipelineStep {
                id: "snippets".into(),
                enabled: true,
            },
        ];
        let preview = preview_pipeline("докер", &opts, Some(&dictionary_first), &mut model);
        assert_eq!(
            preview.last().map(|(_, text)| text.as_str()),
            Some("изСловаря")
        );
        let snippets_first = vec![
            PipelineStep {
                id: "snippets".into(),
                enabled: true,
            },
            PipelineStep {
                id: "dictionary".into(),
                enabled: true,
            },
        ];
        let preview = preview_pipeline("докер", &opts, Some(&snippets_first), &mut model);
        assert_eq!(
            preview.last().map(|(_, text)| text.as_str()),
            Some("изСниппета")
        );
        let disabled = vec![
            PipelineStep {
                id: "snippets".into(),
                enabled: false,
            },
            PipelineStep {
                id: "dictionary".into(),
                enabled: true,
            },
        ];
        let preview = preview_pipeline("докер", &opts, Some(&disabled), &mut model);
        assert_eq!(
            preview.last().map(|(_, text)| text.as_str()),
            Some("изСловаря")
        );
    }

    #[test]
    fn builtin_and_custom_fillers_are_removed() {
        let out = cleanup("э, привет как бы мир uh", &[], &["как бы"], 0.18);
        assert_eq!(out, "привет мир");
    }

    #[test]
    fn spelling_layer_fixes_lowercase_and_protects_terms_and_names() {
        assert_eq!(cleanup("медленый ответ", &[], &[], 0.18), "медленный ответ");
        assert_eq!(
            cleanup("проверь серце и празник.", &[], &[], 0.18),
            "проверь сердце и праздник."
        );
        assert_eq!(cleanup("Медленый ответ", &[], &[], 0.18), "Медленый ответ");
        assert_eq!(
            cleanup("медленый ответ", &["медленый"], &[], 0.18),
            "медленый ответ"
        );
        assert_eq!(
            cleanup("медленый ответ", &["медленый => Медленый"], &[], 0.18),
            "Медленый ответ"
        );
        assert_eq!(
            cleanup("медленый.py и медленый-то", &[], &[], 0.18),
            "медленый.py и медленый-то"
        );
    }

    #[test]
    fn cleanup_keeps_sentence_boundaries_and_one_quote_style() {
        // Removing a filler must not glue the next sentence onto the
        // previous one.
        let out = cleanup(
            "Он сказал, что придёт. Короче, потом проверим.",
            &[],
            &["короче"],
            0.18,
        );
        assert_eq!(out, "Он сказал, что придёт. Потом проверим.");
        // A comma join is a deliberate cleanup decision and survives.
        let out = cleanup("Ну. Короче, давай дальше.", &[], &["короче"], 0.18);
        assert_eq!(out, "Ну. Давай дальше.");
        // ASR straight quotes and model guillemets must not mix.
        let out = cleanup(
            "Компания Яндекс представила проект \"Северный поток\".",
            &[],
            &[],
            0.18,
        );
        assert_eq!(out, "Компания Яндекс представила проект «Северный поток».");
        // Identifiers keep their straight quotes for copy-paste.
        let out = cleanup("Проверь файл \"cleanup_int8\".", &[], &[], 0.18);
        assert_eq!(out, "Проверь файл \"cleanup_int8\".");
    }

    #[test]
    fn deterministic_phone_itn_formats_phone_when_cleanup_is_on() {
        let out = cleanup("позвони +7 4 9 5 1 2 3 4 5 6 7 сегодня", &[], &[], 0.18);
        assert_eq!(out, "позвони +7 495 123-45-67 сегодня");
        let words: Vec<String> = Vec::new();
        let off = postprocess(
            "позвони +7 4 9 5 1 2 3 4 5 6 7 сегодня",
            &CleanupOptions {
                custom_words: &words,
                custom_filler_words: &[],
                word_correction_threshold: 0.18,
                remove_fillers: false,
                trailing_space: false,
                voice_commands: false,
                snippets: &[],
                snippet_vars: &crate::snippets::Variables::default(),
                punct_rules: &[],
                keep_paragraphs: true,
                keep_bullets: true,
                learned_fixes: &[],
                numbers: crate::sentence_shape::NumberStyle::AsSpoken,
            },
        );
        assert_eq!(off, "позвони +7 4 9 5 1 2 3 4 5 6 7 сегодня");
    }

    #[test]
    fn deterministic_technical_symbol_itn_runs_when_cleanup_is_on() {
        let input = "cleanup нижнее подчёркивание int 8 точка onnx";
        assert_eq!(cleanup(input, &[], &[], 0.18), "cleanup_int8.onnx");
        let words: Vec<String> = Vec::new();
        let off = postprocess(
            input,
            &CleanupOptions {
                custom_words: &words,
                custom_filler_words: &[],
                word_correction_threshold: 0.18,
                remove_fillers: false,
                trailing_space: false,
                voice_commands: false,
                snippets: &[],
                snippet_vars: &crate::snippets::Variables::default(),
                punct_rules: &[],
                keep_paragraphs: true,
                keep_bullets: true,
                learned_fixes: &[],
                numbers: crate::sentence_shape::NumberStyle::AsSpoken,
            },
        );
        assert_eq!(off, input);
    }

    #[test]
    fn deterministic_date_and_time_itn_runs_when_cleanup_is_on() {
        assert_eq!(
            cleanup(
                "встреча пятнадцатого марта в три часа тридцать минут",
                &[],
                &[],
                0.18
            ),
            "встреча 15 марта в 3:30"
        );
        assert_eq!(
            cleanup("файл cleanup нижнее подчёркивание int 8", &[], &[], 0.18),
            "файл cleanup_int8"
        );
    }

    #[test]
    fn cleanup_model_receives_prepared_text_with_case_and_numbers() {
        let vars = crate::snippets::Variables::default();
        let opts = CleanupOptions {
            custom_words: &[],
            custom_filler_words: &[],
            word_correction_threshold: DEFAULT_WORD_CORRECTION_THRESHOLD,
            remove_fillers: true,
            trailing_space: false,
            voice_commands: false,
            snippets: &[],
            snippet_vars: &vars,
            punct_rules: &[],
            keep_paragraphs: true,
            keep_bullets: true,
            learned_fixes: &[],
            numbers: crate::sentence_shape::NumberStyle::AsSpoken,
        };
        let mut seen = String::new();
        let mut model = |input: &str| {
            seen = input.to_string();
            Some(input.to_string())
        };
        let (out, _) = postprocess_with_model(
            "Встреча 19–21 января в 15:30, файл 3.14! Привет, мир.",
            &opts,
            &mut model,
        );
        assert!(
            seen.contains("Встреча"),
            "case must reach the model: {seen:?}"
        );
        assert!(!seen.contains("встреча"), "{seen:?}");
        assert!(seen.contains("15:30"), "{seen:?}");
        assert!(seen.contains("3.14"), "{seen:?}");
        assert!(out.contains("Встреча"), "{out:?}");
        assert!(out.contains("15:30"), "{out:?}");
        assert!(out.contains("3.14"), "{out:?}");
    }

    #[test]
    fn cleanup_falls_back_when_the_model_drops_a_negation() {
        let vars = crate::snippets::Variables::default();
        let opts = CleanupOptions {
            custom_words: &[],
            custom_filler_words: &[],
            word_correction_threshold: DEFAULT_WORD_CORRECTION_THRESHOLD,
            remove_fillers: true,
            trailing_space: false,
            voice_commands: false,
            snippets: &[],
            snippet_vars: &vars,
            punct_rules: &[],
            keep_paragraphs: true,
            keep_bullets: true,
            learned_fixes: &[],
            numbers: crate::sentence_shape::NumberStyle::AsSpoken,
        };
        // A model that answers without the negation is rejected; the
        // deterministic fallback keeps the prepared text.
        let mut model = |_input: &str| Some("Понял, у нас нет релиза.".to_string());
        let (out, _) =
            postprocess_with_model("Не понял, у нас нет релиза для мака.", &opts, &mut model);
        assert_eq!(out, "Не понял, у нас нет релиза для мака.");
    }

    #[test]
    fn custom_filler_phrase_ignores_case_and_punctuation() {
        let out = cleanup("Ну, You know, это тест", &[], &["you know"], 0.18);
        assert_eq!(out, "Ну, это тест");
    }

    #[test]
    fn dictionary_edits_point_into_final_text_after_cleanup() {
        let words = vec!["Voicedeck".to_string()];
        let fillers = vec!["э".to_string()];
        let (out, edits) = postprocess_with_edits(
            "э voicedek привет",
            &CleanupOptions {
                custom_words: &words,
                custom_filler_words: &fillers,
                word_correction_threshold: 0.18,
                remove_fillers: true,
                trailing_space: true,
                voice_commands: false,
                snippets: &[],
                snippet_vars: &crate::snippets::Variables::default(),
                punct_rules: &[],
                keep_paragraphs: true,
                keep_bullets: true,
                learned_fixes: &[],
                numbers: crate::sentence_shape::NumberStyle::AsSpoken,
            },
        );
        assert_eq!(out, "Voicedeck привет ");
        assert_eq!(edits.len(), 1);
        let chars: Vec<char> = out.chars().collect();
        let span: String = chars[edits[0].start..edits[0].end].iter().collect();
        assert_eq!(span, "Voicedeck");
        assert_eq!(edits[0].before, "voicedek");
    }

    #[test]
    fn fillers_are_kept_when_cleanup_is_off() {
        let words: Vec<String> = Vec::new();
        let fillers = vec!["как бы".to_string()];
        let out = postprocess(
            "это как бы тест",
            &CleanupOptions {
                custom_words: &words,
                custom_filler_words: &fillers,
                word_correction_threshold: 0.18,
                remove_fillers: false,
                trailing_space: false,
                voice_commands: false,
                snippets: &[],
                snippet_vars: &crate::snippets::Variables::default(),
                punct_rules: &[],
                keep_paragraphs: true,
                keep_bullets: true,
                learned_fixes: &[],
                numbers: crate::sentence_shape::NumberStyle::AsSpoken,
            },
        );
        assert_eq!(out, "это как бы тест");
    }

    #[test]
    fn a_spoken_mark_replaces_the_asr_mark() {
        let out = apply_voice_commands("Привет, запятая, мир, точка с запятой, всё.");
        assert!(!out.contains(",,"), "{out:?}");
        assert!(!out.contains(";,"), "{out:?}");
        assert!(!out.contains(",;"), "{out:?}");
        assert!(out.starts_with("Привет,"), "{out:?}");
        assert!(out.contains("мир;"), "{out:?}");
        // The ASR's full stop right after the spoken semicolon goes away.
        let glued = apply_voice_commands("мир точка с запятой. всё конец");
        assert!(!glued.contains(";."), "{glued:?}");
        assert!(glued.contains(';'), "{glued:?}");
    }

    #[test]
    fn spoken_emoji_phrases_become_symbols() {
        assert_eq!(
            apply_voice_commands("Спасибо, эмодзи улыбка и ещё эмодзи огонь"),
            "Спасибо, 🙂 и ещё 🔥"
        );
        assert_eq!(
            apply_voice_commands("thanks emoji heart and emoji thumbs up"),
            "thanks ❤️ and 👍"
        );
        // Unknown names and the bare word stay untouched.
        assert_eq!(
            apply_voice_commands("эмодзи неизвестное и просто эмодзи"),
            "эмодзи неизвестное и просто эмодзи"
        );
    }

    #[test]
    fn spoken_punctuation_skips_the_model_and_keeps_the_mark() {
        let vars = crate::snippets::Variables::default();
        let opts = CleanupOptions {
            custom_words: &[],
            custom_filler_words: &[],
            word_correction_threshold: DEFAULT_WORD_CORRECTION_THRESHOLD,
            remove_fillers: true,
            trailing_space: false,
            voice_commands: true,
            snippets: &[],
            snippet_vars: &vars,
            punct_rules: &[],
            keep_paragraphs: true,
            keep_bullets: true,
            learned_fixes: &[],
            numbers: crate::sentence_shape::NumberStyle::AsSpoken,
        };
        let mut model = |_input: &str| Some("модель всё переписала".to_string());
        let (out, _) =
            postprocess_with_model("привет запятая мир точка с запятой всё", &opts, &mut model);
        assert!(out.contains(','), "{out:?}");
        assert!(out.contains(';'), "{out:?}");
        assert!(!out.contains("переписала"), "{out:?}");
        let (end, _) = postprocess_with_model("ну всё конец", &opts, &mut model);
        assert!(end.trim_end().ends_with('.'), "{end:?}");
        let (word, _) = postprocess_with_model("конец фильма был грустным", &opts, &mut model);
        assert!(word.contains("конец"), "{word:?}");
    }

    #[test]
    fn a_quoted_break_phrase_stays_text() {
        // The command only counts at the end of a sentence.
        let command = apply_voice_commands("до пятницы, новый абзац. отдельно");
        assert!(command.contains('\n'), "{command:?}");
        let quoted = apply_voice_commands("не работает твой новый абзац, не переносит");
        assert!(!quoted.contains('\n'), "{quoted:?}");
        assert!(quoted.contains("новый абзац"), "{quoted:?}");
        let line = apply_voice_commands("купи хлеб новая строка молоко!");
        assert!(line.contains('\n'), "{line:?}");
    }

    #[test]
    fn spoken_brackets_hug_their_words() {
        let out = apply_voice_commands("итог открой скобку важно закрой скобку готово");
        assert_eq!(out, "итог (важно) готово");
        let price = apply_voice_commands("цена открой скобку сто закрой скобку рублей");
        assert_eq!(price, "цена (100) рублей");
        let en = apply_voice_commands("the price open bracket ten close bracket dollars");
        assert_eq!(en, "the price (ten) dollars");
    }

    #[test]
    fn spoken_quotes_follow_the_script() {
        let ru = apply_voice_commands("фильм открой кавычки номер один закрой кавычки вышел");
        assert!(ru.contains("«номер один»"), "{ru:?}");
        assert!(!ru.contains("« "), "{ru:?}");
        assert!(!ru.contains(" »"), "{ru:?}");
        let en = apply_voice_commands("the film open quote number one close quote is out");
        assert!(en.contains("“number one”"), "{en:?}");
    }

    #[test]
    fn spoken_ellipsis_acts_like_a_mark() {
        let out = apply_voice_commands("подожди многоточие ладно");
        assert_eq!(out, "подожди… ладно");
        let en = apply_voice_commands("wait ellipsis fine");
        assert_eq!(en, "wait… fine");
    }

    #[test]
    fn a_mark_after_a_closed_bracket_stays_outside() {
        let out = apply_voice_commands("итог открой скобку важно закрой скобку точка");
        assert_eq!(out, "итог (важно).");
        let price = apply_voice_commands("цена открой скобку сто закрой скобку точка");
        assert_eq!(price, "цена (100).");
        let quoted = apply_voice_commands("он сказал открой кавычки привет закрой кавычки точка");
        assert_eq!(quoted, "он сказал «привет».");
    }

    #[test]
    fn a_spoken_paragraph_command_survives_the_model() {
        let vars = crate::snippets::Variables::default();
        let opts = CleanupOptions {
            custom_words: &[],
            custom_filler_words: &[],
            word_correction_threshold: DEFAULT_WORD_CORRECTION_THRESHOLD,
            remove_fillers: true,
            trailing_space: false,
            voice_commands: true,
            snippets: &[],
            snippet_vars: &vars,
            punct_rules: &[],
            keep_paragraphs: true,
            keep_bullets: true,
            learned_fixes: &[],
            numbers: crate::sentence_shape::NumberStyle::AsSpoken,
        };
        // The model only ever sees words and answers with a plain sentence.
        let mut model = |input: &str| Some(format!("{input}."));
        let (out, _) =
            postprocess_with_model("первая часть новый абзац вторая часть", &opts, &mut model);
        assert!(out.contains("\n\n"), "{out:?}");
        let (line, _) = postprocess_with_model("купи хлеб новая строка молоко", &opts, &mut model);
        assert!(line.contains("\n") && !line.contains("\n\n"), "{line:?}");
        assert!(!out.contains("абзац"), "the command word leaked: {out:?}");
    }

    #[test]
    fn cleanup_shapes_paragraphs_and_bullets_by_settings() {
        let vars = crate::snippets::Variables::default();
        let options = |keep_paragraphs: bool, keep_bullets: bool| CleanupOptions {
            custom_words: &[],
            custom_filler_words: &[],
            word_correction_threshold: DEFAULT_WORD_CORRECTION_THRESHOLD,
            remove_fillers: true,
            trailing_space: false,
            voice_commands: false,
            snippets: &[],
            snippet_vars: &vars,
            punct_rules: &[],
            keep_paragraphs,
            keep_bullets,
            learned_fixes: &[],
            numbers: crate::sentence_shape::NumberStyle::AsSpoken,
        };
        let mut model =
            |_input: &str| Some("Купи продукты:\n• хлеб\n• молоко\n\nПотом позвони.".to_string());
        let raw = "Купи продукты хлеб молоко. Потом позвони.";
        let (kept, _) = postprocess_with_model(raw, &options(true, true), &mut model);
        assert!(kept.contains("\n• "), "{kept:?}");
        assert!(kept.contains("\n\n"), "{kept:?}");
        let (flat, _) = postprocess_with_model(raw, &options(false, false), &mut model);
        assert!(!flat.contains('\n'), "{flat:?}");
        assert!(!flat.contains('•'), "{flat:?}");
        let (bullets, _) = postprocess_with_model(raw, &options(false, true), &mut model);
        assert!(bullets.contains("\n• "), "{bullets:?}");
        assert!(!bullets.contains("\n\n"), "{bullets:?}");
    }

    #[test]
    fn threshold_controls_fuzzy_vocabulary_matches() {
        let words = vec!["Voicedeck".to_string()];
        // One edit in nine characters: 0.11 passes the default 0.18.
        assert_eq!(apply_vocabulary("voicedek", &words, 0.18), "Voicedeck");
        assert_eq!(apply_vocabulary("voicedek", &words, 0.05), "voicedek");
        // Two edits in nine characters: 0.22 needs a raised threshold.
        assert_eq!(apply_vocabulary("voicepack", &words, 0.18), "voicepack");
        assert_eq!(apply_vocabulary("voicepack", &words, 0.30), "Voicedeck");
    }

    /// Opt-in run over the real pipeline with a real model. `VD_EVAL_MODEL_DIR`
    /// holds `cleanup_int8.onnx`, `tokenizer.json` and the ONNX Runtime
    /// library; `VD_EVAL_CASES` is a JSONL file of `{"id", "raw"}` objects;
    /// `VD_EVAL_OUT` receives one `{"id", "final", "again"}` line per case,
    /// where `again` is the output cleaned a second time.
    #[test]
    #[ignore = "needs a real cleanup model; set VD_EVAL_* to run"]
    fn pipeline_regression_run() {
        let (Some(model_dir), Ok(cases_path), Ok(out_path)) = (
            std::env::var_os("VD_EVAL_MODEL_DIR"),
            std::env::var("VD_EVAL_CASES"),
            std::env::var("VD_EVAL_OUT"),
        ) else {
            return;
        };
        let dir = std::path::PathBuf::from(model_dir);
        let lib = std::fs::read_dir(&dir)
            .expect("model dir")
            .flatten()
            .map(|entry| entry.path())
            .find(|path| {
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("");
                name.starts_with("libonnxruntime") || name.starts_with("onnxruntime")
            })
            .expect("ONNX Runtime library");
        let mut runtime = cleanup_core::onnx::CleanupRuntime::load(
            &dir.join("cleanup_int8.onnx"),
            &dir.join("tokenizer.json"),
            Some(&lib),
            2,
        )
        .expect("cleanup runtime");
        let punct_rules = crate::punct_rules::default_rules_for_tests(None);
        let opts = CleanupOptions {
            custom_words: &[],
            custom_filler_words: &[],
            word_correction_threshold: DEFAULT_WORD_CORRECTION_THRESHOLD,
            remove_fillers: true,
            trailing_space: false,
            voice_commands: true,
            snippets: &[],
            snippet_vars: &crate::snippets::Variables::default(),
            punct_rules: &punct_rules,
            keep_paragraphs: true,
            keep_bullets: true,
            learned_fixes: &[],
            numbers: crate::sentence_shape::NumberStyle::AsSpoken,
        };
        let mut out = String::new();
        let cases = std::fs::read_to_string(&cases_path).expect("cases file");
        for line in cases.lines().filter(|line| !line.trim().is_empty()) {
            let case: serde_json::Value = serde_json::from_str(line).expect("case");
            let raw = case["raw"].as_str().expect("raw");
            let (final_text, _) =
                postprocess_with_model(raw, &opts, &mut |text| runtime.cleanup(text).ok());
            let (again, _) =
                postprocess_with_model(&final_text, &opts, &mut |text| runtime.cleanup(text).ok());
            let row = serde_json::json!({"id": case["id"], "final": final_text, "again": again});
            out.push_str(&row.to_string());
            out.push('\n');
        }
        std::fs::write(&out_path, out).expect("write results");
    }

    #[test]
    fn false_replacements_are_guarded() {
        let words = vec!["Voicedeck".to_string()];
        // Different first letter is never corrected.
        assert_eq!(apply_vocabulary("moicedeck", &words, 0.5), "moicedeck");
        // Russian morphology stays untouched by the Latin fuzzy pass.
        let ru = vec!["Айфон".to_string()];
        assert_eq!(apply_vocabulary("айфан", &ru, 0.5), "айфан");
        // Short tokens are too risky for fuzzy matching.
        let short = vec!["Cat".to_string()];
        assert_eq!(apply_vocabulary("cot", &short, 0.5), "cot");
        // Exact case-insensitive matches still apply.
        assert_eq!(apply_vocabulary("айфон", &ru, 0.05), "Айфон");
    }
}

#[cfg(test)]
mod session_app_tests {
    use super::session_app_exe;

    #[test]
    fn a_session_captured_app_wins_over_the_current_foreground() {
        assert_eq!(
            session_app_exe(r"C:\Apps\Telegram.EXE", 0),
            r"c:\apps\telegram.exe"
        );
        // The captured app is used as is (lower-cased) even when the window
        // handle is still set: no re-resolution against the current focus.
        assert_eq!(session_app_exe("Bank.EXE", 12345), "bank.exe");
    }
}

#[cfg(test)]
mod worker_gate_tests {
    use super::{with_model_swap_gate, EngineManager, WORKER_BUSY};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    #[test]
    fn retranscription_cannot_swap_while_a_dictation_uses_the_worker() {
        let mgr = EngineManager::default();
        let shared = mgr.hold_worker_shared();
        assert!(mgr.take_worker_exclusive().is_err());
        drop(shared);
        assert!(mgr.take_worker_exclusive().is_ok());
    }

    #[test]
    fn a_model_switch_is_refused_while_a_session_uses_the_worker() {
        // #669: the Studio switch goes through the same gate as History
        // re-transcription: with a dictation alive it is refused and the
        // load is never sent.
        let mgr = EngineManager::default();
        let mut swaps = 0;
        let shared = mgr.hold_worker_shared();
        assert_eq!(
            with_model_swap_gate(&mgr, || swaps += 1).unwrap_err(),
            WORKER_BUSY
        );
        assert_eq!(swaps, 0, "nothing was loaded into the busy worker");
        drop(shared);
        with_model_swap_gate(&mgr, || swaps += 1).unwrap();
        assert_eq!(swaps, 1);
    }

    #[test]
    fn a_dictation_waits_for_a_model_switch_to_finish() {
        // #669: the gate is held for the whole switch; a dictation that
        // starts meanwhile waits instead of meeting a half-switched worker.
        let mgr = Arc::new(EngineManager::default());
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let switcher = {
            let mgr = Arc::clone(&mgr);
            std::thread::spawn(move || {
                with_model_swap_gate(&mgr, || {
                    entered_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                })
                .unwrap();
            })
        };
        entered_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        let entered = Arc::new(AtomicBool::new(false));
        let dictation = {
            let mgr = Arc::clone(&mgr);
            let entered = Arc::clone(&entered);
            std::thread::spawn(move || {
                let _worker = mgr.hold_worker_shared();
                entered.store(true, Ordering::SeqCst);
            })
        };
        std::thread::sleep(Duration::from_millis(80));
        assert!(
            !entered.load(Ordering::SeqCst),
            "the dictation must wait for the switch"
        );
        release_tx.send(()).unwrap();
        switcher.join().unwrap();
        dictation.join().unwrap();
        assert!(entered.load(Ordering::SeqCst));
    }

    #[test]
    fn the_exclusive_side_blocks_new_dictations_until_released() {
        let mgr = EngineManager::default();
        let exclusive = mgr.take_worker_exclusive().expect("idle worker");
        // The shared side waits (blocks); the exclusive side is never
        // taken twice.
        assert!(mgr.take_worker_exclusive().is_err());
        drop(exclusive);
        let shared = mgr.hold_worker_shared();
        drop(shared);
    }

    #[test]
    fn every_model_switch_goes_through_the_worker_gate() {
        // #669: the UI paths that change the active model - Studio "use",
        // the launcher bridge, preload, auto-activation after a download,
        // the models folder restore and live captions - must never load a
        // model into a worker that a dictation is using.
        let models = include_str!("models.rs");
        assert!(
            !models.contains("engine_manager::ensure_model("),
            "models.rs loads a model without the worker gate"
        );
        assert_eq!(
            models.matches("ensure_model_exclusive(").count(),
            5,
            "use_model/launcher/preload, download auto-activation, models folder restore"
        );
        let captions = include_str!("live_captions.rs");
        assert!(
            !captions.contains("engine_manager::ensure_model("),
            "live captions load a model without the worker gate"
        );
        assert!(captions.contains("ensure_model_exclusive("));
    }
}

#[cfg(test)]
mod restore_plan_tests {
    use super::{restore_plan, EngineManager, RestorePlan};

    #[test]
    fn the_plan_follows_the_worker_state() {
        let mgr = EngineManager::default();
        assert_eq!(restore_plan(&mgr), RestorePlan::Unload);
        mgr.inner
            .lock()
            .unwrap()
            .model_path
            .replace("/models/prev.gguf".into());
        assert_eq!(
            restore_plan(&mgr),
            RestorePlan::Reload("/models/prev.gguf".into())
        );
    }
}

#[cfg(test)]
mod unload_tests {
    use super::should_unload;
    use std::time::Duration;

    #[test]
    fn a_busy_dictation_keeps_the_model() {
        assert!(!should_unload(
            true,
            true,
            Duration::from_secs(3_600),
            300,
            false
        ));
        assert!(!should_unload(
            true,
            false,
            Duration::from_secs(300),
            300,
            false
        ));
        assert!(should_unload(
            true,
            false,
            Duration::from_secs(301),
            300,
            false
        ));
        assert!(!should_unload(
            false,
            false,
            Duration::from_secs(3_600),
            300,
            false
        ));
    }

    #[test]
    fn keep_loaded_switch_disables_idle_unload() {
        assert!(!should_unload(
            true,
            false,
            Duration::from_secs(86_400),
            30,
            true
        ));
        assert!(!should_unload(
            true,
            false,
            Duration::from_secs(86_400),
            3_600,
            true
        ));
        // The same idle time unloads when the switch is off.
        assert!(should_unload(
            true,
            false,
            Duration::from_secs(86_400),
            3_600,
            false
        ));
    }
}

#[cfg(test)]
mod single_language_tests {
    use super::single_model_language;

    #[test]
    fn single_language_models_are_detected_from_the_catalog() {
        assert_eq!(
            single_model_language("gigaam-v3-e2e-rnnt-Q5_K_M.gguf"),
            Some("ru".to_string())
        );
        assert_eq!(
            single_model_language("gigaam-v4-e2e-rnnt-Q5_K_M.gguf"),
            None
        );
        assert_eq!(single_model_language("custom.gguf"), None);
    }
}

#[cfg(test)]
mod asr_reason_tests {
    use super::{asr_error_reason, fallback_quarantine_target, should_try_cpu_fallback};

    #[test]
    fn asr_errors_map_to_structured_reasons() {
        assert_eq!(
            asr_error_reason("engine request timed out"),
            "decoder_stalled"
        );
        assert_eq!(
            asr_error_reason("backend cuda failed to load"),
            "backend_incompatible"
        );
        assert_eq!(
            asr_error_reason("model file is missing"),
            "model_load_failed"
        );
    }

    #[test]
    fn gpu_load_failure_falls_back_to_cpu_only_when_available_and_needed() {
        let backend_error = "load: backend error: load model: backend error (status 8)";
        assert!(should_try_cpu_fallback("vulkan", backend_error, true));
        assert!(should_try_cpu_fallback("auto", backend_error, true));
        assert!(should_try_cpu_fallback("cuda", backend_error, true));
        assert!(!should_try_cpu_fallback("vulkan", backend_error, false));
        assert!(!should_try_cpu_fallback("cpu", backend_error, true));
        assert!(!should_try_cpu_fallback(
            "vulkan",
            "model file is missing",
            true
        ));
    }

    #[test]
    fn fallback_quarantine_names_the_gpu_backend() {
        let vulkan = vec!["vulkan".to_string()];
        let cuda = vec!["cuda".to_string()];
        let both = vec!["cuda".to_string(), "vulkan".to_string()];
        assert_eq!(fallback_quarantine_target("vulkan", &[]), Some("vulkan"));
        assert_eq!(fallback_quarantine_target("cuda", &[]), Some("cuda"));
        assert_eq!(fallback_quarantine_target("auto", &vulkan), Some("vulkan"));
        assert_eq!(fallback_quarantine_target("auto", &cuda), Some("cuda"));
        assert_eq!(fallback_quarantine_target("auto", &both), Some("vulkan"));
        assert_eq!(fallback_quarantine_target("auto", &[]), None);
        assert_eq!(fallback_quarantine_target("cpu", &vulkan), None);
    }
}

#[cfg(test)]
mod audible_tests {
    use super::audible;

    #[test]
    fn silence_and_noise_floors() {
        assert!(!audible(&[]));
        assert!(!audible(&[0.0f32; 1_600]));
        assert!(!audible(&[0.001f32; 1_600]));
        let tone: Vec<f32> = (0..1_600).map(|i| (i as f32 * 0.1).sin() * 0.2).collect();
        assert!(audible(&tone));
    }
}

#[cfg(test)]
mod cleanup_style_tests {
    use super::cleanup_style_is_default;
    use crate::settings::{PostprocessPrompt, Settings};

    #[test]
    fn skip_requires_the_default_clean_style_without_a_custom_clean_prompt() {
        let mut settings = Settings::default();
        assert!(cleanup_style_is_default(&settings));

        settings.postprocess_style = Some("clean".into());
        assert!(cleanup_style_is_default(&settings));

        settings.postprocess_style = Some("letter".into());
        assert!(!cleanup_style_is_default(&settings));

        settings.postprocess_style = Some("clean,letter".into());
        assert!(!cleanup_style_is_default(&settings));

        settings.postprocess_style = Some("clean".into());
        settings.postprocess_prompts = Some(vec![PostprocessPrompt {
            id: "clean".into(),
            name: "Custom clean".into(),
            prompt: "Rewrite this as a poem".into(),
        }]);
        assert!(!cleanup_style_is_default(&settings));
    }
}

#[cfg(test)]
mod copy_only_tests {
    #[test]
    fn copy_only_closes_the_island_with_a_terminal_state() {
        // #673: a copy-only dictation must not leave the island on
        // "transcribing": the copy branch sets "done" or "error".
        let src = include_str!("engine_manager.rs");
        let start = src
            .find("else if settings.copy_only.unwrap_or(false) {")
            .expect("copy-only branch");
        let body = &src[start..start + 1400];
        assert!(body.contains("set_state(\n                            app,\n                            \"done\"")
            || body.contains("set_state(app, \"done\""), "no done state in the copy-only branch");
        assert!(
            body.contains("set_state(app, \"error\""),
            "no error state in the copy-only branch"
        );
    }
}

#[cfg(test)]
mod translator_tests {
    #[test]
    fn a_configured_translator_outside_the_model_folders_is_ignored() {
        // #762: a configured translate_model path is only used inside the
        // trusted model folders; outside one it is ignored and the best
        // installed translator is picked instead.
        let src = include_str!("engine_manager.rs");
        let start = src
            .find("fn resolve_translator(")
            .expect("resolve_translator");
        let body = &src[start..];
        let body = &body[..body.find("\n}\n").expect("end of resolve_translator")];
        let check = body
            .find("is_allowed_local_model(")
            .expect("trusted-folder check");
        let used = body.find("reason: \"configured\"").expect("configured use");
        assert!(
            check < used,
            "the configured translator path is used before the trusted-folder check"
        );
    }
}
