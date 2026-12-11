//! External post-transcription hook (#88).
//!
//! The user configures a command. It receives a JSON object on stdin and may
//! print replacement text on stdout. Failures, timeouts and empty output keep
//! the original transcript; the hook must never break dictation.

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Live hook processes: killed on app exit so an external command cannot
/// outlive the session that started it (audit).
static LIVE_HOOKS: Mutex<Vec<Arc<Mutex<Child>>>> = Mutex::new(Vec::new());

const MAX_OUTPUT: u64 = 1024 * 1024;
const DEFAULT_TIMEOUT_MS: u64 = 5_000;

/// Hook stderr may contain the dictated text (many scripts include the input
/// in error messages). Log only its size unless the user explicitly opts in.
fn stderr_log_line(stderr: &str, verbose: bool) -> String {
    if verbose {
        format!(
            "hook: stderr ({} bytes): {}",
            stderr.len(),
            stderr.chars().take(500).collect::<String>()
        )
    } else {
        format!(
            "hook: stderr ({} bytes; set VOICEDECK_HOOK_STDERR=1 for content)",
            stderr.len()
        )
    }
}

pub struct HookOutput {
    pub text: String,
    pub source_text: Option<String>,
}

/// Kill every running hook process (app shutdown).
pub fn kill_all() {
    if let Ok(list) = LIVE_HOOKS.lock() {
        for child in list.iter() {
            if let Ok(mut c) = child.lock() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }
}

pub fn apply(
    settings: &crate::settings::Settings,
    text: &str,
    source_text: &str,
    language: Option<&str>,
    model: &str,
) -> Option<HookOutput> {
    let command = settings
        .post_transcript_hook
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())?;
    let timeout_ms = settings
        .post_transcript_hook_timeout_ms
        .unwrap_or(DEFAULT_TIMEOUT_MS as u32)
        .clamp(500, 30_000) as u64;
    let (program, args) = match split_command(command) {
        Ok(v) => v,
        Err(e) => {
            log::warn!("hook: {e}");
            return None;
        }
    };

    let (app_exe, window) = crate::app_modes::foreground_app();
    let input = serde_json::json!({
        "text": text,
        "source_text": source_text,
        "language": language.unwrap_or("auto"),
        "model": model,
        "app": app_exe,
        "window": window,
        "timestamp": SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    });
    let started = Instant::now();
    let child = match Command::new(&program)
        .args(&args)
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("VOICEDECK_HOOK", "1")
        .spawn()
    {
        Ok(child) => child,
        Err(e) => {
            log::warn!("hook: cannot start {program}: {e}");
            return None;
        }
    };
    let child = {
        let shared = Arc::new(Mutex::new(child));
        if let Ok(mut list) = LIVE_HOOKS.lock() {
            list.push(Arc::clone(&shared));
        }
        shared
    };

    // Write stdin from a separate thread: a hook that writes more than the
    // pipe buffer to stdout/stderr before reading stdin would otherwise
    // deadlock the dictation thread. The writer is detached; if the child is
    // killed, the pipe closes and the write fails safely.
    let input_bytes = input.to_string().into_bytes();
    let stdin_pipe = child.lock().ok().and_then(|mut c| c.stdin.take());
    let _stdin_writer = stdin_pipe.map(|mut stdin| {
        std::thread::spawn(move || {
            if let Err(e) = stdin.write_all(&input_bytes) {
                log::warn!("hook: stdin: {e}");
            }
        })
    });

    let (mut stdout, mut stderr) = match child.lock() {
        Ok(mut c) => (c.stdout.take(), c.stderr.take()),
        Err(_) => (None, None),
    };
    let (out_tx, out_rx) = std::sync::mpsc::channel();
    let (err_tx, err_rx) = std::sync::mpsc::channel();
    if let Some(pipe) = stdout.take() {
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let _ = pipe.take(MAX_OUTPUT + 1).read_to_end(&mut out);
            let _ = out_tx.send(out);
        });
    }
    if let Some(pipe) = stderr.take() {
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let _ = pipe.take(64 * 1024).read_to_end(&mut out);
            let _ = err_tx.send(out);
        });
    }

    let deadline = started + Duration::from_millis(timeout_ms);
    let status = loop {
        let poll = child.lock().ok().map(|mut c| c.try_wait());
        match poll {
            Some(Ok(Some(status))) => break Some(status),
            Some(Ok(None)) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Some(Ok(None)) => {
                if let Ok(mut c) = child.lock() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
                log::warn!("hook: timed out after {timeout_ms} ms");
                break None;
            }
            Some(Err(e)) => {
                if let Ok(mut c) = child.lock() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
                log::warn!("hook: wait: {e}");
                break None;
            }
            None => {
                log::warn!("hook: wait: state lock poisoned");
                break None;
            }
        }
    };
    if let Ok(mut list) = LIVE_HOOKS.lock() {
        list.retain(|c| !Arc::ptr_eq(c, &child));
    }

    // Do not join the reader threads unconditionally: a grandchild that
    // inherited stdout/stderr can keep the pipe open after the parent exits.
    let drain = Duration::from_millis(500);
    let out = out_rx.recv_timeout(drain).unwrap_or_default();
    let err = err_rx.recv_timeout(drain).unwrap_or_default();
    // Control characters must not reach the log (audit).
    let stderr = String::from_utf8_lossy(&err)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>();
    let stderr = stderr.split_whitespace().collect::<Vec<_>>().join(" ");
    let stderr = stderr.trim();
    if !stderr.is_empty() {
        let verbose = std::env::var("VOICEDECK_HOOK_STDERR")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        log::warn!("{}", stderr_log_line(stderr, verbose));
    }
    let status = status?;
    if !status.success() {
        log::warn!("hook: exited with {status}");
        return None;
    }
    if out.len() as u64 > MAX_OUTPUT {
        log::warn!("hook: output exceeds {MAX_OUTPUT} bytes; ignored");
        return None;
    }
    let raw = String::from_utf8_lossy(&out).trim().to_string();
    if raw.is_empty() {
        return None;
    }
    // JSON form: {"text": "...", "source_text": "..."}; otherwise raw text.
    if raw.starts_with('{') {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(text) = v.get("text").and_then(|x| x.as_str()) {
                let text = text.trim().to_string();
                if text.is_empty() {
                    return None;
                }
                return Some(HookOutput {
                    text,
                    source_text: v
                        .get("source_text")
                        .and_then(|x| x.as_str())
                        .map(str::trim)
                        .filter(|x| !x.is_empty())
                        .map(str::to_string),
                });
            }
            log::warn!("hook: JSON output has no text field; keeping transcript");
            return None;
        }
    }
    log::info!("hook: replaced transcript ({} chars)", raw.chars().count());
    Some(HookOutput {
        text: raw,
        source_text: None,
    })
}

