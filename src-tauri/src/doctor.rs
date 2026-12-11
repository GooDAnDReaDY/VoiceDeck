//! `voicedeck --doctor`: checks subsystems and reports issues.
//! Runs standalone (no GUI) — usable in CI and from a terminal.

pub fn run() {
    println!("VoiceDeck doctor");
    println!("==================");
    let mut issues = 0;

    // 1. Audio devices
    crate::init_backends_safe();
    let devices = crate::enumerate_devices();
    let input: Vec<_> = devices.iter().filter(|d| d.kind == "input").collect();
    if input.is_empty() {
        println!("[FAIL] No input audio devices found");
        issues += 1;
    } else {
        println!("[ OK ] {} input device(s)", input.len());
    }

    // 2. Logs directory
    let log_dir = crate::paths::logs_dir();
    if std::fs::create_dir_all(&log_dir).is_ok() {
        println!("[ OK ] Logs: {}", log_dir.display());
    } else {
        println!("[FAIL] Logs not writable: {}", log_dir.display());
        issues += 1;
    }

    // 3. Settings JSON
    let settings_path = crate::paths::logs_dir()
        .parent()
        .unwrap_or(std::path::Path::new("."))
        .join("settings.json");
    match std::fs::read_to_string(&settings_path) {
        Ok(raw) => match serde_json::from_str::<serde_json::Value>(&raw) {
            Ok(v) => {
                let model = v.get("active_model").and_then(|m| m.as_str()).unwrap_or("");
                if std::path::Path::new(model).is_file() {
                    println!("[ OK ] Active model: {model}");
                } else if model.is_empty() {
                    println!("[WARN] No active model");
                } else {
                    println!("[WARN] Active model missing: {model}");
                }
            }
            Err(e) => {
                println!("[FAIL] Settings parse: {e}");
                issues += 1;
            }
        },
        Err(_) => println!("[WARN] No settings file yet"),
    }

    // 4. LLM runtime
    let llm_dir = crate::paths::logs_dir()
        .parent()
        .unwrap_or(std::path::Path::new("."))
        .join("llama.cpp");
    if llm_dir.exists() {
        println!("[ OK ] LLM runtime: {}", llm_dir.display());
    } else {
        println!("[INFO] LLM runtime not installed (optional)");
    }

    println!("==================");
    if issues > 0 {
        println!("{issues} issue(s) found");
        std::process::exit(1);
    } else {
        println!("All checks passed");
    }
}
