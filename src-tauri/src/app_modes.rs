//! Per-app modes (#26): first matching rule overrides translation and paste
//! behavior for the foreground process or window title.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PostInsert {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_post_insert_key")]
    pub key: String,
    #[serde(default = "default_post_insert_delay")]
    pub delay_ms: u32,
}

fn default_post_insert_key() -> String {
    "return".into()
}

fn default_post_insert_delay() -> u32 {
    150
}

impl Default for PostInsert {
    fn default() -> Self {
        Self {
            enabled: false,
            key: default_post_insert_key(),
            delay_ms: default_post_insert_delay(),
        }
    }
}

impl PostInsert {
    /// Allowlisted keys only; `None` means the profile does not request an
    /// automatic post-insert key press (#349).
    pub fn normalized(&self) -> Option<(&'static str, u32)> {
        if !self.enabled {
            return None;
        }
        let key = match self.key.trim().to_ascii_lowercase().as_str() {
            "return" | "enter" => "return",
            "tab" => "tab",
            "esc" | "escape" => "esc",
            _ => return None,
        };
        Some((key, self.delay_ms.min(5_000)))
    }
}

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
    /// Per-app cleanup-skip override (#323).
    #[serde(default)]
    pub cleanup_skip_enabled: Option<bool>,
    #[serde(default)]
    pub cleanup_skip_max_chars: Option<u32>,
    /// Post-insert keystroke for this app (#349).
    #[serde(default)]
    pub post_insert: Option<PostInsert>,
}

#[cfg(windows)]
fn exe_of_pid(pid: u32) -> String {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    if pid == 0 {
        return String::new();
    }
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let exe = if QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok()
        {
            String::from_utf16_lossy(&buf[..len as usize])
        } else {
            String::new()
        };
        let _ = CloseHandle(process);
        exe
    }
}

/// Executable path of the process that owns a window (handle as isize).
#[cfg(windows)]
pub fn exe_of_window(hwnd: isize) -> String {
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    if hwnd == 0 {
        return String::new();
    }
    let hwnd = windows::Win32::Foundation::HWND(hwnd as *mut core::ffi::c_void);
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    exe_of_pid(pid)
}

#[cfg(windows)]
pub fn foreground_app() -> (String, String) {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW};
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut title_buf = vec![0u16; 512];
        let n = GetWindowTextW(hwnd, &mut title_buf);
        let title = String::from_utf16_lossy(&title_buf[..n.max(0) as usize]);
        let mut pid = 0u32;
        windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd, Some(&mut pid));
        (exe_of_pid(pid), title)
    }
}

#[cfg(target_os = "linux")]
fn active_window_id() -> Option<String> {
    std::process::Command::new("xdotool")
        .arg("getactivewindow")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|id| !id.is_empty())
}

#[cfg(target_os = "linux")]
fn exe_of_window_id(window: &str) -> String {
    let pid = std::process::Command::new("xdotool")
        .args(["getwindowpid", window])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    if pid.is_empty() {
        return String::new();
    }
    std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .map(|v| v.trim().to_string())
        .unwrap_or_default()
}

/// Executable name of the process that owns an X11 window (its id as isize).
#[cfg(target_os = "linux")]
pub fn exe_of_window(window: isize) -> String {
    if window == 0 {
        return String::new();
    }
    exe_of_window_id(&window.to_string())
}

#[cfg(target_os = "linux")]
pub fn foreground_app() -> (String, String) {
    let Some(window) = active_window_id() else {
        return (String::new(), String::new());
    };
    let exe = exe_of_window_id(&window);
    let title = std::process::Command::new("xdotool")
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
        // Keep the AI master in sync with the per-app privacy override.
        s.ai_processing_enabled = Some(v);
    }
    let chosen_style = m
        .prompt_id
        .as_deref()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| m.style.as_deref().filter(|v| !v.trim().is_empty()));
    if let Some(style) = chosen_style {
        s.postprocess_style = Some(style.to_string());
    }
    if let Some(enabled) = m.cleanup_skip_enabled {
        s.cleanup_skip_enabled = Some(enabled);
    }
    if let Some(limit) = m.cleanup_skip_max_chars {
        s.cleanup_skip_max_chars = Some(limit.clamp(10, 2000));
    }
    if let Some(post) = &m.post_insert {
        s.post_insert = Some(post.clone());
    }
}

