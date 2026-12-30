//! Per-app profiles (#26) and per-site profiles (#409).
//!
//! Legacy rules match process path or window title (and override translation,
//! paste, formatting, cleanup skip and post-insert keys). Site rules match an
//! application identifier plus a normalized page host (optionally a path
//! prefix). Domain rules win over app rules and app rules over defaults; the
//! selected profile is applied once and carried to post-insert so cleanup and
//! the post-insert gate always agree.
//!
//! Profile schema example (stored in `settings.json` under `app_modes`):
//!
//! ```json
//! {"id":"chat","match":"","match_type":"domain",
//!  "bundle_ids":["chrome","com.google.Chrome"],
//!  "host_patterns":["example.com"],"path_prefix":"/room",
//!  "style":"chat","post_insert":{"enabled":true,"key":"return","delay_ms":150}}
//! ```
//!
//! `host_patterns` match exact hosts or subdomains on a dot boundary
//! (`example.com` matches `chat.example.com`, never `notexample.com`). Page
//! URLs are reduced to lowercase host + path; userinfo, port, query and
//! fragment are dropped before matching, logging or History. Conflicting site
//! patterns are ordered by host length, then path length, then declaration
//! order. Browser URL lookup is best effort through Windows UI Automation;
//! when the URL is absent or unparsable the resolver falls back to the app
//! profile and logs only a reason code (never URL text). Other platforms
//! currently always use the app profile.

use serde::{Deserialize, Serialize};
use url::Url;

const MAX_MODES: usize = 200;
const MAX_BUNDLE_IDS: usize = 16;
const MAX_BUNDLE_ID_CHARS: usize = 120;
const MAX_HOST_PATTERNS: usize = 50;
const MAX_HOST_CHARS: usize = 255;
const MAX_PATH_PREFIX_CHARS: usize = 512;
const MAX_URL_CHARS: usize = 4096;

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

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct AppMode {
    #[serde(rename = "match", default)]
    pub match_: String,
    /// Stable profile id; generated on save when missing.
    #[serde(default)]
    pub id: Option<String>,
    /// `None`/`"app"` for legacy app/title rules, `"domain"` for site rules.
    #[serde(default, rename = "match_type")]
    pub match_type: Option<String>,
    /// App identifiers (bundle id or executable name fragments) for site rules.
    #[serde(default)]
    pub bundle_ids: Vec<String>,
    /// Normalized host patterns; `example.com` also matches subdomains.
    #[serde(default)]
    pub host_patterns: Vec<String>,
    /// Optional path prefix (`/room` matches `/room` and `/room/42`).
    #[serde(default)]
    pub path_prefix: Option<String>,
    /// Per-app output pipeline override (#359); None = inherit global.
    #[serde(default)]
    pub output_steps: Option<Vec<crate::output_pipeline::PipelineStep>>,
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

impl AppMode {
    pub fn is_domain(&self) -> bool {
        self.match_type
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case("domain"))
    }
}

/// Normalized page address: host without credentials/port/query/fragment and
/// a path without query or fragment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageUrl {
    pub host: String,
    pub path: String,
}

/// Parse a browser page URL and strip everything sensitive except the host
/// and path. Reasons intentionally carry no URL text.
pub fn normalize_page_url(raw: &str) -> Result<PageUrl, &'static str> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("url_empty");
    }
    if raw.len() > MAX_URL_CHARS {
        return Err("url_too_long");
    }
    let parsed = Url::parse(raw).map_err(|_| "url_parse")?;
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        return Err("url_scheme");
    }
    let host = parsed
        .host_str()
        .ok_or("url_no_host")?
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if host.is_empty() {
        return Err("url_no_host");
    }
    if host.chars().count() > MAX_HOST_CHARS
        || host.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("url_host_invalid");
    }
    let mut path = parsed.path().to_string();
    if path.is_empty() {
        path.push('/');
    }
    let path: String = path.chars().take(MAX_PATH_PREFIX_CHARS).collect();
    Ok(PageUrl { host, path })
}

