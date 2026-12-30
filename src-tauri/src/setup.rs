//! Setup readiness (#275, #290): a computed checklist of what must be true
//! before dictation works, shown on the Overview until the user dismisses it.

use serde::Serialize;
use tauri::Emitter;

#[derive(Serialize, Clone)]
pub struct SetupCheck {
    pub id: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Serialize, Clone)]
pub struct SetupStatus {
    pub ready: bool,
    pub onboarded: bool,
    pub checks: Vec<SetupCheck>,
}

/// Structured reason why dictation cannot start right now (#290).
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct DictationBlock {
    pub reason: &'static str,
    pub detail: String,
    pub fix_tab: &'static str,
}

fn evaluate_preflight(
    model: Option<&str>,
    model_exists: bool,
    source_is_system: bool,
    mics: Result<Vec<String>, String>,
) -> Result<(), DictationBlock> {
    if !model_exists {
        return Err(DictationBlock {
            reason: "no_model",
            detail: model.unwrap_or("").to_string(),
            fix_tab: "models",
        });
    }
    if !source_is_system {
        match mics {
            Ok(list) if !list.is_empty() => {}
            Ok(_) => {
                return Err(DictationBlock {
                    reason: "mic_denied",
                    detail: String::new(),
                    fix_tab: "io",
                })
            }
            Err(error) => {
                return Err(DictationBlock {
                    reason: "mic_denied",
                    detail: error,
                    fix_tab: "io",
                })
            }
        }
    }
    Ok(())
}

/// Pre-flight gate before capture starts (#290): a missing model or a mic
/// with no working input blocks the session with a structured reason.
pub fn dictation_preflight(app: &tauri::AppHandle) -> Result<(), DictationBlock> {
    let settings = crate::settings::load(app);
    let model = settings.active_model.as_deref();
    let model_exists = model
        .map(|path| std::path::Path::new(path).is_file())
        .unwrap_or(false);
    let source_is_system = settings.source.as_deref() == Some("system");
    let mics = if source_is_system {
        Ok(Vec::new())
    } else {
        crate::audio_manager::list_mics_blocking()
            .map(|list| list.into_iter().map(|mic| mic.name).collect())
    };
    evaluate_preflight(model, model_exists, source_is_system, mics)
}

/// Publish a blocked pre-flight attempt and point the UI at the fix.
pub fn report_blocked(app: &tauri::AppHandle, block: &DictationBlock) {
    let (ru, en) = match block.reason {
        "no_model" => (
            "Диктовка недоступна: выберите модель распознавания",
            "Dictation unavailable: choose a speech model first",
        ),
        "mic_denied" => (
            "Диктовка недоступна: микрофон не найден",
            "Dictation unavailable: no working microphone found",
        ),
        _ => ("Диктовка недоступна", "Dictation unavailable"),
    };
    let message = crate::overlay::localized_message(app, ru, en);
    log::warn!(
        "preflight blocked dictation: reason={} detail={}",
        block.reason,
        block.detail
    );
    crate::overlay::set_state(app, "error", Some(0), Some(&message));
    crate::notices::publish(
        app,
        "dictation.blocked",
        "error",
        &message,
        serde_json::json!({
            "reason": block.reason,
            "detail": block.detail,
            "fix_tab": block.fix_tab,
        }),
        15_000,
    );
    let _ = app.emit("dictation-blocked", block);
    crate::tray::show_studio(app, Some(block.fix_tab.to_string()));
}

#[cfg(target_os = "linux")]
fn platform_check_for(session: Option<&str>) -> (bool, String) {
    if session.is_some_and(|value| value.eq_ignore_ascii_case("wayland")) {
        // Wayland needs the GlobalShortcuts portal; without a bound portal
        // session the CLI/compositor binding stays the documented fallback.
        if crate::hotkey_portal::bound() {
            return (true, "wayland-portal".to_string());
        }
        if let Some(error) = crate::hotkey_portal::last_error() {
            log::debug!("wayland portal not ready: {error}");
        }
        return (false, "wayland".to_string());
    }
    (true, "x11".to_string())
}

