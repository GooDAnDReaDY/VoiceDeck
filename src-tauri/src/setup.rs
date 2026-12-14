//! Setup readiness (#275, #290): a computed checklist of what must be true
//! before dictation works, shown on the Overview until the user dismisses it.

use serde::Serialize;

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

fn platform_check() -> (bool, String) {
    #[cfg(target_os = "linux")]
    {
        let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
        if session.eq_ignore_ascii_case("wayland") {
            return (true, "wayland".to_string());
        }
        return (true, "x11".to_string());
    }
    #[cfg(windows)]
    {
        return (true, "windows".to_string());
    }
    #[cfg(target_os = "macos")]
    {
        return (false, "macos".to_string());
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
    checks.push(SetupCheck {
        id: "hotkey".into(),
        ok: !hotkey.transcribe.trim().is_empty(),
        detail: hotkey.transcribe.clone(),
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
    fn the_platform_check_reports_a_session() {
        let (ok, detail) = platform_check();
        assert!(ok);
        assert!(!detail.is_empty());
    }
}
