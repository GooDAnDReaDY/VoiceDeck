//! `voicedeck --doctor`: checks subsystems and reports issues.
//! Runs standalone (no GUI) — usable in CI and from a terminal.
//!
//! Facts about the machine are gathered ([`collect`]) separately from the
//! verdict drawn from them ([`evaluate`]), so the checks can be exercised
//! in tests without audio hardware.

use std::fmt::Display;
use std::path::{Path, PathBuf};

/// What the checks need to know about this machine.
pub struct DoctorInput {
    /// Capture inputs reported by the audio backend, or the enumeration
    /// error on a machine without a working audio server.
    pub microphones: Result<Vec<String>, String>,
    /// Log directory; the check creates it.
    pub logs_dir: PathBuf,
    /// `settings.json` in the app-data directory; `None` without a data home.
    pub settings_path: Option<PathBuf>,
    /// Local LLM root (`runtime/llm`); `None` without a data home.
    pub llm_root: Option<PathBuf>,
}

pub fn run() {
    let (lines, code) = evaluate(&collect());
    for line in lines {
        println!("{line}");
    }
    if code != 0 {
        std::process::exit(code);
    }
}

/// Gathers the facts from this machine. Every location is resolved the way
/// the app itself resolves it, not relative to the logs directory.
fn collect() -> DoctorInput {
    DoctorInput {
        microphones: list_microphones(),
        logs_dir: crate::paths::logs_dir(),
        settings_path: settings_path(),
        llm_root: crate::local_llm::root().ok(),
    }
}

/// The capture inputs the audio layer records from. Without a working audio
/// server the backend error is kept: that is not the same as "no microphone".
fn list_microphones() -> Result<Vec<String>, String> {
    crate::audio_manager::list_mics_blocking()
        .map(|mics| mics.into_iter().map(|mic| mic.name).collect())
}

/// `settings.json`, where the app persists its settings.
fn settings_path() -> Option<PathBuf> {
    crate::paths::app_data_dir().map(|dir| dir.join("settings.json"))
}

/// Judges collected facts: the full report and the exit code it implies.
/// Reads only the paths named in `input` and touches no hardware.
pub fn evaluate(input: &DoctorInput) -> (Vec<String>, i32) {
    let mut lines = vec![
        "VoiceDeck doctor".to_string(),
        "==================".to_string(),
    ];
    let mut issues = 0;
    for finding in [
        // 1. Audio devices
        check_microphones(&input.microphones),
        // 2. Logs directory
        check_logs(&input.logs_dir),
        // 3. Settings JSON
        check_settings(input.settings_path.as_deref()),
        // 4. Local LLM runtime
        check_llm_runtime(input.llm_root.as_deref()),
    ] {
        issues += usize::from(finding.failed);
        lines.push(finding.line);
    }

    lines.push("==================".to_string());
    if issues > 0 {
        lines.push(format!("{issues} issue(s) found"));
        (lines, 1)
    } else {
        lines.push("All checks passed".to_string());
        (lines, 0)
    }
}

/// Capture inputs only: the CPU/GPU compute list is not a microphone list.
fn check_microphones(microphones: &Result<Vec<String>, String>) -> Finding {
    match microphones {
        Ok(mics) if !mics.is_empty() => Finding::ok(format!("{} input device(s)", mics.len())),
        Ok(_) => Finding::fail("No input audio devices found"),
        Err(e) => Finding::fail(format!("No input audio devices: {e}")),
    }
}

fn check_logs(dir: &Path) -> Finding {
    if std::fs::create_dir_all(dir).is_ok() {
        Finding::ok(format!("Logs: {}", dir.display()))
    } else {
        Finding::fail(format!("Logs not writable: {}", dir.display()))
    }
}

/// Settings only exist after the first launch; a missing file is fine, a
/// broken one is not.
fn check_settings(path: Option<&Path>) -> Finding {
    let raw = match path.and_then(|path| std::fs::read_to_string(path).ok()) {
        Some(raw) => raw,
        None => return Finding::warn("No settings file yet"),
    };
    match serde_json::from_str::<serde_json::Value>(&raw) {
        Ok(v) => {
            let model = v.get("active_model").and_then(|m| m.as_str()).unwrap_or("");
            if Path::new(model).is_file() {
                Finding::ok(format!("Active model: {model}"))
            } else if model.is_empty() {
                Finding::warn("No active model")
            } else {
                Finding::warn(format!("Active model missing: {model}"))
            }
        }
        Err(e) => Finding::fail(format!("Settings parse: {e}")),
    }
}