fn platform_check() -> (bool, String) {
    #[cfg(target_os = "linux")]
    {
        let session = std::env::var("XDG_SESSION_TYPE").ok();
        return platform_check_for(session.as_deref());
    }
    #[cfg(windows)]
    {
        return (true, "windows".to_string());
    }
    #[cfg(target_os = "macos")]
    {
        // Prompt for Accessibility once when it is missing; macOS shows the
        // system dialog only while the app is not yet trusted. Tests only
        // probe without prompting so automation never blocks on TCC.
        let accessibility = if cfg!(test) {
            crate::macos::accessibility_trusted(false)
        } else {
            crate::macos::accessibility_trusted(true)
        };
        let microphone = crate::macos::microphone_status();
        if !accessibility {
            return (false, "accessibility".to_string());
        }
        // 0 not determined, 1 restricted, 2 denied, 3 authorized. Ask once
        // when undecided; a denied/restricted microphone blocks dictation.
        if microphone != 3 {
            if microphone == 0 && !cfg!(test) {
                let _ = crate::macos::request_microphone();
            }
            return (false, "microphone".to_string());
        }
        return (true, "macos".to_string());
    }
    #[allow(unreachable_code)]
    (false, "unknown".to_string())
}

fn build(app: &tauri::AppHandle) -> SetupStatus {
    let settings = crate::settings::load(app);
    let mut checks = Vec::new();

    let model_ok = settings
        .active_model
        .as_deref()
        .map(|path| std::path::Path::new(path).is_file())
        .unwrap_or(false);
    checks.push(SetupCheck {
        id: "model".into(),
        ok: model_ok,
        detail: settings.active_model.clone().unwrap_or_default(),
    });

    let mics = crate::audio_manager::list_mics_blocking().unwrap_or_default();
    checks.push(SetupCheck {
        id: "microphone".into(),
        ok: !mics.is_empty(),
        detail: mics.first().map(|mic| mic.name.clone()).unwrap_or_default(),
    });

    let hotkey = crate::hotkey_manager::current_config(app);
    let (registered, registration_error) = crate::hotkey_manager::registration_status(app);
    let hotkey_detail = if registered {
        hotkey.transcribe.clone()
    } else {
        registration_error.unwrap_or_else(|| hotkey.transcribe.clone())
    };
    checks.push(SetupCheck {
        id: "hotkey".into(),
        ok: !hotkey.transcribe.trim().is_empty() && registered,
        detail: hotkey_detail,
    });

    let (platform_ok, detail) = platform_check();
    checks.push(SetupCheck {
        id: "platform".into(),
        ok: platform_ok,
        detail,
    });

    let ready = checks.iter().all(|check| check.ok);
    SetupStatus {
        ready,
        onboarded: settings.setup_dismissed.unwrap_or(false),
        checks,
    }
}

#[tauri::command]
pub async fn get_setup_status(app: tauri::AppHandle) -> SetupStatus {
    tauri::async_runtime::spawn_blocking(move || build(&app))
        .await
        .unwrap_or_else(|_| SetupStatus {
            ready: false,
            onboarded: true,
            checks: Vec::new(),
        })
}

#[tauri::command]
pub fn dismiss_setup(app: tauri::AppHandle, window: tauri::Window) -> Result<(), String> {
    crate::require_studio(&window)?;
    crate::settings::update(&app, |settings| settings.setup_dismissed = Some(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preflight_blocks_missing_model_and_microphone() {
        let ok = evaluate_preflight(Some("model.gguf"), true, false, Ok(vec!["Mic".into()]));
        assert!(ok.is_ok());
        assert_eq!(
            evaluate_preflight(None, false, false, Ok(vec!["Mic".into()]))
                .unwrap_err()
                .reason,
            "no_model"
        );
        assert_eq!(
            evaluate_preflight(Some("m"), true, false, Ok(Vec::new()))
                .unwrap_err()
                .reason,
            "mic_denied"
        );
        assert_eq!(
            evaluate_preflight(Some("m"), true, false, Err("no audio".into()))
                .unwrap_err()
                .reason,
            "mic_denied"
        );
        assert!(evaluate_preflight(Some("m"), true, true, Ok(Vec::new())).is_ok());
    }

    #[test]
    fn the_platform_check_reports_a_session() {
        let (ok, detail) = platform_check();
        assert!(!detail.is_empty());
        if matches!(detail.as_str(), "wayland" | "accessibility" | "microphone") {
            assert!(!ok);
        } else {
            assert!(ok);
        }
        #[cfg(target_os = "linux")]
        {
            assert_eq!(platform_check_for(Some("x11")), (true, "x11".to_string()));
            assert_eq!(
                platform_check_for(Some("wayland")),
                (false, "wayland".to_string())
            );
        }
    }
}
