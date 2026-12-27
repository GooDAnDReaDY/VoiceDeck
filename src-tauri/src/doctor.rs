//! `voicedeck --doctor`: checks subsystems and reports issues.
//! Runs standalone (no GUI) — usable in CI and from a terminal.
//!
//! Facts about the machine are gathered ([`collect`]) separately from the
//! verdict drawn from them ([`evaluate`]), so the checks can be exercised
//! in tests without audio hardware.

use std::fmt::Display;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// Version of the machine-readable `--doctor --json` report.
pub const SCHEMA_VERSION: u32 = 1;
/// Informational budget for the background startup checks; the thread is
/// detached so GUI startup is never blocked by a slow audio probe.
pub const STARTUP_BUDGET_MS: u64 = 1500;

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
    /// Whether a GPU backend is quarantined right now (#405).
    pub gpu_quarantine: Option<crate::gpu_quarantine::Quarantine>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub id: &'static str,
    pub status: &'static str,
    pub message: String,
    pub fix_command: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct DoctorReport {
    pub schema_version: u32,
    pub ok: bool,
    pub checks: Vec<Check>,
}

pub fn run(json: bool) {
    let input = collect();
    let findings = findings(&input);
    let report = report_from(&findings);
    let code = if report.ok { 0 } else { 1 };
    if json {
        match serde_json::to_string_pretty(&report) {
            Ok(text) => write_stdout(&text),
            Err(_) => write_stdout(
                &serde_json::json!({"schema_version": 1, "ok": false, "checks": []}).to_string(),
            ),
        }
    } else {
        for line in format_lines(&findings) {
            write_stdout(&line);
        }
    }
    if code != 0 {
        std::process::exit(code);
    }
}

fn write_stdout(text: &str) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{text}");
}

/// Run the same checks in the background at startup and collapse failures
/// into one notice with the first actionable fix (#308). The microphone
/// probe is bounded by STARTUP_BUDGET_MS so a hung audio backend cannot
/// delay or suppress the notice. A timeout is not reported right away: the
/// audio server may still be waking up after login, so the probe runs once
/// more with a larger budget before the failure is published (#450).
pub fn spawn_startup_check(app: &tauri::AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let started = std::time::Instant::now();
        let microphones = match classify_probe(probe_microphones_bounded(STARTUP_BUDGET_MS)) {
            ProbeOutcome::Settled(result) => result,
            ProbeOutcome::TimedOut => {
                log::info!("doctor: microphone probe timed out at startup; checking again");
                std::thread::sleep(std::time::Duration::from_millis(STARTUP_RECHECK_DELAY_MS));
                let retry = probe_microphones_bounded(STARTUP_BUDGET_MS.saturating_mul(4));
                resolve_probe(retry)
            }
        };
        let input = collect_with_microphones(microphones);
        let findings = findings(&input);
        let report = report_from(&findings);
        let failed: Vec<&Check> = report
            .checks
            .iter()
            .filter(|check| check.status == "fail")
            .collect();
        if let Some(first) = failed.first() {
            // The notice is what the user reads: name the cause in the UI
            // language (#441); the technical line stays in the CLI report.
            let cause = match first.id {
                "audio.microphones" => crate::overlay::localized_message(
                    &app,
                    "Микрофон не найден — проверьте подключение и настройки звука",
                    "No working microphone — check the connection and system audio settings",
                ),
                _ => first.message.clone(),
            };
            let message = match &first.fix_command {
                Some(fix) => format!("{cause} — {fix}"),
                None => cause,
            };
            crate::notices::publish(
                &app,
                "doctor.problems",
                "error",
                &message,
                serde_json::json!({
                    "checks": failed.iter().map(|check| check.id).collect::<Vec<_>>(),
                }),
                0,
            );
        }
        let elapsed = started.elapsed().as_millis() as u64;
        if elapsed > STARTUP_BUDGET_MS {
            log::warn!("doctor: startup checks took {elapsed}ms (budget {STARTUP_BUDGET_MS}ms)");
        }
    });
}

/// Gathers the facts from this machine. Every location is resolved the way
/// the app itself resolves it, not relative to the logs directory.
fn collect() -> DoctorInput {
    collect_with_microphones(list_microphones())
}