/// Normalize a user-supplied host pattern (`chat.example.com`, `*.example.com`
/// or a pasted URL's host). Returns `None` for unusable input.
pub fn normalize_host_pattern(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let candidate = raw.strip_prefix("*.").unwrap_or(raw);
    let parsed = if candidate.contains("://") {
        Url::parse(candidate).ok()?
    } else {
        Url::parse(&format!("https://{candidate}")).ok()?
    };
    let host = parsed
        .host_str()?
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if host.is_empty() || host.chars().count() > MAX_HOST_CHARS {
        return None;
    }
    if host.starts_with('.')
        || host.ends_with('.')
        || host.contains("..")
        || host.contains('*')
        || host.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    Some(host)
}

/// Normalize an optional path prefix; `/` is equivalent to no prefix.
pub fn normalize_path_prefix(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let path = raw.split(['?', '#']).next().unwrap_or("").trim();
    if path.is_empty() {
        return None;
    }
    let mut out = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    while out.len() > 1 && out.ends_with('/') {
        out.pop();
    }
    if out == "/" {
        return None;
    }
    if out.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    Some(out.chars().take(MAX_PATH_PREFIX_CHARS).collect())
}

fn host_matches(host: &str, pattern: &str) -> bool {
    host == pattern || host.ends_with(&format!(".{pattern}"))
}

fn path_matches(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn bundle_matches(exe: &str, bundle: &str) -> bool {
    let bundle = bundle.trim().to_lowercase();
    if bundle.is_empty() {
        return false;
    }
    let stem = app_display_name(exe);
    if stem.is_empty() {
        return false;
    }
    if bundle == stem || bundle == format!("{stem}.exe") {
        return true;
    }
    // Bundle-id style ids (`com.google.Chrome`) end with the executable name.
    bundle
        .rsplit('.')
        .next()
        .is_some_and(|last| last.eq_ignore_ascii_case(&stem))
}

fn profile_id_of(mode: &AppMode, index: usize, kind: &str) -> String {
    mode.id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("{kind}-{}", index + 1))
}

/// Context attached to a dictation and persisted with History. It never
/// contains a full URL, query, fragment or credentials.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileResolution {
    pub app_bundle_id: String,
    pub host: Option<String>,
    pub profile_id: Option<String>,
    pub matched_by: String,
    /// Debug reason for falling back (no URL text), not persisted.
    #[serde(skip)]
    pub reason: Option<String>,
}

/// Pure resolution result: selected profile (if any) plus its context snapshot.
#[derive(Clone, Debug)]
pub struct ProfileSelection {
    pub context: ProfileResolution,
    pub mode: Option<AppMode>,
}

