//! Login autostart: plugin on Unix, explicit HKCU registry on Windows.
//!
//! Windows Startups occasionally lose the `Run` value while keeping the
//! `StartupApproved` marker. The startup repair recreates a missing or stale
//! path when the user has the setting enabled.

use tauri::AppHandle;

#[cfg(not(windows))]
use tauri_plugin_autostart::ManagerExt;

#[cfg(windows)]
mod win {
    use windows_registry::{Type, CURRENT_USER};

    const RUN_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
    const APPROVED_KEY: &str =
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    const ENABLED_VALUE: [u8; 12] = [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    fn current_command() -> Result<String, String> {
        let exe = std::env::current_exe().map_err(|e| format!("current exe: {e}"))?;
        Ok(format!("\"{}\"", exe.display()))
    }

    fn run_value(name: &str) -> Option<String> {
        CURRENT_USER
            .open(RUN_KEY)
            .and_then(|key| key.get_string(name))
            .ok()
    }

    fn approved_enabled(name: &str) -> bool {
        match CURRENT_USER
            .open(APPROVED_KEY)
            .and_then(|key| key.get_value(name))
        {
            Ok(value) => {
                let bytes = value.as_ref();
                bytes.len() < 8 || bytes[bytes.len() - 8..].iter().all(|b| *b == 0)
            }
            Err(_) => true,
        }
    }

    fn path_matches(command: &str) -> bool {
        let stored = command.trim().trim_matches('"');
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let current = exe.display().to_string();
        stored.eq_ignore_ascii_case(&current)
    }

    pub fn enabled(name: &str) -> bool {
        run_value(name)
            .map(|value| path_matches(&value) && approved_enabled(name))
            .unwrap_or(false)
    }

    pub fn enable(name: &str) -> Result<(), String> {
        let command = current_command()?;
        CURRENT_USER
            .create(RUN_KEY)
            .and_then(|key| key.set_string(name, &command))
            .map_err(|e| format!("write Run key: {e}"))?;
        CURRENT_USER
            .create(APPROVED_KEY)
            .and_then(|key| key.set_bytes(name, Type::Bytes, &ENABLED_VALUE))
            .map_err(|e| format!("write StartupApproved key: {e}"))?;
        Ok(())
    }

    pub fn disable(name: &str) -> Result<(), String> {
        for key_path in [RUN_KEY, APPROVED_KEY] {
            let _ = CURRENT_USER
                .open(key_path)
                .and_then(|key| key.remove_value(name));
        }
        Ok(())
    }

    pub fn repair(name: &str) {
        if !approved_enabled(name) {
            return;
        }
        let needs_write = match run_value(name) {
            Some(value) => !path_matches(&value),
            None => true,
        };
        if needs_write {
            if let Err(e) = enable(name) {
                log::warn!("autostart repair failed: {e}");
            } else {
                log::info!("autostart entry restored for {name}");
            }
        }
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn app_name(app: &AppHandle) -> String {
    app.package_info().name.clone()
}

pub fn status(app: &AppHandle) -> bool {
    #[cfg(windows)]
    {
        return win::enabled(&app_name(app));
    }
    #[cfg(not(windows))]
    {
        app.autolaunch().is_enabled().unwrap_or(false)
    }
}

pub fn set(app: &AppHandle, enable: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        let name = app_name(app);
        return if enable {
            win::enable(&name)
        } else {
            win::disable(&name)
        };
    }
    #[cfg(not(windows))]
    {
        let auto = app.autolaunch();
        if enable {
            auto.enable().map_err(|e| e.to_string())
        } else {
            auto.disable().map_err(|e| e.to_string())
        }
    }
}

#[cfg_attr(not(windows), allow(unused_variables))]
pub fn repair(app: &AppHandle) {
    #[cfg(windows)]
    if crate::settings::load(app).autostart.unwrap_or(false) {
        win::repair(&app_name(app));
    }
}