fn collect_with_microphones(microphones: Result<Vec<String>, String>) -> DoctorInput {
    DoctorInput {
        microphones,
        logs_dir: crate::paths::logs_dir(),
        settings_path: settings_path(),
        llm_root: crate::local_llm::root().ok(),
        gpu_quarantine: crate::gpu_quarantine::load(),
    }
}

fn run_probe_bounded<F>(budget_ms: u64, probe: F) -> Result<Vec<String>, String>
where
    F: FnOnce() -> Result<Vec<String>, String> + Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(probe());
    });
    match rx.recv_timeout(std::time::Duration::from_millis(budget_ms)) {
        Ok(result) => result,
        Err(_) => Err(format!("{PROBE_TIMEOUT_PREFIX}{budget_ms} ms")),
    }
}

/// Start of the error a probe produces when it runs out of time.
const PROBE_TIMEOUT_PREFIX: &str = "audio device probe exceeded ";

fn probe_microphones_bounded(budget_ms: u64) -> Result<Vec<String>, String> {
    run_probe_bounded(budget_ms, list_microphones)
}

/// Pause before the second startup probe: long enough for an audio server
/// that is still starting after login (#450).
const STARTUP_RECHECK_DELAY_MS: u64 = 10_000;

/// What a bounded microphone probe came back with.
#[derive(Debug, PartialEq)]
enum ProbeOutcome {
    /// A device list or a backend error: a fact to report.
    Settled(Result<Vec<String>, String>),
    /// The probe ran out of time: not a fact about the machine yet.
    TimedOut,
}

fn classify_probe(probe: Result<Vec<String>, String>) -> ProbeOutcome {
    match probe {
        Err(error) if error.starts_with(PROBE_TIMEOUT_PREFIX) => ProbeOutcome::TimedOut,
        other => ProbeOutcome::Settled(other),
    }
}