/// Resolve the active profile from app rules and site rules. Domain > app >
/// default; matching host patterns win by host length, path length, then
/// declaration order. Never touches the OS.
pub fn resolve_profile(
    modes: &[AppMode],
    exe: &str,
    title: &str,
    page_url: Option<&str>,
) -> ProfileSelection {
    let app_bundle_id = {
        let display = app_display_name(exe);
        if display.is_empty() {
            exe.trim().to_lowercase()
        } else {
            display
        }
    };
    let has_domain = modes.iter().any(AppMode::is_domain);
    let mut reason: Option<String> = None;
    let mut page: Option<PageUrl> = None;
    if has_domain {
        match page_url {
            None => reason = Some("url_missing".into()),
            Some(raw) => match normalize_page_url(raw) {
                Ok(parsed) => page = Some(parsed),
                Err(reason_code) => reason = Some(reason_code.to_string()),
            },
        }
    }
    let host = page.as_ref().map(|page| page.host.clone());

    if let Some(page) = &page {
        let mut best: Option<(usize, usize, usize, usize)> = None;
        for (mode_index, mode) in modes.iter().enumerate() {
            if !mode.is_domain() {
                continue;
            }
            if !mode
                .bundle_ids
                .iter()
                .any(|bundle| bundle_matches(exe, bundle))
            {
                continue;
            }
            let prefix = mode.path_prefix.as_deref().and_then(normalize_path_prefix);
            for (pattern_index, raw_pattern) in mode.host_patterns.iter().enumerate() {
                let Some(pattern) = normalize_host_pattern(raw_pattern) else {
                    continue;
                };
                if !host_matches(&page.host, &pattern) {
                    continue;
                }
                if let Some(prefix) = &prefix {
                    if !path_matches(&page.path, prefix) {
                        continue;
                    }
                }
                let score = (
                    pattern.chars().count(),
                    prefix.as_ref().map(|p| p.chars().count()).unwrap_or(0),
                    mode_index,
                    pattern_index,
                );
                let better = match best {
                    None => true,
                    Some((best_host, best_path, best_mode, best_pattern)) => {
                        score.0 > best_host
                            || (score.0 == best_host
                                && (score.1 > best_path
                                    || (score.1 == best_path
                                        && (score.2 < best_mode
                                            || (score.2 == best_mode && score.3 < best_pattern)))))
                    }
                };
                if better {
                    best = Some(score);
                }
            }
        }
        if let Some((_, _, mode_index, _)) = best {
            let mode = &modes[mode_index];
            return ProfileSelection {
                context: ProfileResolution {
                    app_bundle_id,
                    host,
                    profile_id: Some(profile_id_of(mode, mode_index, "domain")),
                    matched_by: "domain".into(),
                    reason: None,
                },
                mode: Some(mode.clone()),
            };
        }
        if has_domain && reason.is_none() {
            reason = Some("host_no_match".into());
        }
    }

    let exe_lower = exe.to_lowercase();
    let title_lower = title.to_lowercase();
    for (mode_index, mode) in modes.iter().enumerate() {
        if mode.is_domain() {
            continue;
        }
        let needle = mode.match_.trim().to_lowercase();
        if needle.is_empty() {
            continue;
        }
        if exe_lower.contains(&needle) || title_lower.contains(&needle) {
            return ProfileSelection {
                context: ProfileResolution {
                    app_bundle_id,
                    host,
                    profile_id: Some(profile_id_of(mode, mode_index, "app")),
                    matched_by: "app".into(),
                    reason,
                },
                mode: Some(mode.clone()),
            };
        }
    }

    ProfileSelection {
        context: ProfileResolution {
            app_bundle_id,
            host,
            profile_id: None,
            matched_by: "default".into(),
            reason,
        },
        mode: None,
    }
}

/// Resolve with an injected page-URL provider (used by runtime and tests).
pub fn resolve_with_provider<F: FnOnce(isize) -> Option<String>>(
    modes: &[AppMode],
    exe: &str,
    title: &str,
    window: isize,
    fetch_url: F,
) -> ProfileSelection {
    let page_url = if modes.iter().any(AppMode::is_domain) {
        fetch_url(window)
    } else {
        None
    };
    resolve_profile(modes, exe, title, page_url.as_deref())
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
    if let Some(steps) = &m.output_steps {
        s.output_steps = Some(crate::output_pipeline::normalize_steps(steps));
    }
}

/// Apply a previously selected profile to loaded settings. Resets the
/// transient post-insert choice first so a domain profile without a key does
/// not inherit one from another rule.
pub fn apply_selection(s: &mut crate::settings::Settings, selection: &ProfileSelection) {
    s.post_insert = None;
    if let Some(mode) = &selection.mode {
        apply_mode(s, mode);
    }
}

fn log_selection(selection: &ProfileSelection, exe: &str) {
    match selection.context.matched_by.as_str() {
        "domain" => log::info!(
            "app mode: matched domain profile '{}'",
            selection.context.profile_id.as_deref().unwrap_or("?")
        ),
        "app" => {
            if let Some(mode) = &selection.mode {
                log::info!(
                    "app mode: matched '{}' (exe={})",
                    mode.match_,
                    exe.to_lowercase()
                );
            }
        }
        _ => {}
    }
    if let Some(reason) = &selection.context.reason {
        log::debug!("app mode: domain profile skipped ({reason}); app fallback used");
    }
}

