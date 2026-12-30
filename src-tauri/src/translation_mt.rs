//! Local neural machine translation through the optional CTranslate2 worker.
//!
//! The worker (`translate-worker.exe`) and the models are installed as runtime
//! components. When they are absent this module returns `None` and the caller
//! keeps the existing Whisper/LLM fallback.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

const OPUS_DIR: &str = "mt/opus-mt-ru-en";
const M2M_DIR: &str = "mt/m2m100";
const NLLB_DIR: &str = "mt/nllb";

struct Worker {
    child: Arc<Mutex<Child>>,
    stdin: ChildStdin,
    lines: Receiver<String>,
    engine: String,
    dir: PathBuf,
}

impl Worker {
    fn kill(&self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Run `work` under a hard deadline. If it does not finish, kill the worker so
/// a blocked stdin write or a hung translate call cannot leave the process
/// alive behind the global mutex.
fn with_deadline<T>(
    child: Arc<Mutex<Child>>,
    deadline: Duration,
    work: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let (tx, rx) = mpsc::channel();
    let killer = Arc::clone(&child);
    let watchdog = std::thread::spawn(move || {
        if rx.recv_timeout(deadline).is_err() {
            if let Ok(mut child) = killer.lock() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    });
    let result = work();
    let _ = tx.send(());
    let _ = watchdog.join();
    result
}

static WORKER: Mutex<Option<Worker>> = Mutex::new(None);
/// Serializes translations so the worker slot is held only for spawn/take/
/// return, not for the whole text (audit 0.1.113, M11).
static TRANSLATE_LOCK: Mutex<()> = Mutex::new(());

/// Kill the optional MT worker on application shutdown.
pub(crate) fn shutdown() {
    // Do not block exit on a long translation: if the worker is busy it dies
    // on stdin EOF when the process exits (audit 0.1.113).
    match TRANSLATE_LOCK.try_lock() {
        Ok(_serial) => {
            if let Ok(mut guard) = WORKER.lock() {
                if let Some(worker) = guard.take() {
                    worker.kill();
                }
            }
        }
        Err(_) => log::warn!("local MT: worker busy at shutdown; it exits on stdin EOF"),
    }
}

fn runtime_root() -> Option<PathBuf> {
    crate::paths::runtime_dir()
}

fn mt_root() -> Option<PathBuf> {
    runtime_root().map(|p| p.join("mt"))
}

fn worker_exe() -> Option<PathBuf> {
    #[cfg(windows)]
    let name = "translate-worker.exe";
    #[cfg(target_os = "macos")]
    let name = "translate-worker-macos";
    #[cfg(not(any(windows, target_os = "macos")))]
    let name = "translate-worker";
    mt_root().map(|p| p.join("worker").join(name))
}

fn model_dir(rel: &str) -> Option<PathBuf> {
    runtime_root().map(|p| p.join(rel))
}

fn opus_pair() -> Option<(String, String)> {
    let dir = model_dir(OPUS_DIR)?;
    let raw = std::fs::read_to_string(dir.join("pair.json")).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    Some((
        v["source"].as_str()?.to_ascii_lowercase(),
        v["target"].as_str()?.to_ascii_lowercase(),
    ))
}

/// True when at least one local MT package is installed. Used by the AI
/// readiness check before a translation command is attempted.
pub(crate) fn has_model() -> bool {
    worker_exe().map(|path| path.is_file()).unwrap_or(false)
        && (model_ready(OPUS_DIR) || model_ready(M2M_DIR) || model_ready(NLLB_DIR))
}

fn model_ready(rel: &str) -> bool {
    model_dir(rel)
        .map(|d| d.join("model.bin").is_file())
        .unwrap_or(false)
}

/// Pick the smallest installed model that can handle the pair.
fn pick(source: &str, target: &str) -> Option<(&'static str, PathBuf)> {
    if worker_exe().map(|p| !p.is_file()).unwrap_or(true) {
        return None;
    }
    let source = source.to_ascii_lowercase();
    let target = target.to_ascii_lowercase();
    if model_ready(OPUS_DIR) {
        if let Some((s, t)) = opus_pair() {
            // A one-way model may only see its exact source language; "auto"
            // must never be routed to RU→EN for an unknown language.
            if s == source && t == target {
                return Some(("opus", model_dir(OPUS_DIR)?));
            }
        }
    }
    if model_ready(M2M_DIR) && !source.is_empty() && source != "auto" {
        return Some(("m2m100", model_dir(M2M_DIR)?));
    }
    if model_ready(NLLB_DIR) && !source.is_empty() && source != "auto" {
        return Some(("nllb", model_dir(NLLB_DIR)?));
    }
    None
}

fn spawn(engine: &str, dir: &PathBuf) -> Result<Worker, String> {
    let exe = worker_exe().ok_or_else(|| "platform data directory is not available".to_string())?;
    {
        // The worker runs with the user's rights and receives every text we
        // translate: an installer hash must still match the file on disk.
        let expected = crate::runtime_packages::translate_worker_sha256();
        let found = crate::hash::sha256_file(&exe)
            .map_err(|e| format!("translate worker integrity check failed: {e}"))?;
        if !found.eq_ignore_ascii_case(expected) {
            log::error!("local MT: translate worker hash mismatch");
            return Err(
                "translate worker was modified; reinstall the local translation engine in Components"
                    .into(),
            );
        }
    }
    let mut cmd = Command::new(&exe);
    cmd.arg(dir)
        .arg(engine)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("spawn {}: {e}", exe.display()))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| "worker stdin missing".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "worker stdout missing".to_string())?;
    let (tx, lines) = mpsc::channel();
    std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let child = Arc::new(Mutex::new(child));
    let worker = Worker {
        child: Arc::clone(&child),
        stdin,
        lines,
        engine: engine.to_string(),
        dir: dir.clone(),
    };
    let ready = with_deadline(child, Duration::from_secs(60), || {
        worker
            .lines
            .recv_timeout(Duration::from_secs(60))
            .map_err(|_| "worker handshake timed out".to_string())
    });
    let ready = match ready {
        Ok(line) => line,
        Err(e) => {
            worker.kill();
            return Err(e);
        }
    };
    if !ready.contains("\"ready\":true") {
        worker.kill();
        return Err(format!("worker did not become ready: {}", ready.trim()));
    }
    Ok(worker)
}

fn request(worker: &mut Worker, text: &str, source: &str, target: &str) -> Result<String, String> {
    let line = json!({"text": text, "source": source, "target": target}).to_string();
    let child = Arc::clone(&worker.child);
    let response = with_deadline(child, Duration::from_secs(50), || {
        worker
            .stdin
            .write_all(line.as_bytes())
            .and_then(|_| worker.stdin.write_all(b"\n"))
            .and_then(|_| worker.stdin.flush())
            .map_err(|e| format!("worker write: {e}"))?;
        worker
            .lines
            .recv_timeout(Duration::from_secs(45))
            .map_err(|_| "worker response timed out".to_string())
    })?;
    let v: Value = serde_json::from_str(response.trim())
        .map_err(|e| format!("worker response: {e}: {}", response.trim()))?;
    if v["ok"].as_bool() != Some(true) {
        return Err(v["error"]
            .as_str()
            .unwrap_or("translation failed")
            .to_string());
    }
    Ok(v["text"].as_str().unwrap_or("").trim().to_string())
}

/// Translate locally. Returns `None` when no MT component is installed or the
/// worker fails, so callers can fall back without surfacing an error.
pub fn translate(text: &str, source: &str, target: &str) -> Option<String> {
    if text.trim().is_empty() || source.eq_ignore_ascii_case(target) {
        return None;
    }
    if source.is_empty() || source.eq_ignore_ascii_case("auto") {
        log::warn!("local MT: source language unknown; refusing one-way model routing");
        return None;
    }
    let (engine, dir) = pick(source, target)?;
    // Serialize translations, but hold the worker slot only while checking,
    // spawning and returning the worker (audit 0.1.113, M11).
    let _serial = TRANSLATE_LOCK.lock().ok()?;
    let mut owned = match WORKER.lock() {
        Ok(mut slot) => slot.take(),
        Err(_) => return None,
    };
    let needs_spawn = owned
        .as_ref()
        .map(|w| w.engine != engine || w.dir != dir)
        .unwrap_or(true);
    if needs_spawn {
        if let Some(old) = owned.take() {
            old.kill();
        }
        match spawn(engine, &dir) {
            Ok(w) => owned = Some(w),
            Err(e) => {
                log::warn!("local MT: {e}");
                return None;
            }
        }
    }
    let outcome = match owned.as_mut() {
        Some(w) => run_translation(w, text, source, target),
        None => Err("local MT: worker unavailable".into()),
    };
    let result = match outcome {
        Ok(out) if !out.trim().is_empty() => {
            log::info!("local MT: {} -> {} via {engine}", source, target);
            Some(out)
        }
        Ok(_) => None,
        Err(e) => {
            log::warn!("local MT: {e}");
            if let Some(w) = owned.take() {
                w.kill();
            }
            None
        }
    };
    if let Some(w) = owned {
        if let Ok(mut slot) = WORKER.lock() {
            *slot = Some(w);
        }
    }
    result
}

fn run_translation(
    worker: &mut Worker,
    text: &str,
    source: &str,
    target: &str,
) -> Result<String, String> {
    // Preserve line structure (paragraphs, lists, Markdown): translate each
    // non-empty line separately and keep the original newlines.
    let mut out = String::new();
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        out.push_str(&request(worker, line, source, target)?);
    }
    Ok(out)
}

/// Explicit local translation (used by tests and future CLI/plugins).
#[tauri::command]
pub fn mt_translate(text: String, source: String, target: String) -> Option<String> {
    translate(&text, &source, &target)
}