/// The result of the second startup probe. A settled answer is used as is;
/// a second timeout is reported as the audio failure, with a message that
/// says the probe never answered (#450).
fn resolve_probe(retry: Result<Vec<String>, String>) -> Result<Vec<String>, String> {
    match classify_probe(retry) {
        ProbeOutcome::Settled(result) => result,
        ProbeOutcome::TimedOut => Err(format!(
            "{PROBE_TIMEOUT_PREFIX}{STARTUP_BUDGET_MS} ms twice; the audio server did not answer"
        )),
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

fn findings(input: &DoctorInput) -> Vec<Finding> {
    vec![
        // 1. Audio devices
        check_microphones(&input.microphones),
        // 2. Logs directory
        check_logs(&input.logs_dir),
        // 3. Settings JSON
        check_settings(input.settings_path.as_deref()),
        // 4. Local LLM runtime
        check_llm_runtime(input.llm_root.as_deref()),
        // 5. ASR backend quarantine (#405): a GPU crash downgraded the engine
        // to CPU until the app is updated or the state is reset.
        check_gpu_quarantine(input.gpu_quarantine.as_ref()),
    ]
}

/// Report the active quarantine with the exact reset path, so the CLI and the
/// startup checks can both see why dictation runs on CPU.
fn check_gpu_quarantine(state: Option<&crate::gpu_quarantine::Quarantine>) -> Finding {
    match state {
        None => Finding::ok("asr.backend", "ASR backend: no quarantine", None),
        // A warning, not a failure: dictation keeps working on CPU, the note
        // only explains why the GPU is not in use and how to bring it back.
        Some(state) => Finding::warn(
            "asr.backend",
            format!(
                "ASR backend {} quarantined since {}: {}",
                state.backend, state.since, state.reason
            ),
            "Run: voicedeck --reset-gpu-quarantine",
        ),
    }
}

fn report_from(findings: &[Finding]) -> DoctorReport {
    let checks: Vec<Check> = findings
        .iter()
        .map(|finding| Check {
            id: finding.id,
            status: finding.status,
            message: finding.message.clone(),
            fix_command: finding.fix.clone(),
        })
        .collect();
    DoctorReport {
        schema_version: SCHEMA_VERSION,
        ok: !checks.iter().any(|check| check.status == "fail"),
        checks,
    }
}

fn format_lines(findings: &[Finding]) -> Vec<String> {
    let mut lines = vec![
        "VoiceDeck doctor".to_string(),
        "==================".to_string(),
    ];
    let mut issues = 0;
    for finding in findings {
        issues += usize::from(finding.failed);
        lines.push(finding.line.clone());
    }
    lines.push("==================".to_string());
    if issues > 0 {
        lines.push(format!("{issues} issue(s) found"));
    } else {
        lines.push("All checks passed".to_string());
    }
    lines
}

/// Structured report for `--doctor --json`.
#[cfg_attr(not(test), allow(dead_code))]
pub fn report(input: &DoctorInput) -> DoctorReport {
    report_from(&findings(input))
}

/// Judges collected facts: the text report and the exit code it implies.
/// Reads only the paths named in `input` and touches no hardware.
#[cfg_attr(not(test), allow(dead_code))]
pub fn evaluate(input: &DoctorInput) -> (Vec<String>, i32) {
    let findings = findings(input);
    let code = if findings.iter().any(|finding| finding.failed) {
        1
    } else {
        0
    };
    (format_lines(&findings), code)
}

/// Capture inputs only: the CPU/GPU compute list is not a microphone list.
fn check_microphones(microphones: &Result<Vec<String>, String>) -> Finding {
    let fix =
        "Check the microphone connection and system audio settings, then run: voicedeck --doctor";
    match microphones {
        Ok(mics) if !mics.is_empty() => Finding::ok(
            "audio.microphones",
            format!("{} input device(s)", mics.len()),
            None,
        ),
        Ok(_) => Finding::fail("audio.microphones", "No input audio devices found", fix),
        Err(e) => Finding::fail(
            "audio.microphones",
            format!("No input audio devices: {e}"),
            fix,
        ),
    }
}

fn check_logs(dir: &Path) -> Finding {
    if std::fs::create_dir_all(dir).is_ok() {
        Finding::ok("storage.logs", format!("Logs: {}", dir.display()), None)
    } else {
        Finding::fail(
            "storage.logs",
            format!("Logs not writable: {}", dir.display()),
            "Make the VoiceDeck data directory writable and run: voicedeck --doctor",
        )
    }
}

/// Settings only exist after the first launch; a missing file is fine, a
/// broken one is not.
fn check_settings(path: Option<&Path>) -> Finding {
    let raw = match path {
        Some(path) => match std::fs::read_to_string(path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Finding::warn(
                    "settings.file",
                    "No settings file yet",
                    "Run VoiceDeck once and configure a model in Studio → Models",
                )
            }
            Err(e) => {
                return Finding::fail(
                    "settings.file",
                    format!("Settings unreadable: {e}"),
                    "Fix permissions or locking on settings.json, then run: voicedeck --doctor",
                )
            }
        },
        None => {
            return Finding::warn(
                "settings.file",
                "No settings file yet",
                "Run VoiceDeck once and configure a model in Studio → Models",
            )
        }
    };
    match serde_json::from_str::<serde_json::Value>(&raw) {
        Ok(v) => {
            let model = v.get("active_model").and_then(|m| m.as_str()).unwrap_or("");
            if Path::new(model).is_file() {
                Finding::ok("asr.model", format!("Active model: {model}"), None)
            } else if model.is_empty() {
                Finding::warn(
                    "asr.model",
                    "No active model",
                    "Select an active model in Studio → Models",
                )
            } else {
                Finding::warn(
                    "asr.model",
                    format!("Active model missing: {model}"),
                    "Select or download the active model again in Studio → Models",
                )
            }
        }
        Err(e) => Finding::fail(
            "settings.file",
            format!("Settings parse: {e}"),
            "Fix or remove the invalid settings.json",
        ),
    }
}

/// The optional local LLM runtime lives in `runtime/llm/runtime`. Without it
/// only the LLM features are unavailable, so its absence is not an issue.
fn check_llm_runtime(root: Option<&Path>) -> Finding {
    match root.map(crate::local_llm::runtime_dir) {
        Some(dir) if dir.is_dir() => Finding::ok(
            "llm.runtime",
            format!("LLM runtime: {}", dir.display()),
            None,
        ),
        _ => Finding::info("llm.runtime", "LLM runtime not installed (optional)"),
    }
}

/// One report line with structured metadata and whether it counts as an issue.
struct Finding {
    id: &'static str,
    status: &'static str,
    message: String,
    fix: Option<String>,
    line: String,
    failed: bool,
}

impl Finding {
    fn ok(id: &'static str, text: impl Display, fix: Option<&str>) -> Self {
        Self::note(id, "ok", " OK ", text, fix.map(str::to_string))
    }

    fn warn(id: &'static str, text: impl Display, fix: impl Into<String>) -> Self {
        Self::note(id, "warn", "WARN", text, Some(fix.into()))
    }

    fn info(id: &'static str, text: impl Display) -> Self {
        Self::note(id, "ok", "INFO", text, None)
    }

    fn fail(id: &'static str, text: impl Display, fix: impl Into<String>) -> Self {
        let message = text.to_string();
        Self {
            id,
            status: "fail",
            line: format!("[FAIL] {message}"),
            message,
            fix: Some(fix.into()),
            failed: true,
        }
    }

    fn note(
        id: &'static str,
        status: &'static str,
        tag: &str,
        text: impl Display,
        fix: Option<String>,
    ) -> Self {
        let message = text.to_string();
        Self {
            id,
            status,
            line: format!("[{tag}] {message}"),
            message,
            fix,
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
            gpu_quarantine: None,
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
    fn json_report_is_versioned_and_structured() {
        let home = Scratch::new("report");
        let report = report(&installed(home.path()));
        assert_eq!(report.schema_version, 1);
        assert!(report.checks.iter().all(|check| {
            matches!(check.status, "ok" | "warn" | "fail")
                && !check.id.is_empty()
                && !check.message.is_empty()
        }));
        let value = serde_json::to_value(&report).expect("json");
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["ok"], true);
        assert!(value["checks"][0].get("id").is_some());
        assert!(value["checks"][0].get("fix_command").is_some());
    }

    #[test]
    fn failed_checks_carry_a_fix_command() {
        let home = Scratch::new("broken-report");
        let mut input = installed(home.path());
        input.microphones = Ok(Vec::new());
        let report = report(&input);
        assert!(!report.ok);
        let failed = report
            .checks
            .iter()
            .find(|check| check.status == "fail")
            .expect("failed check");
        assert_eq!(failed.id, "audio.microphones");
        assert!(failed
            .fix_command
            .as_deref()
            .unwrap_or("")
            .contains("voicedeck --doctor"));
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
    fn unreadable_settings_fail_instead_of_looking_missing() {
        let home = Scratch::new("unreadable-settings");
        let input = installed(home.path());
        let settings = input.settings_path.as_deref().unwrap();
        // A directory where the file should be cannot be read as settings.
        std::fs::create_dir_all(settings).unwrap();

        let (lines, code) = evaluate(&input);

        assert!(lines
            .iter()
            .any(|line| line.starts_with("[FAIL] Settings unreadable: ")));
        assert_eq!(code, 1);
    }

    #[test]
    fn startup_microphone_probe_is_bounded() {
        let slow = run_probe_bounded(10, || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            Ok(vec!["late".to_string()])
        });
        assert!(slow.unwrap_err().contains("exceeded 10 ms"));
        let fast = run_probe_bounded(500, || Ok(vec!["Mic".to_string()]));
        assert_eq!(fast.unwrap(), vec!["Mic".to_string()]);
    }

    #[test]
    fn a_timed_out_startup_probe_is_not_a_reported_failure_yet() {
        use super::{classify_probe, resolve_probe, ProbeOutcome, PROBE_TIMEOUT_PREFIX};
        let timeout = || Err(format!("{PROBE_TIMEOUT_PREFIX}1500 ms"));
        // A timeout says nothing about the machine; a list or a backend
        // error does (#450).
        assert_eq!(classify_probe(timeout()), ProbeOutcome::TimedOut);
        assert_eq!(
            classify_probe(Ok(vec!["Mic".to_string()])),
            ProbeOutcome::Settled(Ok(vec!["Mic".to_string()]))
        );
        assert_eq!(
            classify_probe(Err("audio: no server".to_string())),
            ProbeOutcome::Settled(Err("audio: no server".to_string()))
        );
        // The second probe settles the question, or the failure is honest.
        assert_eq!(
            resolve_probe(Ok(vec!["Mic".to_string()])),
            Ok(vec!["Mic".to_string()])
        );
        assert_eq!(
            resolve_probe(Err("audio: no server".to_string())),
            Err("audio: no server".to_string())
        );
        let twice = resolve_probe(timeout()).unwrap_err();
        assert!(twice.contains("did not answer"), "{twice}");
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