/// Resolve and apply the profile for explicit app/URL inputs, returning the
/// selection used for the history snapshot and post-insert gate.
pub fn apply_overrides_for_context(
    s: &mut crate::settings::Settings,
    exe: &str,
    title: &str,
    page_url: Option<&str>,
) -> ProfileSelection {
    let modes = s.app_modes.clone().unwrap_or_default();
    let selection = resolve_profile(&modes, exe, title, page_url);
    apply_selection(s, &selection);
    log_selection(&selection, exe);
    selection
}

/// Resolve and apply the profile for a window, using an injected page-URL
/// provider only when site profiles exist.
pub fn apply_overrides_for_window<F: FnOnce(isize) -> Option<String>>(
    s: &mut crate::settings::Settings,
    exe: &str,
    title: &str,
    window: isize,
    fetch_url: F,
) -> ProfileSelection {
    let modes = s.app_modes.clone().unwrap_or_default();
    let selection = resolve_with_provider(&modes, exe, title, window, fetch_url);
    apply_selection(s, &selection);
    log_selection(&selection, exe);
    selection
}

/// Apply the first matching per-app rule for an explicit target app (legacy
/// callers without a page URL).
pub fn apply_overrides_for(s: &mut crate::settings::Settings, exe: &str, title: &str) {
    let _ = apply_overrides_for_context(s, exe, title, None);
}