/// Apply the first matching per-app rule for an explicit target app.
pub fn apply_overrides_for(s: &mut crate::settings::Settings, exe: &str, title: &str) {
    let Some(modes) = s.app_modes.clone() else {
        return;
    };
    if modes.is_empty() {
        return;
    }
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

/// Apply the first matching per-app rule on top of the global settings.
pub fn apply_overrides(_app: &tauri::AppHandle, s: &mut crate::settings::Settings) {
    let (exe, title) = foreground_app();
    apply_overrides_for(s, &exe, &title);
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
    fn post_insert_accepts_only_allowlisted_keys_and_clamps_delay() {
        let mut post = PostInsert {
            enabled: true,
            key: "Return".into(),
            delay_ms: 9_999,
        };
        assert_eq!(post.normalized(), Some(("return", 5_000)));
        post.key = "tab".into();
        assert_eq!(post.normalized(), Some(("tab", 5_000)));
        post.key = "escape".into();
        assert_eq!(post.normalized(), Some(("esc", 5_000)));
        post.key = "delete".into();
        assert_eq!(post.normalized(), None);
        post.key = "return".into();
        post.enabled = false;
        assert_eq!(post.normalized(), None);

        let mut s = crate::settings::Settings::default();
        let mode = AppMode {
            match_: "telegram".into(),
            post_insert: Some(PostInsert {
                enabled: true,
                key: "tab".into(),
                delay_ms: 200,
            }),
            ..Default::default()
        };
        apply_mode(&mut s, &mode);
        assert_eq!(
            s.post_insert.as_ref().and_then(|p| p.normalized()),
            Some(("tab", 200))
        );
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

/// Platforms without a window-to-process lookup: the target stays unknown.
#[cfg(all(not(windows), not(target_os = "linux")))]
pub fn exe_of_window(_hwnd: isize) -> String {
    String::new()
}

/// Executable (lower-case) of the app a dictation goes to. The window the
/// session captured as its target wins, so a focus change during
/// transcription cannot move the decision to another app; without a target
/// (a capture started from Studio) the foreground app of that moment is used.
pub fn target_exe(target_window: isize) -> String {
    let exe = if target_window != 0 {
        exe_of_window(target_window)
    } else {
        String::new()
    };
    let exe = if exe.is_empty() {
        foreground_app().0
    } else {
        exe
    };
    exe.to_lowercase()
}

#[cfg(test)]
mod display_name_tests {
    use super::app_display_name;

    #[test]
    fn app_display_name_takes_the_exe_stem() {
        assert_eq!(
            app_display_name(r"C:\Apps\Telegram\Telegram.exe"),
            "telegram"
        );
        assert_eq!(app_display_name("/usr/bin/Code"), "code");
        assert_eq!(app_display_name("  "), "");
        assert_eq!(app_display_name("C:\\Tools\\VSCode.EXE"), "vscode");
    }
}

/// Short display name for an application exe (file stem, lower-case), used
/// by History metadata and the top-apps statistics (#361).
pub fn app_display_name(exe: &str) -> String {
    let trimmed = exe.trim().trim_matches('"');
    if trimmed.is_empty() {
        return String::new();
    }
    let file = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let stem = file
        .strip_suffix(".exe")
        .or_else(|| file.strip_suffix(".EXE"))
        .unwrap_or(file);
    stem.trim().to_lowercase().chars().take(80).collect()
}

/// Whether a dictation into `exe` must stay out of History (the private-apps
/// list). Every path that writes History asks this one function. An empty
/// fragment never matches: it would otherwise hide every dictation.
pub fn exe_is_private(private_apps: Option<&[String]>, exe: &str) -> bool {
    let Some(list) = private_apps else {
        return false;
    };
    if exe.is_empty() {
        return false;
    }
    list.iter()
        .any(|fragment| !fragment.is_empty() && exe.contains(fragment.as_str()))
}

/// `exe_is_private` for the list stored in the settings.
pub fn is_private_app(settings: &crate::settings::Settings, target_exe: &str) -> bool {
    exe_is_private(settings.private_apps.as_deref(), target_exe)
}

#[cfg(test)]
mod privacy_tests {
    use super::exe_is_private;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_private_app_is_matched_case_insensitively() {
        let apps = list(&["telegram", "bank.exe"]);
        assert!(exe_is_private(
            Some(&apps),
            r"c:\users\me\appdata\roaming\telegram desktop\telegram.exe"
        ));
        assert!(exe_is_private(
            Some(&apps),
            r"c:\program files\bank\bank.exe"
        ));
        assert!(!exe_is_private(Some(&apps), r"c:\windows\notepad.exe"));
    }

    #[test]
    fn an_empty_list_or_an_unknown_target_is_never_private() {
        assert!(!exe_is_private(None, "telegram.exe"));
        assert!(!exe_is_private(Some(&[]), "telegram.exe"));
        assert!(!exe_is_private(Some(&list(&["telegram"])), ""));
    }

    #[test]
    fn an_empty_fragment_does_not_match_every_app() {
        let apps = list(&[""]);
        assert!(!exe_is_private(Some(&apps), "telegram.exe"));
    }
}