/// The optional local LLM runtime lives in `runtime/llm/runtime`. Without it
/// only the LLM features are unavailable, so its absence is not an issue.
fn check_llm_runtime(root: Option<&Path>) -> Finding {
    match root.map(crate::local_llm::runtime_dir) {
        Some(dir) if dir.is_dir() => Finding::ok(format!("LLM runtime: {}", dir.display())),
        _ => Finding::info("LLM runtime not installed (optional)"),
    }
}

/// One report line and whether it counts as an issue.
struct Finding {
    line: String,
    failed: bool,
}

impl Finding {
    fn ok(text: impl Display) -> Self {
        Self::note(" OK ", text)
    }

    fn warn(text: impl Display) -> Self {
        Self::note("WARN", text)
    }

    fn info(text: impl Display) -> Self {
        Self::note("INFO", text)
    }

    fn fail(text: impl Display) -> Self {
        Self {
            line: format!("[FAIL] {text}"),
            failed: true,
        }
    }

    fn note(tag: &str, text: impl Display) -> Self {
        Self {
            line: format!("[{tag}] {text}"),
            failed: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    /// A fresh directory under the temp dir, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("vd-doctor-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("scratch directory");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// An installed machine under `home`, laid out like the real data home:
    /// logs under `VoiceDeck/logs`, settings in the app-data directory and
    /// the LLM runtime under `VoiceDeck/runtime/llm`. One microphone.
    fn installed(home: &Path) -> DoctorInput {
        DoctorInput {
            microphones: Ok(vec!["Fake Microphone".to_string()]),
            logs_dir: home.join("VoiceDeck").join("logs"),
            settings_path: Some(
                home.join("com.goodandready.voicedeck")
                    .join("settings.json"),
            ),
            llm_root: Some(home.join("VoiceDeck").join("runtime").join("llm")),
        }
    }

    fn has(lines: &[String], line: impl AsRef<str>) -> bool {
        lines.iter().any(|other| other == line.as_ref())
    }

    #[test]
    fn healthy_install_passes() {
        let home = Scratch::new("healthy");
        let model = home.path().join("model.gguf");
        std::fs::write(&model, b"gguf").unwrap();
        let input = installed(home.path());
        let data = input.settings_path.as_deref().unwrap().parent().unwrap();
        std::fs::create_dir_all(data).unwrap();
        let active_model = serde_json::to_string(&model).unwrap();
        std::fs::write(
            data.join("settings.json"),
            format!(r#"{{"active_model":{active_model}}}"#),
        )
        .unwrap();
        let runtime = crate::local_llm::runtime_dir(input.llm_root.as_deref().unwrap());
        std::fs::create_dir_all(&runtime).unwrap();

        let (lines, code) = evaluate(&input);

        assert_eq!(code, 0);
        assert_eq!(lines.first().unwrap(), "VoiceDeck doctor");
        assert!(has(&lines, "[ OK ] 1 input device(s)"));
        assert!(has(
            &lines,
            format!("[ OK ] Logs: {}", input.logs_dir.display())
        ));
        assert!(has(
            &lines,
            format!("[ OK ] Active model: {}", model.display())
        ));
        assert!(has(
            &lines,
            format!("[ OK ] LLM runtime: {}", runtime.display())
        ));
        assert_eq!(lines.last().unwrap(), "All checks passed");
    }

    #[test]
    fn missing_settings_and_runtime_do_not_fail() {
        // Settings appear on first launch and the LLM runtime is optional.
        let home = Scratch::new("missing");
        let (lines, code) = evaluate(&installed(home.path()));

        assert!(has(&lines, "[WARN] No settings file yet"));
        assert!(has(&lines, "[INFO] LLM runtime not installed (optional)"));
        assert_eq!(code, 0);
        assert_eq!(lines.last().unwrap(), "All checks passed");
    }

    #[test]
    fn files_beside_the_logs_do_not_count_as_installed() {
        // The app never reads settings or a runtime from next to its logs.
        let home = Scratch::new("beside-logs");
        let beside_logs = home.path().join("VoiceDeck");
        std::fs::create_dir_all(beside_logs.join("llama.cpp")).unwrap();
        std::fs::write(beside_logs.join("settings.json"), "{}").unwrap();

        let (lines, _) = evaluate(&installed(home.path()));

        assert!(has(&lines, "[WARN] No settings file yet"));
        assert!(has(&lines, "[INFO] LLM runtime not installed (optional)"));
    }

    #[test]
    fn data_is_looked_up_where_the_app_keeps_it() {
        // Settings live in the app-data directory and the LLM runtime under
        // the runtime directory — siblings of the logs root, not its parent.
        let settings = settings_path().expect("platform data directory");
        assert_eq!(settings.file_name(), Some(OsStr::new("settings.json")));
        assert_eq!(settings.parent(), crate::paths::app_data_dir().as_deref());
        assert_ne!(settings.parent(), crate::paths::logs_dir().parent());

        let root = crate::local_llm::root().expect("platform data directory");
        assert_eq!(root.file_name(), Some(OsStr::new("llm")));
        assert_eq!(root.parent(), crate::paths::runtime_dir().as_deref());
        assert_ne!(root.parent(), crate::paths::logs_dir().parent());
    }

    #[test]
    fn microphones_come_from_the_capture_list() {
        let home = Scratch::new("microphones");
        let mut input = installed(home.path());

        let (lines, _) = evaluate(&input);
        assert!(has(&lines, "[ OK ] 1 input device(s)"));

        input.microphones = Ok(vec!["Mic A".to_string(), "Mic B".to_string()]);
        let (lines, _) = evaluate(&input);
        assert!(has(&lines, "[ OK ] 2 input device(s)"));
    }

    #[test]
    fn no_microphone_fails_the_run() {
        let home = Scratch::new("no-microphone");
        let mut input = installed(home.path());
        input.microphones = Ok(Vec::new());

        let (lines, code) = evaluate(&input);

        assert!(has(&lines, "[FAIL] No input audio devices found"));
        assert_eq!(lines.last().unwrap(), "1 issue(s) found");
        assert_eq!(code, 1);
    }

    #[test]
    fn audio_backend_error_fails_the_run_instead_of_panicking() {
        // No audio server: the backend error is reported, not unwrapped.
        let home = Scratch::new("no-audio-server");
        let mut input = installed(home.path());
        input.microphones = Err("no audio server".to_string());

        let (lines, code) = evaluate(&input);

        assert!(has(
            &lines,
            "[FAIL] No input audio devices: no audio server"
        ));
        assert_eq!(code, 1);
    }

    #[test]
    fn active_model_is_read_from_settings() {
        let home = Scratch::new("active-model");
        let input = installed(home.path());
        let settings = input.settings_path.as_deref().unwrap();
        std::fs::create_dir_all(settings.parent().unwrap()).unwrap();

        std::fs::write(settings, r#"{"active_model":"missing.gguf"}"#).unwrap();
        let (lines, code) = evaluate(&input);
        assert!(has(&lines, "[WARN] Active model missing: missing.gguf"));
        assert_eq!(code, 0);

        std::fs::write(settings, "{}").unwrap();
        let (lines, code) = evaluate(&input);
        assert!(has(&lines, "[WARN] No active model"));
        assert_eq!(code, 0);

        std::fs::write(settings, "{").unwrap();
        let (lines, code) = evaluate(&input);
        assert!(lines
            .iter()
            .any(|line| line.starts_with("[FAIL] Settings parse: ")));
        assert_eq!(code, 1);
    }

    #[test]
    fn unwritable_logs_fail_the_run() {
        let home = Scratch::new("unwritable-logs");
        let input = installed(home.path());
        // A file where the directory should be cannot be created.
        std::fs::create_dir_all(input.logs_dir.parent().unwrap()).unwrap();
        std::fs::write(&input.logs_dir, b"not a directory").unwrap();

        let (lines, code) = evaluate(&input);

        assert!(has(
            &lines,
            format!("[FAIL] Logs not writable: {}", input.logs_dir.display())
        ));
        assert_eq!(lines.last().unwrap(), "1 issue(s) found");
        assert_eq!(code, 1);
    }
}