/// Normalize, bound and de-duplicate stored profiles. Domain profiles accept
/// app identifiers, host patterns (50 max, 255 chars each) and an optional
/// path prefix.
pub fn sanitize_modes(modes: Vec<AppMode>) -> Vec<AppMode> {
    let mut out = Vec::new();
    for (index, mut mode) in modes.into_iter().take(MAX_MODES).enumerate() {
        mode.id = mode
            .id
            .take()
            .map(|value| value.trim().chars().take(64).collect::<String>())
            .filter(|value| !value.is_empty())
            .or_else(|| Some(format!("profile-{}", index + 1)));
        if let Some(limit) = mode.cleanup_skip_max_chars {
            mode.cleanup_skip_max_chars = Some(limit.clamp(10, 2000));
        }
        if mode.is_domain() {
            mode.match_type = Some("domain".into());
            mode.match_ = mode.match_.trim().chars().take(256).collect();
            let mut bundles: Vec<String> = Vec::new();
            for raw in std::mem::take(&mut mode.bundle_ids) {
                if bundles.len() >= MAX_BUNDLE_IDS {
                    break;
                }
                let bundle = raw
                    .trim()
                    .to_lowercase()
                    .chars()
                    .take(MAX_BUNDLE_ID_CHARS)
                    .collect::<String>();
                if !bundle.is_empty() && !bundles.contains(&bundle) {
                    bundles.push(bundle);
                }
            }
            mode.bundle_ids = bundles;
            let mut hosts: Vec<String> = Vec::new();
            for raw in std::mem::take(&mut mode.host_patterns) {
                if hosts.len() >= MAX_HOST_PATTERNS {
                    break;
                }
                if let Some(host) = normalize_host_pattern(&raw) {
                    if !hosts.contains(&host) {
                        hosts.push(host);
                    }
                }
            }
            mode.host_patterns = hosts;
            mode.path_prefix = mode.path_prefix.as_deref().and_then(normalize_path_prefix);
        } else {
            mode.match_type = None;
            mode.match_ = mode.match_.trim().chars().take(256).collect();
            mode.bundle_ids.clear();
            mode.host_patterns.clear();
            mode.path_prefix = None;
        }
        out.push(mode);
    }
    out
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
pub fn window_title(window: isize) -> String {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowTextW;
    if window == 0 {
        return String::new();
    }
    let hwnd = HWND(window as *mut core::ffi::c_void);
    unsafe {
        let mut title_buf = vec![0u16; 512];
        let n = GetWindowTextW(hwnd, &mut title_buf);
        String::from_utf16_lossy(&title_buf[..n.max(0) as usize])
    }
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

/// Read the best-effort browser page URL for a window on Windows through UI
/// Automation (the address bar is an Edit control whose ValuePattern holds
/// the page address). Returns `None` when accessibility is unavailable or no
/// http(s) address is found; never logs the value.
#[cfg(windows)]
pub fn page_url_for_window(window: isize) -> Option<String> {
    use windows::core::Interface;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationValuePattern, TreeScope_Descendants,
        UIA_ControlTypePropertyId, UIA_EditControlTypeId, UIA_ValuePatternId,
    };
    if window == 0 {
        return None;
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let root = automation
            .ElementFromHandle(HWND(window as *mut core::ffi::c_void))
            .ok()?;
        let condition = automation
            .CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &VARIANT::from(UIA_EditControlTypeId.0),
            )
            .ok()?;
        let elements = root.FindAll(TreeScope_Descendants, &condition).ok()?;
        let count = elements.Length().ok()?.min(64);
        for index in 0..count {
            let Ok(element) = elements.GetElement(index) else {
                continue;
            };
            let Ok(pattern) = element.GetCurrentPattern(UIA_ValuePatternId) else {
                continue;
            };
            let Ok(pattern) = pattern.cast::<IUIAutomationValuePattern>() else {
                continue;
            };
            let Ok(value) = pattern.CurrentValue() else {
                continue;
            };
            let value = value.to_string();
            let trimmed = value.trim();
            if trimmed.len() <= MAX_URL_CHARS
                && (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
            {
                return Some(trimmed.to_string());
            }
        }
        None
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
pub fn window_title(window: isize) -> String {
    if window == 0 {
        return String::new();
    }
    std::process::Command::new("xdotool")
        .args(["getwindowname", &window.to_string()])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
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

#[cfg(target_os = "macos")]
pub fn foreground_app() -> (String, String) {
    let exe = crate::macos::frontmost_exe_path().unwrap_or_default();
    let pid = crate::macos::frontmost_pid();
    // Window titles need Screen Recording permission on modern macOS. Fall
    // back to the application name and bundle id so rules still get a stable
    // app identifier instead of silently matching an empty title.
    let title = crate::macos::window_title(pid)
        .filter(|title| !title.is_empty())
        .or_else(|| crate::macos::frontmost_name())
        .or_else(|| crate::macos::frontmost_bundle_id())
        .unwrap_or_default();
    (exe, title)
}

#[cfg(all(not(windows), not(target_os = "linux"), not(target_os = "macos")))]
pub fn foreground_app() -> (String, String) {
    (String::new(), String::new())
}

#[cfg(target_os = "macos")]
pub fn window_title(window: isize) -> String {
    if window == 0 {
        return String::new();
    }
    crate::macos::window_title(window as i32).unwrap_or_default()
}

#[cfg(all(not(windows), not(target_os = "linux"), not(target_os = "macos")))]
pub fn window_title(_window: isize) -> String {
    String::new()
}

/// Active browser URL lookup is implemented on Windows (UI Automation);
/// elsewhere the resolver falls back to the app profile.
#[cfg(not(windows))]
pub fn page_url_for_window(_window: isize) -> Option<String> {
    None
}

/// macOS identifies the target by the frontmost application's process id.
#[cfg(target_os = "macos")]
pub fn exe_of_window(window: isize) -> String {
    if window == 0 {
        return String::new();
    }
    crate::macos::exe_path_for_pid(window as i32).unwrap_or_default()
}

/// Platforms without a window-to-process lookup: the target stays unknown.
#[cfg(all(not(windows), not(target_os = "linux"), not(target_os = "macos")))]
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
mod tests {
    use super::*;
    use crate::settings::Settings;

    fn mode_app(pattern: &str) -> AppMode {
        AppMode {
            match_: pattern.into(),
            ..Default::default()
        }
    }

    fn mode_domain(id: &str, bundles: &[&str], hosts: &[&str], path: Option<&str>) -> AppMode {
        AppMode {
            id: Some(id.into()),
            match_type: Some("domain".into()),
            bundle_ids: bundles.iter().map(|b| b.to_string()).collect(),
            host_patterns: hosts.iter().map(|h| h.to_string()).collect(),
            path_prefix: path.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn app_mode_can_enable_custom_prompt_formatting() {
        let mut s = Settings::default();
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

        let mut s = Settings::default();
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
        let mut s = Settings::default();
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

    #[test]
    fn url_normalizer_keeps_host_and_path_only() {
        let parsed =
            normalize_page_url("https://User:Pass@Chat.Example.com:443/room/42?token=abc#x")
                .expect("url parses");
        assert_eq!(parsed.host, "chat.example.com");
        assert_eq!(parsed.path, "/room/42");
        let text = format!("{parsed:?}");
        assert!(!text.contains("token"));
        assert!(!text.contains("Pass"));
        assert!(!text.contains("room/42?"));
        assert_eq!(normalize_page_url(""), Err("url_empty"));
        assert_eq!(normalize_page_url("not a url"), Err("url_parse"));
        assert_eq!(
            normalize_page_url("file:///C:/secret.txt"),
            Err("url_scheme")
        );
    }

    #[test]
    fn resolver_priority_is_domain_app_default_and_uses_expected_fields() {
        let modes = vec![
            mode_app("chrome"),
            mode_domain("chat", &["chrome"], &["example.com"], None),
        ];
        let s = resolve_profile(
            &modes,
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            "Chrome",
            Some("https://chat.example.com/room/42?token=abc"),
        );
        assert_eq!(s.context.matched_by, "domain");
        assert_eq!(s.context.profile_id.as_deref(), Some("chat"));
        assert_eq!(s.context.host.as_deref(), Some("chat.example.com"));
        assert_eq!(s.context.app_bundle_id, "chrome");

        let app = resolve_profile(
            &modes,
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            "Chrome",
            Some("https://other.org/room/42"),
        );
        assert_eq!(app.context.matched_by, "app");
        assert_eq!(app.context.profile_id.as_deref(), Some("app-1"));
        assert_eq!(app.context.host.as_deref(), Some("other.org"));
        assert_eq!(app.context.reason.as_deref(), Some("host_no_match"));

        let default = resolve_profile(&[], "notepad.exe", "", None);
        assert_eq!(default.context.matched_by, "default");
        assert_eq!(default.context.profile_id, None);
        assert_eq!(default.context.app_bundle_id, "notepad");
        assert!(default.mode.is_none());
    }

    #[test]
    fn domain_profile_requires_matching_bundle_and_domain_boundary() {
        let modes = vec![
            mode_domain("chrome-site", &["chrome"], &["example.com"], None),
            mode_domain(
                "kube",
                &["com.google.chrome"],
                &["*.example.com"],
                Some("/app"),
            ),
        ];
        let chrome = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
        let s = resolve_profile(
            &modes,
            chrome,
            "",
            Some("https://chat.example.com/app/users?q=1"),
        );
        assert_eq!(s.context.matched_by, "domain");
        assert_eq!(s.context.profile_id.as_deref(), Some("kube"));
        let boundary = resolve_profile(&modes, chrome, "", Some("https://notexample.com/"));
        assert_ne!(boundary.context.matched_by, "domain");
        let foreign = resolve_profile(
            &modes,
            r"C:\Program Files\Mozilla Firefox\firefox.exe",
            "Firefox",
            Some("https://chat.example.com/app"),
        );
        assert_ne!(foreign.context.matched_by, "domain");
        assert_eq!(foreign.context.matched_by, "default");
        let wrong_path =
            resolve_profile(&modes, chrome, "", Some("https://chat.example.com/other"));
        assert_eq!(
            wrong_path.context.profile_id.as_deref(),
            Some("chrome-site")
        );
    }

    #[test]
    fn domain_conflicts_resolve_by_host_then_path_then_declaration_order() {
        let modes = vec![
            mode_domain("broad", &["chrome"], &["example.com"], Some("/app/v2")),
            mode_domain("specific-host", &["chrome"], &["chat.example.com"], None),
            mode_domain("same-host-short", &["chrome"], &["chat.example.com"], None),
            mode_domain(
                "deep-path",
                &["chrome"],
                &["chat.example.com"],
                Some("/room/42"),
            ),
            mode_domain(
                "same-host",
                &["chrome"],
                &["chat.example.com"],
                Some("/room"),
            ),
        ];
        let url = "https://chat.example.com/room/42/thread";
        let first = resolve_profile(&modes, "chrome.exe", "", Some(url));
        assert_eq!(first.context.profile_id.as_deref(), Some("deep-path"));
        let again = resolve_profile(&modes, "chrome.exe", "", Some(url));
        assert_eq!(first.context.profile_id, again.context.profile_id);

        let tie = vec![
            mode_domain("first", &["chrome"], &["chat.example.com"], None),
            mode_domain("second", &["chrome"], &["chat.example.com"], None),
        ];
        assert_eq!(
            resolve_profile(&tie, "chrome.exe", "", Some("https://chat.example.com/"))
                .context
                .profile_id
                .as_deref(),
            Some("first")
        );
    }

    #[test]
    fn missing_or_unparsable_url_falls_back_to_app_without_url_text() {
        let modes = vec![
            mode_app("chrome"),
            mode_domain("chat", &["chrome"], &["example.com"], None),
        ];
        for (url, reason) in [
            (None, "url_missing"),
            (Some(""), "url_empty"),
            (Some("https://[bad"), "url_parse"),
            (Some("chrome://settings/secret-token"), "url_scheme"),
        ] {
            let s = resolve_profile(&modes, "chrome.exe", "", url);
            assert_eq!(s.context.matched_by, "app", "{url:?}");
            assert_eq!(s.context.profile_id.as_deref(), Some("app-1"));
            assert_eq!(s.context.reason.as_deref(), Some(reason));
            let line = format!(
                "app mode: domain profile skipped ({}); app fallback used",
                s.context.reason.as_deref().unwrap_or("")
            );
            let safe = crate::crash::sanitize(&line);
            assert!(!safe.contains("secret-token"));
            assert!(!safe.contains("chrome://"));
        }
    }

    #[test]
    fn selection_snapshot_has_context_and_domain_gate_wins_over_app_key() {
        let mut settings = Settings::default();
        settings.app_modes = Some(vec![
            AppMode {
                id: Some("chrome-app".into()),
                match_: "chrome".into(),
                style: Some("chat".into()),
                post_insert: Some(PostInsert {
                    enabled: true,
                    key: "return".into(),
                    delay_ms: 100,
                }),
                ..Default::default()
            },
            AppMode {
                id: Some("site-chat".into()),
                match_type: Some("domain".into()),
                bundle_ids: vec!["chrome".into()],
                host_patterns: vec!["chat.example.com".into()],
                style: Some("letter".into()),
                post_insert: None,
                ..Default::default()
            },
        ]);
        let chrome = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
        let site = apply_overrides_for_context(
            &mut settings,
            chrome,
            "Chat",
            Some("https://chat.example.com/room?token=secret"),
        );
        assert_eq!(site.context.matched_by, "domain");
        assert_eq!(site.context.profile_id.as_deref(), Some("site-chat"));
        assert_eq!(site.context.host.as_deref(), Some("chat.example.com"));
        assert_eq!(site.context.app_bundle_id, "chrome");
        assert_eq!(settings.postprocess_style.as_deref(), Some("letter"));
        assert!(settings.post_insert.is_none());

        let mut other = settings.clone();
        let app = apply_overrides_for_context(
            &mut other,
            chrome,
            "Other",
            Some("https://other.example.com/"),
        );
        assert_eq!(app.context.matched_by, "app");
        assert_eq!(app.context.profile_id.as_deref(), Some("chrome-app"));
        assert_eq!(app.context.host.as_deref(), Some("other.example.com"));
        assert_eq!(
            other.post_insert.as_ref().and_then(|p| p.normalized()),
            Some(("return", 100))
        );
    }

    #[test]
    fn provider_path_keeps_post_insert_gate_and_old_profiles_load() {
        let modes = vec![
            AppMode {
                id: Some("chrome-app".into()),
                match_: "chrome".into(),
                post_insert: Some(PostInsert {
                    enabled: true,
                    key: "return".into(),
                    delay_ms: 100,
                }),
                ..Default::default()
            },
            mode_domain("site-chat", &["chrome"], &["chat.example.com"], None),
        ];
        let chrome = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
        let domain = resolve_with_provider(&modes, chrome, "", 42, |_| {
            Some("https://chat.example.com/room/42?token=secret".into())
        });
        assert_eq!(domain.context.matched_by, "domain");
        assert_eq!(domain.context.profile_id.as_deref(), Some("site-chat"));
        assert_eq!(domain.context.host.as_deref(), Some("chat.example.com"));
        let app = resolve_with_provider(&modes, chrome, "", 42, |_| None);
        assert_eq!(app.context.matched_by, "app");
        assert_eq!(app.context.reason.as_deref(), Some("url_missing"));
        let mut settings = Settings::default();
        apply_selection(&mut settings, &app);
        assert_eq!(
            settings.post_insert.as_ref().and_then(|p| p.normalized()),
            Some(("return", 100))
        );
        apply_selection(&mut settings, &domain);
        assert!(settings.post_insert.is_none());

        let old: AppMode = serde_json::from_str(r#"{"match":"telegram","style":"clean"}"#).unwrap();
        assert!(!old.is_domain());
        assert!(old.bundle_ids.is_empty());
        assert!(old.host_patterns.is_empty());
        assert_eq!(old.match_, "telegram");
    }

    #[test]
    fn app_mode_carries_per_app_output_pipeline() {
        let mut s = Settings::default();
        let mode = AppMode {
            match_: "code".into(),
            output_steps: Some(vec![crate::output_pipeline::PipelineStep {
                id: "dictionary".into(),
                enabled: true,
            }]),
            ..Default::default()
        };
        apply_mode(&mut s, &mode);
        let steps = s.output_steps.expect("steps");
        assert_eq!(steps[0].id, "dictionary");
        assert!(steps[0].enabled);
        assert!(steps
            .iter()
            .any(|step| step.id == "cleanup" && !step.enabled));
    }

    #[test]
    fn sanitize_modes_normalizes_domain_rules_and_limits() {
        let mut domain = mode_domain(
            "",
            &["Chrome", "chrome", "CHROME.EXE", "com.google.Chrome"],
            &[
                "https://Chat.Example.com/room?x=1",
                "*.example.com",
                "bad host",
            ],
            Some("room/"),
        );
        domain
            .host_patterns
            .extend((0..60).map(|i| format!("site{i}.example.org")));
        let modes = sanitize_modes(vec![
            mode_app("  Telegram  "),
            domain,
            mode_domain("empty", &[], &[], None),
        ]);
        assert_eq!(modes.len(), 3);
        assert_eq!(modes[0].match_, "Telegram");
        assert_eq!(modes[0].id.as_deref(), Some("profile-1"));
        assert_eq!(modes[1].id.as_deref(), Some("profile-2"));
        assert_eq!(
            modes[1].bundle_ids,
            vec![
                "chrome".to_string(),
                "chrome.exe".to_string(),
                "com.google.chrome".to_string()
            ]
        );
        assert_eq!(modes[1].host_patterns[0], "chat.example.com");
        assert_eq!(modes[1].host_patterns[1], "example.com");
        assert_eq!(modes[1].host_patterns.len(), MAX_HOST_PATTERNS);
        assert_eq!(modes[1].path_prefix.as_deref(), Some("/room"));
        assert_eq!(modes[2].path_prefix, None);
    }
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
