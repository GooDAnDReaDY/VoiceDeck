//! Per-app modes (#26): first matching rule overrides translation and paste
//! behavior for the foreground process or window title.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct AppMode {
    #[serde(rename = "match", default)]
    pub match_: String,
    #[serde(default)]
    pub translate_to_english: Option<bool>,
    #[serde(default)]
    pub paste_method: Option<String>,
    #[serde(default)]
    pub auto_submit: Option<bool>,
    #[serde(default)]
    pub auto_submit_key: Option<String>,
    /// Per-app LLM formatting override: None = inherit, Some(false) = off.
    #[serde(default)]
    pub formatting_enabled: Option<bool>,
    /// Built-in post-processing style for this app.
    #[serde(default)]
    pub style: Option<String>,
    /// Custom prompt-library id; takes precedence over `style`.
    #[serde(default)]
    pub prompt_id: Option<String>,
}

#[cfg(windows)]
pub fn foreground_app() -> (String, String) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW};
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut pid = 0u32;
        windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let mut title_buf = vec![0u16; 512];
        let n = GetWindowTextW(hwnd, &mut title_buf);
        let title = String::from_utf16_lossy(&title_buf[..n.max(0) as usize]);
        let mut exe = String::new();
        if pid != 0 {
            if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                let mut buf = [0u16; 1024];
                let mut len = buf.len() as u32;
                if QueryFullProcessImageNameW(
                    h,
                    PROCESS_NAME_WIN32,
                    windows::core::PWSTR(buf.as_mut_ptr()),
                    &mut len,
                )
                .is_ok()
                {
                    exe = String::from_utf16_lossy(&buf[..len as usize]);
                }
                let _ = CloseHandle(h);
            }
        }
        (exe, title)
    }
}

#[cfg(target_os = "linux")]
pub fn foreground_app() -> (String, String) {
    use std::process::Command;
    let window = Command::new("xdotool")
        .arg("getactivewindow")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|id| !id.is_empty());
    let Some(window) = window else {
        return (String::new(), String::new());
    };
    let pid = Command::new("xdotool")
        .args(["getwindowpid", &window])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let exe = if pid.is_empty() {
        String::new()
    } else {
        std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .map(|v| v.trim().to_string())
            .unwrap_or_default()
    };
    let title = Command::new("xdotool")
        .args(["getwindowname", &window])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    (exe, title)
}

#[cfg(all(not(windows), not(target_os = "linux")))]
pub fn foreground_app() -> (String, String) {
    (String::new(), String::new())
}

fn apply_mode(s: &mut crate::settings::Settings, m: &AppMode) {
    if let Some(v) = m.translate_to_english {
        s.translate_to_english = Some(v);
    }
    if let Some(v) = &m.paste_method {
        s.paste_method = Some(v.clone());
    }
    if let Some(v) = m.auto_submit {
        s.auto_submit = Some(v);
    }
    if let Some(v) = &m.auto_submit_key {
        s.auto_submit_key = Some(v.clone());
    }
    if let Some(v) = m.formatting_enabled {
        s.postprocess_enabled = Some(v);
    }
    let chosen_style = m
        .prompt_id
        .as_deref()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| m.style.as_deref().filter(|v| !v.trim().is_empty()));
    if let Some(style) = chosen_style {
        s.postprocess_style = Some(style.to_string());
    }
}

/// Apply the first matching per-app rule on top of the global settings.
pub fn apply_overrides(_app: &tauri::AppHandle, s: &mut crate::settings::Settings) {
    let Some(modes) = s.app_modes.clone() else {
        return;
    };
    if modes.is_empty() {
        return;
    }
    let (exe, title) = foreground_app();
    let exe = exe.to_lowercase();
    let title = title.to_lowercase();
    for m in &modes {
        let needle = m.match_.trim().to_lowercase();
        if needle.is_empty() || (!exe.contains(&needle) && !title.contains(&needle)) {
            continue;
        }
        apply_mode(s, m);
        log::info!("app mode: matched '{}' (exe={exe})", m.match_);
        return;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_mode_can_enable_custom_prompt_formatting() {
        let mut s = crate::settings::Settings::default();
        let m = AppMode {
            formatting_enabled: Some(true),
            prompt_id: Some("work-email".into()),
            style: Some("clean".into()),
            ..Default::default()
        };
        apply_mode(&mut s, &m);
        assert_eq!(s.postprocess_enabled, Some(true));
        assert_eq!(s.postprocess_style.as_deref(), Some("work-email"));
    }

    #[test]
    fn app_mode_style_is_used_when_prompt_id_is_empty() {
        let mut s = crate::settings::Settings::default();
        let m = AppMode {
            formatting_enabled: Some(false),
            prompt_id: Some("  ".into()),
            style: Some("letter".into()),
            ..Default::default()
        };
        apply_mode(&mut s, &m);
        assert_eq!(s.postprocess_enabled, Some(false));
        assert_eq!(s.postprocess_style.as_deref(), Some("letter"));
    }
}