/// Split a user command without invoking a shell. Quotes group arguments;
/// backslashes are preserved so Windows paths work.
fn split_command(line: &str) -> Result<(String, Vec<String>), String> {
    let mut parts: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in line.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => current.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                }
            }
            None => current.push(ch),
        }
    }
    if quote.is_some() {
        return Err("unterminated quote in hook command".into());
    }
    if !current.is_empty() {
        parts.push(current);
    }
    let mut iter = parts.into_iter();
    let program = iter.next().ok_or("hook command is empty")?;
    Ok((program, iter.collect()))
}

#[cfg(test)]
mod tests {
    use super::split_command;
    use super::stderr_log_line;

    #[test]
    fn hook_stderr_is_redacted_by_default() {
        let sample = "stderr redaction self-check";
        let line = stderr_log_line(sample, false);
        assert!(!line.contains(sample));
        assert!(line.contains("VOICEDECK_HOOK_STDERR=1"));
        assert!(stderr_log_line(sample, true).contains(sample));
    }

    #[test]
    fn splits_plain_arguments() {
        let (p, a) = split_command("python hook.py --flag value").unwrap();
        assert_eq!(p, "python");
        assert_eq!(a, ["hook.py", "--flag", "value"]);
    }

    #[test]
    fn keeps_quoted_windows_paths() {
        let (p, a) = split_command(r#""C:\Program Files\Hook\h.exe" --x"#).unwrap();
        assert_eq!(p, r"C:\Program Files\Hook\h.exe");
        assert_eq!(a, ["--x"]);
    }

    #[test]
    fn rejects_unterminated_quotes() {
        assert!(split_command("\"broken").is_err());
    }
}
