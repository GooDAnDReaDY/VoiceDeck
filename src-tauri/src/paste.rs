//! Paste engine (#9): clipboard snapshot/restore, privacy formats that keep
//! dictation out of Win+V and cloud clipboard, elevated-window detection,
//! and a Unicode typing fallback. Auto-runs after each transcription.
//!
//! Reliable path: the transcript is published as a delayed-render promise and
//! restored after the target reads it (WM_RENDERFORMAT read receipt); the
//! fixed-delay snapshot path remains as a fallback.

/// Outcome of a synthetic injection, used to keep history/overlay honest.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum TypeOutcome {
    Full,
    Partial,
    Failed,
}

use std::cell::RefCell;

use crate::insert_protocol::InsertionPolicy;

thread_local! {
    /// Reason from the last verified-insertion stop on this worker thread
    /// (#569), consumed by the streaming loop before it reports a failure.
    static LAST_TYPE_STOP: RefCell<Option<&'static str>> = const { RefCell::new(None) };
}

pub(crate) fn take_last_type_stop() -> Option<&'static str> {
    LAST_TYPE_STOP.with(|cell| cell.borrow_mut().take())
}

fn clear_type_stop() {
    LAST_TYPE_STOP.with(|cell| *cell.borrow_mut() = None);
}

#[cfg_attr(not(windows), allow(dead_code))]
fn record_type_stop(reason: &'static str) {
    LAST_TYPE_STOP.with(|cell| *cell.borrow_mut() = Some(reason));
}

/// Window and time of the last successful insertion (#324).
static LAST_INSERT: std::sync::Mutex<Option<(isize, std::time::Instant)>> =
    std::sync::Mutex::new(None);

pub(crate) fn note_insert(window: isize) {
    // Window 0 means the target was unknown. Recording it would let Ctrl+Z
    // undo whatever happens to be focused later.
    if window == 0 {
        return;
    }
    if let Ok(mut guard) = LAST_INSERT.lock() {
        *guard = Some((window, std::time::Instant::now()));
    }
}

/// Undo the last insertion with Ctrl+Z, but only in the same window and only
/// within two minutes, so a stray press cannot undo an unrelated edit.
pub fn undo_last_dictation() -> Result<(), String> {
    let (window, at) = LAST_INSERT
        .lock()
        .ok()
        .and_then(|guard| *guard)
        .ok_or("there is no recent insertion to undo")?;
    if at.elapsed() > std::time::Duration::from_secs(120) {
        return Err("the last insertion is too old to undo".into());
    }
    if window == 0 {
        return Err("the insertion target is unknown".into());
    }
    let foreground = foreground_window();
    if foreground != window {
        return Err("focus is not in the window where the text was inserted".into());
    }
    send_undo()
}

/// `restore` (default) snapshots and restores the clipboard; `leave` keeps
/// the transcript on it (#143).
pub(crate) fn restore_clipboard_for(handling: &str) -> bool {
    handling != "leave"
}

/// Typing paths must not inject control characters: a newline presses Enter
/// in terminals and chat apps, ESC hijacks shells. Windows and Linux typing
/// sinks share this normalization.
/// A paste was aborted because the foreground window changed between the
/// recording start and the injection moment.
pub(crate) const WINDOW_CHANGED: &str = "target window changed";

/// Clipboard paste put the transcript on the clipboard but the synthetic
/// Ctrl+V could not be delivered (Wayland compositor without
/// zwp_virtual_keyboard_v1, e.g. KDE Plasma). The clipboard is kept intact.
pub(crate) const CLIPBOARD_FALLBACK: &str = "transcript is on the clipboard";

/// Clipboard paste put the transcript on the clipboard, but the synthetic
/// Ctrl+V could not be delivered to the target (an elevated window, lost
/// focus). The clipboard is restored; the caller reports the failure (#675).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const CTRL_V_NOT_SENT: &str = "paste: Ctrl+V was not sent";

pub(crate) fn flatten_control_chars(text: &str) -> String {
    text.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Clipboard paths keep line structure, but C0/C1 control characters must
/// not reach CF_UNICODETEXT or a clipboard target: NUL truncates, ESC can be
/// interpreted by terminals that accept pasted text.
pub(crate) fn sanitize_clipboard_text(text: &str) -> String {
    text.chars()
        .filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\r' | '\t'))
        .collect()
}

/// True when an X11/Wayland clipboard target list advertises something other
/// than plain text: images, files, rich text or application payloads. Such a
/// clipboard is not replaced by the typing path (#677).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn non_text_targets(targets: &str) -> bool {
    targets.to_ascii_lowercase().lines().any(|line| {
        let line = line.trim();
        line.starts_with("image/")
            || line.starts_with("text/uri-list")
            || line.starts_with("text/html")
            || line.starts_with("text/rtf")
            || line.starts_with("application/")
    })
}

/// Text that should actually appear in the target field for this paste path.
/// Direct/terminal typing flattens control characters; clipboard pastes keep
/// line breaks but drop C0 controls. With Punto Switcher running the typing
/// paths turn into the clipboard path (#683), and the expectation follows.
pub(crate) fn expected_pasted_text(
    text: &str,
    method: &str,
    terminal_direct: bool,
    target_exe: &str,
) -> String {
    let punto = punto_switcher_running();
    let method = effective_paste_method(method, punto);
    let is_terminal = crate::result_panel::is_terminal_exe(target_exe);
    let typed_path =
        method == "direct" || method == "type" || (terminal_direct && is_terminal && !punto);
    if typed_path {
        return flatten_control_chars(text);
    }
    if is_terminal {
        sanitize_clipboard_text(&flatten_control_chars(text))
    } else {
        sanitize_clipboard_text(text)
    }
}

/// Executable names of Punto Switcher (Yandex Punto Switcher and its
/// successors): the process name starts with "punto".
#[cfg_attr(not(windows), allow(dead_code))]
fn is_punto_process_name(exe_name: &str) -> bool {
    let name = exe_name.trim().to_ascii_lowercase();
    matches!(name.as_str(), "punto.exe" | "puntoswitcher.exe")
}

/// True when a Punto Switcher process is running on this machine (#683).
/// Punto watches keyboard input and rewrites words it takes for a wrong
/// keyboard layout, which spoils text typed character by character.
#[cfg(windows)]
pub(crate) fn punto_switcher_running() -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return false;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = false;
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|c| *c == 0)
                    .unwrap_or(entry.szExeFile.len());
                if is_punto_process_name(&String::from_utf16_lossy(&entry.szExeFile[..len])) {
                    found = true;
                    break;
                }
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
        found
    }
}

#[cfg(not(windows))]
pub(crate) fn punto_switcher_running() -> bool {
    false
}

/// The insertion method actually used: the typing method goes through the
/// clipboard while Punto Switcher is running (#683), because its `SendInput`
/// keystrokes would be rewritten.
#[cfg_attr(not(windows), allow(dead_code))]
fn effective_paste_method(method: &str, punto_running: bool) -> &str {
    if (method == "direct" || method == "type") && punto_running {
        "clipboard"
    } else {
        method
    }
}

/// Post-insert keys are withheld while an input method composes: Return
/// confirms the composition, Escape cancels it and Tab picks a candidate,
/// so the key would never reach the target form (#679).
#[cfg_attr(not(windows), allow(dead_code))]
fn ime_blocks_post_insert(composing: bool) -> Result<(), String> {
    if composing {
        Err("an input method is composing; the key was not sent".into())
    } else {
        Ok(())
    }
}

#[cfg(windows)]
mod imp {
    use super::{flatten_control_chars, record_type_stop, sanitize_clipboard_text};
    use std::sync::{mpsc::Sender, Arc, Mutex, Once};
    use std::time::{Duration, Instant};
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{
        SetLastError, ERROR_SUCCESS, HANDLE, HGLOBAL, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
    };
    use windows::Win32::Security::TOKEN_QUERY;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardOwner,
        GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard,
        RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
        VIRTUAL_KEY, VK_C, VK_CONTROL, VK_V, VK_Z,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClassNameW,
        GetDesktopWindow, GetForegroundWindow, GetGUIThreadInfo, GetMessageW, GetWindowLongPtrW,
        GetWindowThreadProcessId, KillTimer, PostQuitMessage, RegisterClassW, SendMessageTimeoutW,
        SetTimer, SetWindowLongPtrW, GUITHREADINFO, GWLP_USERDATA, GWL_STYLE, HWND_MESSAGE, MSG,
        SMTO_ABORTIFHUNG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_DESTROYCLIPBOARD, WM_RENDERALLFORMATS,
        WM_RENDERFORMAT, WM_TIMER, WNDCLASSW,
    };

    const CF_UNICODETEXT: u32 = 13;
    const CF_BITMAP: u32 = 2;
    const CF_DIB: u32 = 8;
    const CF_HDROP: u32 = 15;

    pub(super) fn foreground_elevated() -> bool {
        unsafe {
            let hwnd = GetForegroundWindow();
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 {
                return false;
            }
            let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return true; // cannot even query: treat as elevated
            };
            // PROCESS_QUERY_LIMITED_INFORMATION succeeds across the integrity
            // boundary, so opening the process proves nothing. Opening the
            // process token fails for elevated processes: that is the signal.
            let mut token = HANDLE::default();
            let elevated = match OpenProcessToken(handle, TOKEN_QUERY, &mut token) {
                Err(_) => true,
                Ok(()) => {
                    let _ = windows::Win32::Foundation::CloseHandle(token);
                    false
                }
            };
            let _ = windows::Win32::Foundation::CloseHandle(handle);
            elevated
        }
    }

    fn clipboard_has_non_text() -> bool {
        unsafe {
            if OpenClipboard(None).is_err() {
                return false;
            }
            let mut fmt = 0u32;
            loop {
                fmt = EnumClipboardFormats(fmt);
                if fmt == 0 {
                    break;
                }
                if fmt == CF_BITMAP || fmt == CF_DIB || fmt == CF_HDROP {
                    let _ = CloseClipboard();
                    return true;
                }
            }
            let _ = CloseClipboard();
            false
        }
    }

    /// Read CF_UNICODETEXT while the clipboard is already open.
    fn clipboard_get_text_open() -> Option<String> {
        unsafe {
            let mut out = None;
            if IsClipboardFormatAvailable(CF_UNICODETEXT).is_ok() {
                if let Ok(handle) = GetClipboardData(CF_UNICODETEXT) {
                    let h = HGLOBAL(handle.0);
                    let ptr = GlobalLock(h) as *const u16;
                    if !ptr.is_null() {
                        // Clipboard data is owned by another process and is
                        // not guaranteed to be NUL-terminated. Bound the scan
                        // by the HGLOBAL size instead of reading past it.
                        let max_units = (GlobalSize(h) / std::mem::size_of::<u16>()) as usize;
                        let mut len = 0usize;
                        while len < max_units && *ptr.add(len) != 0 {
                            len += 1;
                        }
                        let slice = std::slice::from_raw_parts(ptr, len);
                        out = Some(String::from_utf16_lossy(slice));
                        let _ = GlobalUnlock(h);
                    }
                }
            }
            out
        }
    }

    fn clipboard_get_text() -> Option<String> {
        unsafe {
            if OpenClipboard(None).is_err() {
                return None;
            }
            let out = clipboard_get_text_open();
            let _ = CloseClipboard();
            out
        }
    }

    fn clipboard_set_handle(fmt: u32, bytes: &[u8]) -> bool {
        unsafe {
            let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).unwrap_or_default();
            if h.is_invalid() {
                return false;
            }
            let ptr = GlobalLock(h) as *mut u8;
            if ptr.is_null() {
                let _ = windows::Win32::Foundation::GlobalFree(Some(h));
                return false;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
            let _ = GlobalUnlock(h);
            if SetClipboardData(fmt, Some(HANDLE(h.0))).is_err() {
                let _ = windows::Win32::Foundation::GlobalFree(Some(h));
                return false;
            }
            // Ownership transferred to the clipboard.
            true
        }
    }

    /// Put text on the clipboard with privacy markers. Replaces all content.
    /// Write the transcript text plus the clipboard-privacy markers. The
    /// clipboard must already be open.
    fn write_text_and_privacy_markers(text: &str) -> bool {
        unsafe {
            let mut utf16: Vec<u16> = text.encode_utf16().collect();
            utf16.push(0);
            let bytes: Vec<u8> = utf16.iter().flat_map(|u| u.to_le_bytes()).collect();
            let ok = clipboard_set_handle(CF_UNICODETEXT, &bytes);
            // Privacy: keep dictation out of clipboard history / cloud sync.
            for name in [
                "ExcludeClipboardContentFromMonitorProcessing",
                "CanIncludeInClipboardHistory",
                "CanUploadToCloudClipboard",
            ] {
                let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
                let fmt = RegisterClipboardFormatW(windows::core::PCWSTR(wide.as_ptr()));
                if fmt != 0 {
                    clipboard_set_handle(fmt, &0u32.to_le_bytes());
                }
            }
            ok
        }
    }

    fn clipboard_set_private_text(text: &str) -> bool {
        unsafe {
            if OpenClipboard(None).is_err() {
                return false;
            }
            if EmptyClipboard().is_err() {
                let _ = CloseClipboard();
                return false;
            }
            let ok = write_text_and_privacy_markers(text);
            let _ = CloseClipboard();
            ok
        }
    }

    /// Write `text` (or clear the text with `None`) while keeping the
    /// non-text formats that are on the clipboard right now: restoring the
    /// text after a paste must not drop an image, HTML or a custom format
    /// (#677).
    fn clipboard_set_text_keeping_formats(text: Option<&str>) -> bool {
        unsafe {
            if OpenClipboard(None).is_err() {
                return false;
            }
            let keep = snapshot_open_formats();
            if EmptyClipboard().is_err() {
                let _ = CloseClipboard();
                return false;
            }
            let ok = match text {
                Some(text) => write_text_and_privacy_markers(text),
                None => true,
            };
            clipboard_apply_formats(&keep);
            let _ = CloseClipboard();
            ok
        }
    }

    /// Snapshot every non-text, global-memory format from the (open)
    /// clipboard: images, file lists, registered private formats. Text
    /// formats are ours to replace; handle-based bitmaps and metafiles
    /// are skipped (bitmap apps always provide DIB alongside).
    fn snapshot_open_formats() -> Vec<(u32, Vec<u8>)> {
        unsafe {
            const CF_TEXT: u32 = 1;
            const CF_METAFILEPICT: u32 = 3;
            const CF_OEMTEXT: u32 = 10;
            const CF_ENHMETAFILE: u32 = 14;
            const CF_DSPTEXT: u32 = 0x0081;
            const CF_DSPBITMAP: u32 = 0x0082;
            const CF_DSPMETAFILEPICT: u32 = 0x0083;
            const CF_DSPENHMETAFILE: u32 = 0x008E;
            let mut out = Vec::new();
            let mut total = 0usize;
            let mut fmt = EnumClipboardFormats(0);
            while fmt != 0 {
                let managed = matches!(
                    fmt,
                    CF_UNICODETEXT
                        | CF_TEXT
                        | CF_OEMTEXT
                        | CF_BITMAP
                        | CF_METAFILEPICT
                        | CF_ENHMETAFILE
                        | CF_DSPTEXT
                        | CF_DSPBITMAP
                        | CF_DSPMETAFILEPICT
                        | CF_DSPENHMETAFILE
                );
                if !managed {
                    if let Ok(h) = GetClipboardData(fmt) {
                        let hg = windows::Win32::Foundation::HGLOBAL(h.0);
                        let size = GlobalSize(hg) as usize;
                        // A generous per-format ceiling keeps a hostile
                        // source from ballooning our memory.
                        // A per-format ceiling plus a session-wide budget
                        // keep a hostile source from ballooning memory.
                        if size > 0 && size <= 64 * 1024 * 1024 && total + size <= 256 * 1024 * 1024
                        {
                            let ptr = GlobalLock(hg) as *const u8;
                            if !ptr.is_null() {
                                out.push((fmt, std::slice::from_raw_parts(ptr, size).to_vec()));
                                let _ = GlobalUnlock(hg);
                                total += size;
                            }
                        }
                    }
                }
                fmt = EnumClipboardFormats(fmt);
            }
            out
        }
    }

    fn clipboard_apply_formats(formats: &[(u32, Vec<u8>)]) {
        for (fmt, bytes) in formats {
            clipboard_set_handle(*fmt, bytes);
        }
    }

    /// Replace the clipboard text while preserving the non-text content
    /// that was there: images and file lists are snapshotted before the
    /// clear and re-applied next to the transcript (audit M9).
    fn clipboard_set_transcript(text: &str) -> bool {
        unsafe {
            if OpenClipboard(None).is_err() {
                return false;
            }
            let keep = snapshot_open_formats();
            if EmptyClipboard().is_err() {
                let _ = CloseClipboard();
                return false;
            }
            let ok = write_text_and_privacy_markers(text);
            clipboard_apply_formats(&keep);
            let _ = CloseClipboard();
            ok
        }
    }

    /// Copy-only path used by tray quick actions (no paste, no restore dance).
    /// Copy the current selection without keeping it on the clipboard:
    /// snapshot the text and non-text formats, send Ctrl+C, wait for the
    /// target to publish the selection, then restore the previous content.
    pub fn copy_selection() -> Result<String, String> {
        // Snapshot first: clipboard_get_text opens and closes the clipboard
        // itself, so a later snapshot would see no formats and an image or
        // file list would be lost on restore.
        let (keep, sequence) = unsafe {
            if OpenClipboard(None).is_err() {
                return Err("clipboard is busy".into());
            }
            let keep = snapshot_open_formats();
            let sequence = GetClipboardSequenceNumber();
            let _ = CloseClipboard();
            (keep, sequence)
        };
        let previous_text = clipboard_get_text();
        if !send_ctrl_c() {
            return Err("could not send Ctrl+C".into());
        }
        let mut found = None;
        let mut copied_sequence = None;
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(25));
            // A sequence-number change detects the copy even when the
            // selected text is identical to the previous clipboard.
            let current = unsafe { GetClipboardSequenceNumber() };
            if current != sequence {
                found = clipboard_get_text().filter(|text| !text.trim().is_empty());
                copied_sequence = Some(current);
                break;
            }
        }
        // A foreign write during the wait must survive: restore only while
        // the clipboard still holds what our own Ctrl+C produced. Check the
        // sequence number while our window owns the open clipboard so no
        // foreign write can slip between the check and EmptyClipboard.
        unsafe {
            if OpenClipboard(Some(GetDesktopWindow())).is_ok() {
                let current = GetClipboardSequenceNumber();
                let ours = match copied_sequence {
                    Some(sequence) => current == sequence,
                    None => current == sequence,
                };
                if ours {
                    let _ = EmptyClipboard();
                    if let Some(text) = previous_text.as_deref() {
                        let mut utf16: Vec<u16> = text.encode_utf16().collect();
                        utf16.push(0);
                        let bytes: Vec<u8> = utf16.iter().flat_map(|u| u.to_le_bytes()).collect();
                        let _ = clipboard_set_handle(CF_UNICODETEXT, &bytes);
                    }
                    clipboard_apply_formats(&keep);
                }
                let _ = CloseClipboard();
            }
        }
        found
            .filter(|t| !t.trim().is_empty())
            .ok_or_else(|| "no text selected".into())
    }

    pub fn current_clipboard_text() -> Option<String> {
        clipboard_get_text()
    }

    pub fn copy_text(text: &str) -> Result<(), String> {
        if clipboard_set_private_text(text) {
            Ok(())
        } else {
            Err("clipboard: could not copy text".into())
        }
    }

    /// Atomically compare the clipboard with `expected` and restore `previous`
    /// while the clipboard is locked (#524). A concurrent copy from another
    /// process either happened before the lock (mismatch -> no restore) or
    /// waits until we release it.
    pub fn restore_if_matches(expected: &str, previous: Option<&str>) -> bool {
        unsafe {
            // EmptyClipboard assigns ownership to the window that opened the
            // clipboard; NULL owner makes SetClipboardData fail by contract.
            if OpenClipboard(Some(GetDesktopWindow())).is_err() {
                return false;
            }
            let current = clipboard_get_text_open();
            if current.as_deref() != Some(expected) {
                let _ = CloseClipboard();
                return false;
            }
            // Keep the non-text formats (images, HTML, custom formats) that
            // are on the board: restoring the previous text must not drop
            // them (#677).
            let keep = snapshot_open_formats();
            if EmptyClipboard().is_err() {
                let _ = CloseClipboard();
                return false;
            }
            let restored = match previous {
                Some(text) => write_text_and_privacy_markers(text),
                None => true,
            };
            clipboard_apply_formats(&keep);
            let _ = CloseClipboard();
            restored
        }
    }

    fn key_input(vk: VIRTUAL_KEY, up: bool) -> INPUT {
        let mut input = INPUT::default();
        input.r#type = INPUT_KEYBOARD;
        input.Anonymous.ki = KEYBDINPUT {
            wVk: vk,
            dwFlags: if up {
                KEYEVENTF_KEYUP
            } else {
                Default::default()
            },
            ..Default::default()
        };
        input
    }

    fn send_ctrl_v() -> bool {
        let inputs = [
            key_input(VK_CONTROL, false),
            key_input(VK_V, false),
            key_input(VK_V, true),
            key_input(VK_CONTROL, true),
        ];
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent as usize != inputs.len() {
            // A partial injection must still release Ctrl, otherwise the
            // modifier stays stuck for the target application.
            let release = [key_input(VK_CONTROL, true)];
            unsafe { SendInput(&release, std::mem::size_of::<INPUT>() as i32) };
            return false;
        }
        true
    }

    fn send_ctrl_c() -> bool {
        let inputs = [
            key_input(VK_CONTROL, false),
            key_input(VK_C, false),
            key_input(VK_C, true),
            key_input(VK_CONTROL, true),
        ];
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent as usize != inputs.len() {
            let release = [key_input(VK_CONTROL, true)];
            unsafe { SendInput(&release, std::mem::size_of::<INPUT>() as i32) };
            return false;
        }
        true
    }

    pub fn send_undo() -> Result<(), String> {
        let inputs = [
            key_input(VK_CONTROL, false),
            key_input(VK_Z, false),
            key_input(VK_Z, true),
            key_input(VK_CONTROL, true),
        ];
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent as usize != inputs.len() {
            let release = [key_input(VK_CONTROL, true)];
            unsafe { SendInput(&release, std::mem::size_of::<INPUT>() as i32) };
            return Err("could not send Ctrl+Z".into());
        }
        Ok(())
    }

    /// Post-insert allowlisted keys (#349): Return, Tab or Esc only.
    pub(super) fn send_post_insert_key(key: &str) -> Result<(), String> {
        use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN, VK_TAB};
        let vk = match key {
            "return" => VK_RETURN,
            "tab" => VK_TAB,
            "esc" => VK_ESCAPE,
            _ => return Err("unsupported post-insert key".into()),
        };
        // An active IME composition owns these keys (#679).
        let composing = ime_composing();
        if composing {
            log::warn!("paste: IME composition active; post-insert '{key}' not sent");
        }
        super::ime_blocks_post_insert(composing)?;
        let inputs = [key_input(vk, false), key_input(vk, true)];
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent as usize == inputs.len() {
            Ok(())
        } else {
            let release = [key_input(vk, true)];
            unsafe { SendInput(&release, std::mem::size_of::<INPUT>() as i32) };
            Err("could not send post-insert key".into())
        }
    }

    /// True while an input method (Japanese, Chinese, Korean) is composing
    /// in the focused control: Enter and Escape then confirm or cancel the
    /// composition, not the form (#679).
    fn ime_composing() -> bool {
        use windows::Win32::UI::Input::Ime::{
            ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, GCS_COMPSTR,
        };
        let Some((hwnd, _, _)) = focused_control() else {
            return false;
        };
        unsafe {
            let himc = ImmGetContext(hwnd);
            if himc.0.is_null() {
                return false;
            }
            let length = ImmGetCompositionStringW(himc, GCS_COMPSTR, None, 0);
            let _ = ImmReleaseContext(hwnd, himc);
            length > 0
        }
    }

    /// Handy's send_return_key: Enter or Ctrl+Enter. Returns false when the
    /// key was not sent because an IME composition is active (#679).
    fn send_submit(key: &str) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::VK_RETURN;
        if ime_composing() {
            log::warn!("paste: IME composition active; '{key}' not sent");
            return false;
        }
        let with_ctrl = key == "ctrl_enter";
        let mut inputs: Vec<INPUT> = Vec::new();
        if with_ctrl {
            inputs.push(key_input(VK_CONTROL, false));
        }
        inputs.push(key_input(VK_RETURN, false));
        inputs.push(key_input(VK_RETURN, true));
        if with_ctrl {
            inputs.push(key_input(VK_CONTROL, true));
        }
        unsafe {
            SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        }
        true
    }

    /// Type text as Unicode code units - layout independent, works where
    /// clipboard paste is blocked.
    pub(super) fn type_unicode(text: &str, delay_ms: u64) {
        for unit in text.encode_utf16() {
            let mut inputs: Vec<INPUT> = Vec::with_capacity(2);
            for up in [false, true] {
                let mut input = INPUT::default();
                input.r#type = INPUT_KEYBOARD;
                input.Anonymous.ki = KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: if up {
                        KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
                    } else {
                        KEYEVENTF_UNICODE
                    },
                    ..Default::default()
                };
                inputs.push(input);
            }
            unsafe {
                SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
            }
            if delay_ms > 0 {
                std::thread::sleep(Duration::from_millis(delay_ms));
            }
        }
    }

    /// Type one character at a time with a short pause. A single SendInput
    /// burst makes Chromium/Electron-based targets drop part of the text, so
    /// streaming insertion must stay near human typing speed.
    pub(super) fn type_unicode_batch(text: &str) -> (super::TypeOutcome, usize) {
        const CHAR_DELAY_MS: u64 = 12;
        let total = text.chars().count();
        if total == 0 {
            return (super::TypeOutcome::Failed, 0);
        }
        let mut typed = 0usize;
        for ch in text.chars() {
            let mut buf = [0u16; 2];
            let encoded = ch.encode_utf16(&mut buf);
            let mut inputs: Vec<INPUT> = Vec::with_capacity(encoded.len() * 2);
            for &unit in encoded.iter() {
                for up in [false, true] {
                    let mut input = INPUT::default();
                    input.r#type = INPUT_KEYBOARD;
                    input.Anonymous.ki = KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: unit,
                        dwFlags: if up {
                            KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
                        } else {
                            KEYEVENTF_UNICODE
                        },
                        ..Default::default()
                    };
                    inputs.push(input);
                }
            }
            let expected = inputs.len();
            let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) as usize };
            if sent != expected {
                // Release any key that was pressed without its key-up.
                let mut releases: Vec<INPUT> = Vec::with_capacity(encoded.len());
                for &unit in encoded.iter() {
                    let mut input = INPUT::default();
                    input.r#type = INPUT_KEYBOARD;
                    input.Anonymous.ki = KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        ..Default::default()
                    };
                    releases.push(input);
                }
                unsafe {
                    SendInput(&releases, std::mem::size_of::<INPUT>() as i32);
                }
                let outcome = if typed == 0 {
                    super::TypeOutcome::Failed
                } else {
                    super::TypeOutcome::Partial
                };
                return (outcome, typed);
            }
            typed += 1;
            if typed < total {
                std::thread::sleep(Duration::from_millis(CHAR_DELAY_MS));
            }
        }
        (super::TypeOutcome::Full, typed)
    }

    // ---- Verified suffix insertion into standard edit controls (#569) ------

    const ES_PASSWORD: i32 = 0x0020;
    const ES_READONLY: i32 = 0x0800;
    const EM_GETSEL: u32 = 0x00B0;
    const EM_GETPASSWORDCHAR: u32 = 0x00D2;
    const EM_SETSEL: u32 = 0x00B1;
    const EM_REPLACESEL: u32 = 0x00C2;
    const WM_GETTEXT: u32 = 0x000D;
    const WM_GETTEXTLENGTH: u32 = 0x000E;

    fn send_timeout(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> Option<usize> {
        let mut result = 0usize;
        let ok = unsafe {
            SendMessageTimeoutW(
                hwnd,
                msg,
                WPARAM(wparam),
                LPARAM(lparam),
                SMTO_ABORTIFHUNG,
                150,
                Some(&mut result),
            )
        };
        (ok.0 != 0).then_some(result)
    }

    fn focused_control() -> Option<(HWND, String, isize)> {
        unsafe {
            let foreground = GetForegroundWindow();
            if foreground.0.is_null() {
                return None;
            }
            let thread = GetWindowThreadProcessId(foreground, None);
            if thread == 0 {
                return None;
            }
            let mut info = GUITHREADINFO {
                cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            GetGUIThreadInfo(thread, &mut info).ok()?;
            if info.hwndFocus.0.is_null() {
                return None;
            }
            let mut class = [0u16; 64];
            let len = GetClassNameW(info.hwndFocus, &mut class);
            if len <= 0 {
                return None;
            }
            let name = String::from_utf16_lossy(&class[..len as usize]).to_ascii_lowercase();
            Some((info.hwndFocus, name, foreground.0 as isize))
        }
    }

    fn edit_text(hwnd: HWND) -> Option<String> {
        let len = send_timeout(hwnd, WM_GETTEXTLENGTH, 0, 0)?;
        if len > 65534 {
            return None;
        }
        let mut buffer = vec![0u16; len + 1];
        let copied = send_timeout(hwnd, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize)?;
        Some(String::from_utf16_lossy(&buffer[..copied.min(len)]))
    }

    fn edit_selection(hwnd: HWND) -> Option<(usize, usize)> {
        let packed = send_timeout(hwnd, EM_GETSEL, 0, 0)? as u32;
        Some((
            (packed & 0xFFFF) as usize,
            ((packed >> 16) & 0xFFFF) as usize,
        ))
    }

    fn edit_has_password(hwnd: HWND) -> bool {
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as i32;
        style & ES_PASSWORD != 0 || send_timeout(hwnd, EM_GETPASSWORDCHAR, 0, 0).unwrap_or(0) != 0
    }

    fn edit_is_read_only(hwnd: HWND) -> bool {
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as i32;
        style & ES_READONLY != 0
    }

    fn edit_is_protected(hwnd: HWND) -> bool {
        edit_has_password(hwnd) || edit_is_read_only(hwnd)
    }

    pub(super) fn focused_control_protected() -> bool {
        focused_control().is_some_and(|(hwnd, class, _)| {
            matches!(class.as_str(), "edit" | "richedit20w" | "richedit50w")
                && edit_is_protected(hwnd)
        })
    }

    /// Pre-check for the general paste/direct path; only whitelisted standard
    /// controls are inspected, other hosts keep their existing chain.
    pub(super) fn paste_insertion_block(
        policy: &crate::insert_protocol::InsertionPolicy,
        expected_window: isize,
        text: &str,
    ) -> Option<crate::insert_protocol::StopReason> {
        let (hwnd, class, focus_window) = focused_control()?;
        let lower = class.to_ascii_lowercase();
        if !policy.whitelist.iter().any(|item| item == &lower) {
            return None;
        }
        let snapshot = crate::insert_protocol::FieldSnapshot {
            class_name: lower,
            password: edit_has_password(hwnd),
            read_only: edit_is_read_only(hwnd),
            focus_window,
            expected_window,
            text: Some(String::new()),
            selection: Some((0, 0)),
        };
        crate::insert_protocol::typing_block(policy, &snapshot, text)
    }

    /// For whitelisted standard Edit/RichEdit controls, run the #569 safety
    /// protocol: pre-check focus/class/protection/caret, append only a suffix
    /// via EM_REPLACESEL (never Backspace or a whole-document replacement),
    /// then verify the field equals the previous text plus that suffix.
    /// `None` means the focused control is outside the whitelist and the
    /// caller may keep the existing SendInput path for rich hosts.
    pub(super) fn verified_edit_stream_text(
        text: &str,
        policy: &crate::insert_protocol::InsertionPolicy,
        expected_window: isize,
    ) -> Option<(super::TypeOutcome, usize)> {
        let (hwnd, class, focus_window) = focused_control()?;
        let lower = class.to_ascii_lowercase();
        if !policy.whitelist.iter().any(|item| item == &lower) {
            return None;
        }
        let password = edit_has_password(hwnd);
        let snapshot = crate::insert_protocol::FieldSnapshot {
            class_name: lower,
            password,
            read_only: edit_is_read_only(hwnd),
            focus_window,
            expected_window,
            // A password field's content never enters this process, not even
            // for the snapshot that pre_check then rejects (#678).
            text: if password { None } else { edit_text(hwnd) },
            selection: edit_selection(hwnd),
        };
        let before = match crate::insert_protocol::pre_check(policy, &snapshot, text) {
            crate::insert_protocol::PreCheck::Applied { before } => before,
            crate::insert_protocol::PreCheck::Stopped(reason) => {
                record_type_stop(reason.as_str());
                log::warn!(
                    "streaming: insertion stopped ({}) before write",
                    reason.as_str()
                );
                return Some((super::TypeOutcome::Failed, 0));
            }
        };
        // Replace only control characters; keep spaces exactly so chunk
        // boundaries do not merge words or drop a trailing separator.
        let typed = crate::insert_protocol::typing_suffix(text);
        let mut wide: Vec<u16> = typed.encode_utf16().collect();
        wide.push(0);
        if send_timeout(hwnd, EM_SETSEL, usize::MAX, -1).is_none() {
            record_type_stop(crate::insert_protocol::StopReason::AppendFailed.as_str());
            return Some((super::TypeOutcome::Failed, 0));
        }
        if send_timeout(hwnd, EM_REPLACESEL, 1, wide.as_ptr() as isize).is_none() {
            record_type_stop(crate::insert_protocol::StopReason::AppendFailed.as_str());
            return Some((super::TypeOutcome::Failed, 0));
        }
        let after = edit_text(hwnd);
        if let Err(reason) = crate::insert_protocol::verify_append(
            &before,
            after.as_deref(),
            &typed,
            policy.verify_after_write,
        ) {
            record_type_stop(reason.as_str());
            log::warn!("streaming: edit control content did not verify after append");
            // EM_REPLACESEL already succeeded; report how much was written so
            // salvage does not append the same suffix a second time.
            return Some((super::TypeOutcome::Partial, typed.chars().count()));
        }
        Some((super::TypeOutcome::Full, text.chars().count()))
    }

    // ---- Reliable paste: delayed rendering + read receipts -----------------
    //
    // The transcript is published as a delayed-render promise: Windows sends
    // WM_RENDERFORMAT when a consumer actually reads the clipboard. That read
    // is the receipt; auto-submit waits for it, and the previous clipboard is
    // restored only after reads go quiet, guarded by the sequence number.

    const RELIABLE_CLASS: PCWSTR = w!("VoiceDeckPasteTxWindow");
    const RELIABLE_TIMER_ID: usize = 1;
    const RELIABLE_TIMER_MS: u32 = 25;
    const QUIET_PERIOD_MS: u64 = 200;
    const RESTORE_TIMEOUT_MS: u64 = 8_000;
    const FAILED_INJECTION_TIMEOUT_MS: u64 = 500;

    struct TxState {
        published_at: Instant,
        injected_at: Option<Instant>,
        injection_failed: bool,
        receipts: Vec<Instant>,
        ownership_lost: bool,
        auto_submit_sent: bool,
        finished: bool,
    }

    impl TxState {
        fn new() -> Self {
            Self {
                published_at: Instant::now(),
                injected_at: None,
                injection_failed: false,
                receipts: Vec::new(),
                ownership_lost: false,
                auto_submit_sent: false,
                finished: false,
            }
        }

        fn last_receipt_after_injection(&self) -> Option<Instant> {
            let injected = self.injected_at?;
            self.receipts.iter().copied().rev().find(|t| *t >= injected)
        }

        fn any_receipt_after_injection(&self) -> bool {
            self.last_receipt_after_injection().is_some()
        }
    }

    struct ReliableTx {
        state: Mutex<TxState>,
        text: String,
        saved: Mutex<Option<String>>,
        sequence: Mutex<u32>,
        submit: Option<String>,
        restore: bool,
        expected_window: isize,
    }

    unsafe fn render_transcript(tx: &ReliableTx) {
        let mut utf16: Vec<u16> = tx.text.encode_utf16().collect();
        utf16.push(0);
        let bytes: Vec<u8> = utf16.iter().flat_map(|u| u.to_le_bytes()).collect();
        if clipboard_set_handle(CF_UNICODETEXT, &bytes) {
            // Realizing the delayed render may bump the sequence number; keep
            // the ownership guard aligned with our own write.
            if let Ok(mut slot) = tx.sequence.lock() {
                *slot = GetClipboardSequenceNumber();
            }
        } else {
            log::warn!("reliable paste: could not render the transcript");
        }
    }

    unsafe extern "system" fn reliable_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const ReliableTx;
        if !ptr.is_null() {
            let tx = &*ptr;
            match msg {
                WM_RENDERFORMAT => {
                    if let Ok(mut st) = tx.state.lock() {
                        st.receipts.push(Instant::now());
                    }
                    if wparam.0 as u32 == CF_UNICODETEXT {
                        render_transcript(tx);
                    }
                    return LRESULT(0);
                }
                WM_RENDERALLFORMATS => {
                    // Not a consumer read: only render if we still own the board.
                    if OpenClipboard(Some(hwnd)).is_ok() {
                        if GetClipboardOwner().map(|o| o == hwnd).unwrap_or(false) {
                            render_transcript(tx);
                        }
                        let _ = CloseClipboard();
                    }
                    return LRESULT(0);
                }
                WM_DESTROYCLIPBOARD => {
                    if let Ok(mut st) = tx.state.lock() {
                        st.ownership_lost = true;
                    }
                    return LRESULT(0);
                }
                WM_TIMER => {
                    on_timer(hwnd, tx);
                    return LRESULT(0);
                }
                _ => {}
            }
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    fn on_timer(_hwnd: HWND, tx: &ReliableTx) {
        let now = Instant::now();
        let (receipt, ownership_lost, finish) = {
            let Ok(mut st) = tx.state.lock() else { return };
            if st.finished {
                return;
            }
            let receipt = st.any_receipt_after_injection();
            let quiet = st
                .last_receipt_after_injection()
                .map(|t| now.duration_since(t).as_millis() as u64 >= QUIET_PERIOD_MS)
                .unwrap_or(false);
            let deadline = if st.injection_failed {
                FAILED_INJECTION_TIMEOUT_MS
            } else {
                RESTORE_TIMEOUT_MS
            };
            let timed_out = now.duration_since(st.published_at).as_millis() as u64 >= deadline;
            let finish = st.ownership_lost || quiet || timed_out;
            if finish {
                st.finished = true;
            }
            (receipt, st.ownership_lost, finish)
        };
        if !finish {
            return;
        }
        if ownership_lost {
            log::info!("reliable paste: clipboard ownership lost; leaving it");
        } else if receipt {
            log::info!("reliable paste: reads went quiet; settling");
        } else {
            log::info!("reliable paste: no read before timeout; restoring");
        }

        // Press Enter only when the target demonstrably read the transcript.
        if let Some(key) = tx.submit.clone() {
            let should_submit = tx
                .state
                .lock()
                .map(|mut st| {
                    let ok = receipt && !st.auto_submit_sent;
                    if ok {
                        st.auto_submit_sent = true;
                    }
                    ok
                })
                .unwrap_or(false);
            if should_submit {
                if tx.expected_window != 0 && super::foreground_window() != tx.expected_window {
                    log::warn!(
                        "reliable paste: target window changed before submit; skipping '{key}'"
                    );
                } else if send_submit(&key) {
                    log::info!("reliable paste: submit key '{key}' sent after receipt");
                }
            }
        }

        if !tx.restore {
            // DontModify: leave the transcript on the clipboard as real data
            // before the delayed-render owner window goes away (#143). If
            // another app took ownership meanwhile, never overwrite its copy.
            if ownership_lost {
                log::info!("reliable paste: clipboard ownership lost; leaving the foreign copy");
            } else {
                let _ = clipboard_set_transcript(&tx.text);
                log::info!("reliable paste: clipboard left with transcript");
            }
        } else {
            let sequence = tx.sequence.lock().map(|s| *s).unwrap_or(0);
            let still_ours = !ownership_lost && unsafe { GetClipboardSequenceNumber() } == sequence;
            if still_ours {
                let saved = tx.saved.lock().ok().and_then(|s| s.clone());
                // The previous text again, with the non-text content kept:
                // it stayed next to the transcript while we owned the board
                // and restoring the text must not drop it (#677).
                let _ = clipboard_set_text_keeping_formats(saved.as_deref());
                if saved.is_some() {
                    log::info!("reliable paste: restored previous clipboard");
                } else {
                    log::info!("reliable paste: cleared the transcript from the clipboard");
                }
            } else {
                log::info!("reliable paste: clipboard changed externally; skipping restore");
            }
        }
        unsafe {
            PostQuitMessage(0);
        }
    }

    unsafe fn publish_reliable(hwnd: HWND) -> Result<u32, String> {
        OpenClipboard(Some(hwnd)).map_err(|e| format!("OpenClipboard: {e}"))?;
        let mut result: Result<(), String> = Ok(());
        // Keep the user's non-text content: it is re-applied next to the
        // transcript below (audit M9).
        let keep_formats = snapshot_open_formats();
        if let Err(e) = EmptyClipboard() {
            result = Err(format!("EmptyClipboard: {e}"));
        }
        if result.is_ok() {
            for (name, value) in [
                ("ExcludeClipboardContentFromMonitorProcessing", 1u32),
                ("CanIncludeInClipboardHistory", 0u32),
                ("CanUploadToCloudClipboard", 0u32),
            ] {
                let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
                let fmt = RegisterClipboardFormatW(PCWSTR(wide.as_ptr()));
                if fmt != 0 {
                    clipboard_set_handle(fmt, &value.to_le_bytes());
                }
            }
            // NULL handle = delayed rendering: the data is requested only when
            // a consumer reads it, which is exactly the read receipt.
            SetLastError(ERROR_SUCCESS);
            if let Err(e) = SetClipboardData(CF_UNICODETEXT, None) {
                if e.code().is_err() {
                    result = Err(format!("SetClipboardData: {e}"));
                }
            }
            clipboard_apply_formats(&keep_formats);
        }
        let closed = CloseClipboard();
        result?;
        closed.map_err(|e| format!("CloseClipboard: {e}"))?;
        Ok(GetClipboardSequenceNumber())
    }

    unsafe fn destroy_reliable_window(hwnd: HWND) {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const ReliableTx;
        let _ = DestroyWindow(hwnd);
        if !ptr.is_null() {
            drop(Arc::from_raw(ptr));
        }
    }

    fn ensure_reliable_class(hinstance: HINSTANCE) {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| unsafe {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(reliable_wnd_proc),
                hInstance: hinstance,
                lpszClassName: RELIABLE_CLASS,
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);
        });
    }

    fn pump_reliable(tx: Arc<ReliableTx>, ready: Sender<Result<(), String>>) {
        unsafe {
            let hinstance = match GetModuleHandleW(PCWSTR::null()) {
                Ok(h) => HINSTANCE(h.0),
                Err(e) => {
                    let _ = ready.send(Err(format!("GetModuleHandleW: {e}")));
                    return;
                }
            };
            ensure_reliable_class(hinstance);
            let hwnd = match CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                RELIABLE_CLASS,
                w!("VoiceDeckPasteTx"),
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinstance),
                None,
            ) {
                Ok(hwnd) => hwnd,
                Err(e) => {
                    let _ = ready.send(Err(format!("CreateWindowExW: {e}")));
                    return;
                }
            };
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Arc::into_raw(tx.clone()) as isize);

            if let Ok(mut saved) = tx.saved.lock() {
                *saved = clipboard_get_text();
            }
            match publish_reliable(hwnd) {
                Ok(sequence) => {
                    if let Ok(mut slot) = tx.sequence.lock() {
                        *slot = sequence;
                    }
                    if let Ok(mut st) = tx.state.lock() {
                        st.published_at = Instant::now();
                    }
                    let _ = SetTimer(Some(hwnd), RELIABLE_TIMER_ID, RELIABLE_TIMER_MS, None);
                    let _ = ready.send(Ok(()));
                }
                Err(e) => {
                    if let Ok(saved) = tx.saved.lock() {
                        if let Some(prev) = saved.as_deref() {
                            let _ = clipboard_set_text_keeping_formats(Some(prev));
                        }
                    }
                    destroy_reliable_window(hwnd);
                    let _ = ready.send(Err(e));
                    return;
                }
            }

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = DispatchMessageW(&msg);
            }
            let _ = KillTimer(Some(hwnd), RELIABLE_TIMER_ID);
            destroy_reliable_window(hwnd);
        }
    }

    fn paste_via_clipboard_reliable(
        text: &str,
        submit: Option<&str>,
        paste_delay_ms: u64,
        restore: bool,
        expected_window: isize,
    ) -> Result<(), String> {
        let tx = Arc::new(ReliableTx {
            state: Mutex::new(TxState::new()),
            text: text.to_string(),
            saved: Mutex::new(None),
            sequence: Mutex::new(0),
            submit: submit.map(str::to_string),
            restore,
            expected_window,
        });
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let pump_tx = Arc::clone(&tx);
        std::thread::spawn(move || pump_reliable(pump_tx, ready_tx));
        match ready_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Err(e),
            Err(_) => return Err("reliable paste: publish timed out".into()),
        }
        log::info!("paste: transcript published as delayed render");
        if paste_delay_ms > 0 {
            std::thread::sleep(Duration::from_millis(paste_delay_ms));
        }
        if let Ok(mut st) = tx.state.lock() {
            st.injected_at = Some(Instant::now());
        }
        if expected_window != 0 && super::foreground_window() != expected_window {
            if let Ok(mut st) = tx.state.lock() {
                st.injection_failed = true;
            }
            return Err(super::WINDOW_CHANGED.into());
        }
        if !send_ctrl_v() {
            if let Ok(mut st) = tx.state.lock() {
                st.injection_failed = true;
            }
            // The pump restores the previous clipboard in 500 ms. The caller
            // must hear about the failed injection instead of a silent
            // success (#675).
            return Err(super::CTRL_V_NOT_SENT.into());
        }
        Ok(())
    }

    fn target_unchanged(expected_window: isize) -> bool {
        expected_window == 0 || super::foreground_window() == expected_window
    }

    pub fn paste_text(
        text: &str,
        method: &str,
        submit: Option<&str>,
        paste_delay_ms: u64,
        paste_delay_after_ms: u64,
        restore_clipboard: bool,
        terminal_direct: bool,
        expected_window: isize,
        verify_field: bool,
    ) -> Result<super::PasteReport, String> {
        if text.trim().is_empty() {
            return Err("nothing to paste".into());
        }
        if method == "none" {
            return Ok(super::PasteReport::default());
        }
        // Punto Switcher rewrites words typed with SendInput into a "wrong"
        // layout (#683): while it runs, the typing method inserts through the
        // clipboard like the clipboard method does, and no branch below may
        // fall back to typing.
        let punto = super::punto_switcher_running();
        let method = super::effective_paste_method(method, punto);
        if foreground_elevated() {
            return Err("Целевое окно запущено от администратора: вставка недоступна".into());
        }
        if focused_control_protected() {
            return Err("поле защищено от ввода (пароль или только чтение)".into());
        }
        // The hotkey captured the insertion target when recording started;
        // re-verify before any injection so a window switch during
        // transcription cannot redirect the text.
        if expected_window != 0 && super::foreground_window() != expected_window {
            return Err(super::WINDOW_CHANGED.into());
        }
        let typed = flatten_control_chars(text);
        if method == "direct" {
            type_unicode(&typed, 6);
            if let Some(key) = submit {
                std::thread::sleep(Duration::from_millis(50));
                // #525: verify the field right BEFORE Enter, which may clear it.
                // The field contains the flattened typed text, not raw newlines.
                let confirmed_before_submit = if verify_field {
                    super::field_contains_settled(expected_window, &typed)
                } else {
                    None
                };
                // #525: a readable field that never showed the text during the
                // settle window means the input did not arrive. Pressing Enter
                // would send an empty/foreign message and hide a real failure.
                if confirmed_before_submit == Some(false) {
                    return Ok(super::PasteReport {
                        confirmed_before_submit,
                        submit_skipped: true,
                    });
                }
                if !target_unchanged(expected_window) {
                    log::warn!("paste: target window changed before submit; skipping '{key}'");
                    return Ok(super::PasteReport {
                        confirmed_before_submit,
                        submit_skipped: true,
                    });
                }
                if !send_submit(key) {
                    // An active IME composition is confirmed by Enter
                    // itself; the key was not sent (#679).
                    return Ok(super::PasteReport {
                        confirmed_before_submit,
                        submit_skipped: true,
                    });
                }
                return Ok(super::PasteReport {
                    confirmed_before_submit,
                    submit_skipped: false,
                });
            }
            return Ok(super::PasteReport::default());
        }
        // Terminals reject or mangle synthetic clipboard paste in some hosts;
        // typing is the reliable path there. One terminal list for the whole
        // app (#676): the expectation, the verification lockout and the
        // result panel must agree on what a terminal is.
        let (fg_exe, _) = crate::app_modes::foreground_app();
        let is_terminal = crate::result_panel::is_terminal_exe(&fg_exe);
        // A terminal types character by character by default; with Punto
        // Switcher running that typing would be rewritten, so the terminal
        // takes the clipboard path as well (#683).
        if method != "direct" && terminal_direct && is_terminal && !punto {
            type_unicode(&typed, 2);
            if let Some(key) = submit {
                std::thread::sleep(Duration::from_millis(50));
                let confirmed_before_submit = if verify_field {
                    super::field_contains_settled(expected_window, &typed)
                } else {
                    None
                };
                if confirmed_before_submit == Some(false) {
                    return Ok(super::PasteReport {
                        confirmed_before_submit,
                        submit_skipped: true,
                    });
                }
                if !target_unchanged(expected_window) {
                    log::warn!("paste: target window changed before submit; skipping '{key}'");
                    return Ok(super::PasteReport {
                        confirmed_before_submit,
                        submit_skipped: true,
                    });
                }
                if !send_submit(key) {
                    // An active IME composition is confirmed by Enter
                    // itself; the key was not sent (#679).
                    return Ok(super::PasteReport {
                        confirmed_before_submit,
                        submit_skipped: true,
                    });
                }
                return Ok(super::PasteReport {
                    confirmed_before_submit,
                    submit_skipped: false,
                });
            }
            return Ok(super::PasteReport::default());
        }
        // Restore mode: a non-text clipboard (images, files) cannot be
        // snapshotted by typing, so typing keeps it intact. Leave mode may
        // replace it. With Punto Switcher running typing is rewritten (#683):
        // the clipboard path keeps the non-text formats itself.
        if restore_clipboard && clipboard_has_non_text() && !punto {
            type_unicode(&typed, 0);
            return Ok(super::PasteReport::default());
        }
        // Reliable path: delayed rendering + read receipt; auto-submit waits
        // until the target actually reads the transcript. The clipboard must
        // never carry control characters (hook output is untrusted text).
        let clip = if is_terminal {
            // A terminal executes every pasted line: never carry newlines.
            sanitize_clipboard_text(&flatten_control_chars(text))
        } else {
            sanitize_clipboard_text(text)
        };
        match paste_via_clipboard_reliable(
            &clip,
            submit,
            paste_delay_ms,
            restore_clipboard,
            expected_window,
        ) {
            Ok(()) => return Ok(super::PasteReport::default()),
            Err(e) if e == super::WINDOW_CHANGED || e == super::CTRL_V_NOT_SENT => return Err(e),
            Err(e) => {
                if verify_field && crate::insert_verify::field_contains_text(expected_window, &clip)
                {
                    log::info!(
                        "paste: reliable path failed ({e}) but the text is already in the field; skipping fallback"
                    );
                    return Ok(super::PasteReport::default());
                }
                log::warn!("paste: reliable path failed ({e}); falling back");
            }
        }
        let saved = if restore_clipboard {
            clipboard_get_text()
        } else {
            None
        };
        if !clipboard_set_transcript(&clip) {
            if punto {
                // Typing would be rewritten by Punto Switcher (#683) and
                // the clipboard is held by another app: report the failure
                // instead of typing a mangled transcript.
                return Err("paste: the clipboard is busy".into());
            }
            type_unicode(&typed, 0);
            return Ok(super::PasteReport::default());
        }
        let our_seq = unsafe { GetClipboardSequenceNumber() };
        let delay = paste_delay_ms.max(60);
        std::thread::sleep(Duration::from_millis(delay));
        if expected_window != 0 && super::foreground_window() != expected_window {
            if restore_clipboard {
                if let Some(prev) = saved {
                    let _ = clipboard_set_text_keeping_formats(Some(&prev));
                }
            }
            return Err(super::WINDOW_CHANGED.into());
        }
        if !send_ctrl_v() {
            // The keystroke never reached the target (an elevated window,
            // lost focus): report it, so the caller shows an error and the
            // fallback panel instead of a silent success (#675).
            return Err(super::CTRL_V_NOT_SENT.into());
        }
        // Give slow apps (browsers, Electron) time to consume the paste,
        // then restore only if nobody else touched the clipboard since.
        std::thread::sleep(Duration::from_millis(paste_delay_after_ms.max(50)));
        if restore_clipboard {
            let current_seq = unsafe { GetClipboardSequenceNumber() };
            if current_seq == our_seq {
                if let Some(prev) = saved {
                    let _ = clipboard_set_text_keeping_formats(Some(&prev));
                }
            } else {
                log::info!("paste: clipboard changed by target app; skipping restore");
            }
        }
        // Handy order: paste -> restore -> 50ms -> submit key.
        if let Some(key) = submit {
            std::thread::sleep(Duration::from_millis(50));
            if target_unchanged(expected_window) {
                if send_submit(key) {
                    log::info!("paste: submit key '{key}' sent");
                }
            } else {
                log::warn!("paste: target window changed before submit; skipping '{key}'");
            }
        }
        Ok(super::PasteReport::default())
    }
}

/// Linux input backend (#85): clipboard through wl-clipboard/xclip/xsel and
/// synthetic input through wtype/xdotool/dotool. Wayland is preferred when a
/// Wayland session is detected; XWayland falls back to the X11 tools.
#[cfg(target_os = "linux")]
mod linux_imp {
    use super::TypeOutcome;
    use std::io::Write;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::sync::{Mutex, MutexGuard};
    use std::time::Duration;

    /// Serializes our own clipboard read/write sequences. Linux clipboard
    /// tools expose no cross-process lock; this closes the window between
    /// VoiceDeck writers and is paired with a fresh check right before the
    /// restore write so a copy that landed during the first read is seen.
    static CLIPBOARD_LOCK: Mutex<()> = Mutex::new(());

    fn clipboard_guard() -> MutexGuard<'static, ()> {
        CLIPBOARD_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn in_path(name: &str) -> Option<PathBuf> {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|p| p.is_file())
    }

    fn wayland_session() -> bool {
        std::env::var("XDG_SESSION_TYPE")
            .map(|v| v.eq_ignore_ascii_case("wayland"))
            .unwrap_or(false)
            || std::env::var_os("WAYLAND_DISPLAY").is_some()
    }

    fn x11_session() -> bool {
        std::env::var_os("DISPLAY").is_some()
    }

    /// xdotool only reaches X11/XWayland clients. On a Wayland session it
    /// exits 0 even when the focused native Wayland client receives nothing,
    /// which would report a successful paste that never happened; wtype and
    /// dotool are the Wayland injection paths.
    fn xdotool_available() -> Option<PathBuf> {
        if wayland_session() {
            None
        } else {
            in_path("xdotool")
        }
    }

    /// Whether the focused X11 window belongs to a terminal emulator. On
    /// Wayland xdotool cannot resolve the focused native window, so the
    /// terminal optimization stays off there and the clipboard path runs.
    fn terminal_target() -> bool {
        if wayland_session() {
            return false;
        }
        let (exe, _) = crate::app_modes::foreground_app();
        let exe = exe.to_ascii_lowercase();
        [
            "konsole",
            "gnome-terminal",
            "xfce4-terminal",
            "ptyxis",
            "kgx",
            "alacritty",
            "kitty",
            "wezterm",
            "foot",
            "xterm",
            "terminator",
            "tilix",
            "ghostty",
            "tabby",
        ]
        .iter()
        .any(|name| exe.contains(name))
    }

    #[derive(Clone, Copy)]
    enum Clipboard {
        Wl,
        Xclip,
        Xsel,
    }

    fn clipboard_backend() -> Option<Clipboard> {
        let wl = in_path("wl-copy").is_some();
        let xclip = in_path("xclip").is_some();
        let xsel = in_path("xsel").is_some();
        if wayland_session() && wl {
            return Some(Clipboard::Wl);
        }
        if x11_session() && xclip {
            return Some(Clipboard::Xclip);
        }
        if x11_session() && xsel {
            return Some(Clipboard::Xsel);
        }
        if wl {
            Some(Clipboard::Wl)
        } else if xclip {
            Some(Clipboard::Xclip)
        } else if xsel {
            Some(Clipboard::Xsel)
        } else {
            None
        }
    }

    fn set_clipboard(text: &str) -> Result<(), String> {
        let (program, args): (&str, &[&str]) =
            match clipboard_backend() {
                Some(Clipboard::Wl) => ("wl-copy", &["--type", "text/plain;charset=utf-8"]),
                Some(Clipboard::Xclip) => ("xclip", &["-selection", "clipboard", "-in"]),
                Some(Clipboard::Xsel) => ("xsel", &["--clipboard", "--input"]),
                None => return Err(
                    "no clipboard tool found: install wl-clipboard (Wayland) or xclip/xsel (X11)"
                        .into(),
                ),
            };
        // Clipboard owners (xclip, wl-copy) fork a daemon that inherits the
        // parent's pipes and keeps the selection alive. Capturing stderr and
        // calling wait_with_output would therefore never see EOF; wait only
        // for the short-lived parent and discard the daemon's output.
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("{program}: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(text.as_bytes())
                .map_err(|e| format!("{program} stdin: {e}"))?;
        }
        let status = child.wait().map_err(|e| format!("{program} wait: {e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("{program} failed with {status}"))
        }
    }

    /// True when the clipboard advertises images/files/application payloads or
    /// rich text. A rich clipboard (HTML, RTF) is not plain text either: the
    /// typing path keeps it intact instead of replacing it on restore (#677).
    /// xsel has no target listing, so an Xsel-only X11 session cannot
    /// classify a clipboard and falls back to the text path.
    fn clipboard_has_non_text() -> bool {
        let output = match clipboard_backend() {
            Some(Clipboard::Wl) => Command::new("wl-paste").arg("--list-types").output().ok(),
            Some(Clipboard::Xclip) => Command::new("xclip")
                .args(["-selection", "clipboard", "-t", "TARGETS", "-o"])
                .output()
                .ok(),
            _ => None,
        };
        let Some(output) = output else { return false };
        if !output.status.success() {
            return false;
        }
        let targets = String::from_utf8_lossy(&output.stdout).to_ascii_lowercase();
        super::non_text_targets(&targets)
    }

    fn get_clipboard() -> Option<String> {
        let output = match clipboard_backend()? {
            Clipboard::Wl => Command::new("wl-paste").arg("--no-newline").output().ok()?,
            Clipboard::Xclip => Command::new("xclip")
                .args(["-selection", "clipboard", "-out"])
                .output()
                .ok()?,
            Clipboard::Xsel => Command::new("xsel")
                .args(["--clipboard", "--output"])
                .output()
                .ok()?,
        };
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn keysym(key: &str) -> &str {
        match key {
            "enter" | "return" => "Return",
            "tab" => "Tab",
            "esc" | "escape" => "Escape",
            "space" => "space",
            other => other,
        }
    }

    fn send_keys(combo: &str) -> Result<(), String> {
        let combo: String = combo
            .trim()
            .to_ascii_lowercase()
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '_' | '-'))
            .collect();
        if combo.is_empty() {
            return Ok(());
        }
        let parts: Vec<&str> = combo.split('+').filter(|p| !p.is_empty()).collect();
        let Some((key, modifiers)) = parts.split_last() else {
            return Ok(());
        };
        if let Some(wtype) = in_path("wtype") {
            let mut cmd = Command::new(wtype);
            for modifier in modifiers {
                cmd.args(["-M", modifier]);
            }
            // Named keys (Return, Tab, Escape) must be pressed as keys, not
            // typed as literal text.
            cmd.args(["-P", keysym(key), "-p", keysym(key)]);
            for modifier in modifiers.iter().rev() {
                cmd.args(["-m", modifier]);
            }
            let output = cmd.output().map_err(|e| format!("wtype: {e}"))?;
            if output.status.success() {
                return Ok(());
            }
            log::warn!(
                "paste: wtype failed for {combo}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        if let Some(xdotool) = xdotool_available() {
            let combo = format!(
                "{}{}",
                modifiers
                    .iter()
                    .map(|m| format!("{m}+"))
                    .collect::<String>(),
                keysym(key)
            );
            let output = Command::new(xdotool)
                .args(["key", "--clearmodifiers", &combo])
                .output()
                .map_err(|e| format!("xdotool: {e}"))?;
            if output.status.success() {
                return Ok(());
            }
            log::warn!(
                "paste: xdotool failed for {combo}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        if let Some(dotool) = in_path("dotool") {
            let mut child = Command::new(dotool)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| format!("dotool: {e}"))?;
            if let Some(mut stdin) = child.stdin.take() {
                writeln!(stdin, "key {combo}").map_err(|e| format!("dotool stdin: {e}"))?;
            }
            let output = child
                .wait_with_output()
                .map_err(|e| format!("dotool wait: {e}"))?;
            if output.status.success() {
                return Ok(());
            }
            log::warn!(
                "paste: dotool failed for {combo}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Err("no input tool found: install wtype (Wayland), xdotool (X11), or dotool".into())
    }

    fn type_text(text: &str) -> Result<(), String> {
        if text.is_empty() {
            return Ok(());
        }
        if let Some(wtype) = in_path("wtype") {
            let mut child = Command::new(wtype)
                .args(["-d", "2", "-"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| format!("wtype: {e}"))?;
            if let Some(mut stdin) = child.stdin.take() {
                stdin
                    .write_all(text.as_bytes())
                    .map_err(|e| format!("wtype stdin: {e}"))?;
            }
            let output = child
                .wait_with_output()
                .map_err(|e| format!("wtype wait: {e}"))?;
            if output.status.success() {
                return Ok(());
            }
            log::warn!(
                "paste: wtype typing failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        if let Some(xdotool) = xdotool_available() {
            let output = Command::new(xdotool)
                .args(["type", "--clearmodifiers", "--delay", "2", "--", text])
                .output()
                .map_err(|e| format!("xdotool: {e}"))?;
            if output.status.success() {
                return Ok(());
            }
            log::warn!(
                "paste: xdotool typing failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        if let Some(dotool) = in_path("dotool") {
            // dotool reads a line protocol; never let transcript newlines
            // become a second command.
            let safe: String = text
                .chars()
                .map(|ch| if ch.is_control() { ' ' } else { ch })
                .collect();
            let mut child = Command::new(dotool)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| format!("dotool: {e}"))?;
            if let Some(mut stdin) = child.stdin.take() {
                write!(stdin, "type {safe}").map_err(|e| format!("dotool stdin: {e}"))?;
            }
            let output = child
                .wait_with_output()
                .map_err(|e| format!("dotool wait: {e}"))?;
            if output.status.success() {
                return Ok(());
            }
            log::warn!(
                "paste: dotool typing failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Err("no typing tool found: install wtype (Wayland), xdotool (X11), or dotool".into())
    }

    fn submit_key(key: &str) -> Result<(), String> {
        send_keys(key)
    }

    pub fn send_post_insert_key(key: &str) -> Result<(), String> {
        send_keys(key)
    }

    pub fn type_stream_text(text: &str) -> (TypeOutcome, usize) {
        match type_text(text) {
            Ok(()) => (TypeOutcome::Full, text.chars().count()),
            Err(e) => {
                log::warn!("streaming: linux typing failed: {e}");
                (TypeOutcome::Failed, 0)
            }
        }
    }

    pub fn paste_text(
        text: &str,
        method: &str,
        submit: Option<&str>,
        paste_delay_ms: u64,
        paste_delay_after_ms: u64,
        restore_clipboard: bool,
        terminal_direct: bool,
        expected_window: isize,
        _verify_field: bool,
    ) -> Result<super::PasteReport, String> {
        let _clipboard_guard = clipboard_guard();
        if expected_window != 0 && super::foreground_window() != expected_window {
            return Err(super::WINDOW_CHANGED.into());
        }
        if method == "none" {
            return Ok(super::PasteReport::default());
        }
        let delay = Duration::from_millis(paste_delay_ms);
        // Same contract as the Windows typing paths: no control characters,
        // newlines must never become Enter presses in the focused app.
        let typed = super::flatten_control_chars(text);
        let clip = super::sanitize_clipboard_text(text);
        if method == "direct" || method == "type" || (terminal_direct && terminal_target()) {
            std::thread::sleep(delay);
            type_text(&typed)?;
            if let Some(key) = submit {
                std::thread::sleep(Duration::from_millis(50));
                submit_key(key)?;
            }
            return Ok(super::PasteReport::default());
        }
        if method != "clipboard" {
            return Err(format!("unknown paste method '{method}'"));
        }

        if restore_clipboard && clipboard_has_non_text() {
            log::info!("paste: non-text clipboard; typing to preserve it");
            type_text(&typed)?;
        } else {
            let saved = if restore_clipboard {
                get_clipboard()
            } else {
                None
            };
            if let Err(e) = set_clipboard(&clip) {
                log::warn!("paste: clipboard unavailable ({e}); typing instead");
                type_text(&typed)?;
            } else {
                std::thread::sleep(delay.max(Duration::from_millis(40)));
                if let Err(e) = send_keys("ctrl+v") {
                    // Clipboard already holds the transcript and restoring it
                    // would destroy the only way for the user to insert it.
                    log::warn!("paste: Ctrl+V injection failed: {e}");
                    return Err(super::CLIPBOARD_FALLBACK.into());
                }
                std::thread::sleep(Duration::from_millis(paste_delay_after_ms.max(50)));
                if restore_clipboard {
                    if get_clipboard().as_deref() == Some(clip.as_str()) {
                        if let Some(prev) = saved {
                            let _ = set_clipboard(&prev);
                        }
                    } else {
                        log::info!("paste: clipboard changed by target app; skipping restore");
                    }
                }
            }
        }
        if let Some(key) = submit {
            std::thread::sleep(Duration::from_millis(50));
            submit_key(key)?;
        }
        Ok(super::PasteReport::default())
    }

    /// Copy the selection and restore the previous clipboard text.
    pub fn copy_selection() -> Result<String, String> {
        let _clipboard_guard = clipboard_guard();
        // A non-text clipboard (image, file list) cannot be snapshotted by
        // the text clipboard tools, so copying a selection would destroy it
        // (#677): refuse before touching the clipboard.
        if clipboard_has_non_text() {
            return Err("clipboard holds non-text data; not copying selection".into());
        }
        let previous = get_clipboard();
        send_keys("ctrl+c")?;
        let mut found = None;
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(25));
            if let Some(text) = get_clipboard() {
                if Some(&text) != previous.as_ref() {
                    found = Some(text);
                    break;
                }
            }
        }
        // X11 has no atomic compare-and-swap for a selection owned by another
        // client; this path stays best-effort. The result-panel path uses the
        // in-process X11 owner for atomic restore (#524).
        if get_clipboard() == found {
            match previous.as_deref() {
                Some(prev) => {
                    let _ = set_clipboard(prev);
                }
                // Restore an empty clipboard too: leaving the selection on it
                // leaks text into the next paste.
                None => {
                    let _ = set_clipboard("");
                }
            }
        }
        found
            .filter(|t| !t.trim().is_empty())
            .ok_or_else(|| "no text selected".into())
    }

    pub fn send_undo() -> Result<(), String> {
        send_keys("ctrl+z")
    }

    pub fn current_clipboard_text() -> Option<String> {
        let _clipboard_guard = clipboard_guard();
        get_clipboard()
    }

    pub fn copy_text(text: &str) -> Result<(), String> {
        let _clipboard_guard = clipboard_guard();
        set_clipboard(text)
    }

    /// Keep a foreground clipboard owner alive for a temporary assistant copy.
    /// The owner process exits when another client takes the selection, which
    /// lets the restore step detect a foreign copy reliably.
    pub fn copy_text_owned(text: &str) -> Result<super::ClipboardOwner, String> {
        // X11: own CLIPBOARD in-process so a restore can switch content
        // atomically without ever re-claiming the selection (#524). Only use
        // it in a real X11 session; Wayland keeps wl-copy --foreground.
        if !wayland_session()
            && x11_session()
            && matches!(
                clipboard_backend(),
                Some(Clipboard::Xclip) | Some(Clipboard::Xsel)
            )
        {
            match crate::x11_clipboard::X11Owner::start(text) {
                Ok(owner) => {
                    return Ok(super::ClipboardOwner {
                        child: None,
                        x11: Some(owner),
                    })
                }
                Err(e) => {
                    log::warn!("x11 clipboard owner unavailable ({e}); falling back to xclip/xsel")
                }
            }
        }
        let (program, args): (&str, Vec<&str>) = match clipboard_backend() {
            Some(Clipboard::Wl) => (
                "wl-copy",
                vec!["--foreground", "--type", "text/plain;charset=utf-8"],
            ),
            Some(Clipboard::Xclip) => ("xclip", vec!["-selection", "clipboard", "-in", "-quiet"]),
            Some(Clipboard::Xsel) => ("xsel", vec!["--clipboard", "--input", "--nodetach"]),
            None => {
                return Err(
                    "no clipboard tool found: install wl-clipboard (Wayland) or xclip/xsel (X11)"
                        .into(),
                )
            }
        };
        let mut child = Command::new(program)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("{program}: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            if let Err(e) = stdin.write_all(text.as_bytes()) {
                let _ = child.kill();
                return Err(format!("{program} stdin: {e}"));
            }
        }
        Ok(super::ClipboardOwner {
            child: Some(child),
            x11: None,
        })
    }

    #[allow(dead_code)]
    pub fn restore_if_matches(expected: &str, previous: Option<&str>) -> bool {
        let _clipboard_guard = clipboard_guard();
        super::restore_matching_clipboard(expected, previous, get_clipboard, |text| {
            set_clipboard(text).is_ok()
        })
    }

    pub fn foreground_window() -> isize {
        let Some(xdotool) = in_path("xdotool") else {
            return 0;
        };
        Command::new(xdotool)
            .arg("getactivewindow")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .trim()
                    .parse::<i64>()
                    .ok()
            })
            .unwrap_or(0) as isize
    }

    pub fn focus_window(handle: isize) -> bool {
        if handle == 0 {
            return false;
        }
        let Some(xdotool) = in_path("xdotool") else {
            return false;
        };
        let target = handle.to_string();
        let activated = Command::new(&xdotool)
            .args(["windowactivate", "--sync", &target])
            .status()
            .map(|status| status.success())
            .unwrap_or(false);
        if activated {
            return true;
        }
        Command::new(&xdotool)
            .args(["windowfocus", "--sync", &target])
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }
}

#[cfg(target_os = "macos")]
mod macos_imp {
    use super::TypeOutcome;
    use std::sync::{Mutex, MutexGuard};
    use std::time::Duration;

    /// Serializes VoiceDeck's own clipboard read/write sequences, like the
    /// Linux backend: NSPasteboard has no cross-process lock.
    static CLIPBOARD_LOCK: Mutex<()> = Mutex::new(());

    fn clipboard_guard() -> MutexGuard<'static, ()> {
        CLIPBOARD_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set_clipboard(text: &str) -> Result<(), String> {
        let sanitized = super::sanitize_clipboard_text(text);
        if crate::macos::pasteboard_write_text(&sanitized) {
            Ok(())
        } else {
            Err("could not write the clipboard".into())
        }
    }

    fn set_clipboard_transient(text: &str) -> Result<(), String> {
        let sanitized = super::sanitize_clipboard_text(text);
        if crate::macos::pasteboard_write_text_transient(&sanitized) {
            Ok(())
        } else {
            Err("could not write the clipboard".into())
        }
    }

    fn get_clipboard() -> Option<String> {
        crate::macos::pasteboard_read_text()
    }

    fn send_cmd(code: u16, extra_flags: u32) {
        crate::macos::send_key(code, crate::macos::FLAG_COMMAND | extra_flags);
    }

    /// Submit chords: «enter» or «ctrl_enter» (the same values as Windows).
    fn send_submit(key: &str) -> Result<(), String> {
        match key {
            "enter" | "return" => {
                crate::macos::send_key(crate::macos::KEY_RETURN, 0);
                Ok(())
            }
            "ctrl_enter" => {
                crate::macos::send_key(crate::macos::KEY_RETURN, crate::macos::FLAG_CONTROL);
                Ok(())
            }
            other => Err(format!("unsupported submit key '{other}'")),
        }
    }

    fn ensure_accessibility() -> Result<(), String> {
        if crate::macos::accessibility_trusted(false) {
            Ok(())
        } else {
            Err("Accessibility permission is required to paste text on macOS".into())
        }
    }

    fn ensure_target(expected_window: isize) -> Result<(), String> {
        if expected_window != 0 && super::foreground_window() != expected_window {
            return Err(super::WINDOW_CHANGED.into());
        }
        if super::secure_input_active() {
            return Err("secure input is active".into());
        }
        ensure_accessibility()
    }

    fn type_text(text: &str) -> Result<(), String> {
        ensure_accessibility()?;
        if crate::macos::type_unicode(text) {
            Ok(())
        } else {
            Err("could not type text".into())
        }
    }

    /// Post-insert allowlisted keys (#349): Return, Tab or Esc only.
    pub fn send_post_insert_key(key: &str) -> Result<(), String> {
        ensure_accessibility()?;
        let code = match key {
            "return" => crate::macos::KEY_RETURN,
            "tab" => crate::macos::KEY_TAB,
            "esc" => crate::macos::KEY_ESCAPE,
            _ => return Err("unsupported post-insert key".into()),
        };
        crate::macos::send_key(code, 0);
        Ok(())
    }

    pub fn type_stream_text(text: &str) -> (TypeOutcome, usize) {
        match type_text(text) {
            Ok(()) => (TypeOutcome::Full, text.chars().count()),
            Err(e) => {
                log::warn!("streaming: macOS typing failed: {e}");
                (TypeOutcome::Failed, 0)
            }
        }
    }

    fn confirmed_before_submit(
        verify_field: bool,
        expected: &str,
        expected_window: isize,
    ) -> Option<bool> {
        if verify_field && !expected.is_empty() {
            super::field_contains_settled(expected_window, expected)
        } else {
            None
        }
    }

    pub fn paste_text(
        text: &str,
        method: &str,
        submit: Option<&str>,
        paste_delay_ms: u64,
        paste_delay_after_ms: u64,
        restore_clipboard: bool,
        _terminal_direct: bool,
        expected_window: isize,
        verify_field: bool,
    ) -> Result<super::PasteReport, String> {
        let _guard = clipboard_guard();
        ensure_target(expected_window)?;
        if method == "none" {
            return Ok(super::PasteReport::default());
        }
        let delay = Duration::from_millis(paste_delay_ms);
        let typed = super::flatten_control_chars(text);
        let clip = super::sanitize_clipboard_text(text);
        if method == "direct" || method == "type" {
            std::thread::sleep(delay);
            ensure_target(expected_window)?;
            type_text(&typed)?;
            if let Some(key) = submit {
                std::thread::sleep(Duration::from_millis(50));
                ensure_target(expected_window)?;
                let confirmed = confirmed_before_submit(verify_field, &typed, expected_window);
                if confirmed == Some(false) {
                    return Ok(super::PasteReport {
                        confirmed_before_submit: confirmed,
                        submit_skipped: true,
                    });
                }
                ensure_target(expected_window)?;
                send_submit(key)?;
                return Ok(super::PasteReport {
                    confirmed_before_submit: confirmed,
                    submit_skipped: false,
                });
            }
            return Ok(super::PasteReport::default());
        }
        if method != "clipboard" {
            return Err(format!("unknown paste method '{method}'"));
        }
        // What actually landed in the target: typed text for the typing
        // fallbacks, the clipboard payload (with its line breaks) after Cmd+V.
        let mut verify_expected: Option<&str> = None;
        let saved = if restore_clipboard {
            crate::macos::pasteboard_snapshot()
        } else {
            None
        };
        if restore_clipboard && saved.is_none() {
            log::warn!("paste: clipboard snapshot unavailable; typing to preserve it");
            ensure_target(expected_window)?;
            type_text(&typed)?;
            verify_expected = Some(&typed);
        } else if let Err(e) = set_clipboard_transient(&clip) {
            log::warn!("paste: clipboard unavailable ({e}); typing instead");
            ensure_target(expected_window)?;
            type_text(&typed)?;
            verify_expected = Some(&typed);
        } else {
            std::thread::sleep(delay.max(Duration::from_millis(40)));
            if let Err(e) = ensure_target(expected_window) {
                if let Some(snapshot) = saved.as_ref() {
                    let _ = crate::macos::pasteboard_restore_snapshot_if_matches(&clip, snapshot);
                }
                return Err(e);
            }
            send_cmd(crate::macos::KEY_V, 0);
            verify_expected = Some(&clip);
            std::thread::sleep(Duration::from_millis(paste_delay_after_ms.max(50)));
            if let Some(snapshot) = saved.as_ref() {
                if !crate::macos::pasteboard_restore_snapshot_if_matches(&clip, snapshot) {
                    log::info!("paste: clipboard changed by target app; skipping restore");
                }
            }
        }
        if let Some(key) = submit {
            std::thread::sleep(Duration::from_millis(50));
            ensure_target(expected_window)?;
            let confirmed = match verify_expected {
                Some(expected) => confirmed_before_submit(verify_field, expected, expected_window),
                None => None,
            };
            if confirmed == Some(false) {
                return Ok(super::PasteReport {
                    confirmed_before_submit: confirmed,
                    submit_skipped: true,
                });
            }
            ensure_target(expected_window)?;
            send_submit(key)?;
            return Ok(super::PasteReport {
                confirmed_before_submit: confirmed,
                submit_skipped: false,
            });
        }
        Ok(super::PasteReport::default())
    }

    /// Copy the selection and restore the previous clipboard content.
    pub fn copy_selection() -> Result<String, String> {
        let _guard = clipboard_guard();
        // A full pasteboard snapshot keeps images and files, not only text
        // (#677). Without one the selection copy would destroy non-text data,
        // so refuse before touching the clipboard.
        let Some(snapshot) = crate::macos::pasteboard_snapshot() else {
            return Err("clipboard snapshot unavailable; not copying selection".into());
        };
        let before_count = crate::macos::pasteboard_change_count();
        send_cmd(crate::macos::KEY_C, 0);
        let mut found = None;
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(25));
            if crate::macos::pasteboard_change_count() != before_count {
                if let Some(text) = get_clipboard() {
                    // A selection identical to the previous clipboard still
                    // bumps the change count; accept it instead of timing out.
                    if !text.trim().is_empty() {
                        found = Some(text);
                        break;
                    }
                }
            }
        }
        if let Some(text) = found.as_deref() {
            // Compare and restore the whole snapshot in one native pasteboard
            // call so a foreign Copy between the check and the write is never
            // overwritten (#677).
            let restored = crate::macos::pasteboard_restore_snapshot_if_matches(text, &snapshot);
            if !restored {
                log::debug!("paste: selection clipboard changed before restore; kept foreign copy");
            }
        }
        found
            .filter(|t| !t.trim().is_empty())
            .ok_or_else(|| "no text selected".into())
    }

    pub fn send_undo() -> Result<(), String> {
        send_cmd(crate::macos::KEY_Z, 0);
        Ok(())
    }

    pub fn current_clipboard_text() -> Option<String> {
        let _guard = clipboard_guard();
        get_clipboard()
    }

    pub fn copy_text(text: &str) -> Result<(), String> {
        let _guard = clipboard_guard();
        set_clipboard(text)
    }

    pub fn restore_if_matches(expected: &str, previous: Option<&str>) -> bool {
        let _guard = clipboard_guard();
        // Compare and write in one native pasteboard call.
        crate::macos::pasteboard_restore_if_matches(expected, previous)
    }

    /// Window identity on macOS is the frontmost application's process id:
    /// there is no stable public window handle without Screen Recording
    /// access, and app-level focus is what the user changes between record
    /// and paste.
    pub fn foreground_window() -> isize {
        crate::macos::frontmost_pid() as isize
    }

    pub fn focus_window(handle: isize) -> bool {
        // Activating a specific window needs Accessibility and is not needed
        // for the pid-level check; let callers use their normal focus path.
        let _ = handle;
        false
    }
}

/// Windows handle of the current foreground window, captured so streaming
/// never types into an application the user switched to mid-dictation.
#[cfg(windows)]
pub(crate) fn foreground_window() -> isize {
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize }
}

/// Bring a previously captured window back to the foreground (#459). Needed
/// after the preview window took focus; a preview choice is pasted into the
/// target window the session started in.
#[cfg(windows)]
pub(crate) fn focus_window(handle: isize) -> bool {
    if handle == 0 {
        return false;
    }
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(
            windows::Win32::Foundation::HWND(handle as *mut core::ffi::c_void),
        )
        .as_bool()
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn focus_window(handle: isize) -> bool {
    linux_imp::focus_window(handle)
}

#[cfg(target_os = "macos")]
pub(crate) fn focus_window(handle: isize) -> bool {
    macos_imp::focus_window(handle)
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(crate) fn focus_window(_handle: isize) -> bool {
    false
}

#[cfg(target_os = "linux")]
pub(crate) fn foreground_window() -> isize {
    linux_imp::foreground_window()
}

#[cfg(target_os = "macos")]
pub(crate) fn foreground_window() -> isize {
    macos_imp::foreground_window()
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(crate) fn foreground_window() -> isize {
    0
}

/// Streaming dictation: type a finalized phrase directly, never press Enter.
/// Newlines are flattened by the caller so a line break cannot submit a form.
#[cfg(windows)]
pub(crate) fn type_stream_text(
    text: &str,
    policy: &InsertionPolicy,
    expected_window: isize,
) -> (TypeOutcome, usize) {
    clear_type_stop();
    // Punto Switcher watches SendInput keystrokes and rewrites them (#683):
    // with it running, a live phrase goes through the clipboard instead.
    if punto_switcher_running() {
        let count = text.chars().count();
        return match imp::paste_text(
            text,
            "clipboard",
            None,
            20,
            0,
            true,
            false,
            expected_window,
            true,
        ) {
            Ok(_) => (TypeOutcome::Full, count),
            Err(e) => {
                log::warn!("streaming: clipboard insertion failed: {e}");
                (TypeOutcome::Failed, 0)
            }
        };
    }
    if let Some(result) = imp::verified_edit_stream_text(text, policy, expected_window) {
        return result;
    }
    imp::type_unicode_batch(text)
}

#[cfg(target_os = "linux")]
pub(crate) fn type_stream_text(
    text: &str,
    _policy: &InsertionPolicy,
    _expected_window: isize,
) -> (TypeOutcome, usize) {
    clear_type_stop();
    linux_imp::type_stream_text(text)
}

#[cfg(target_os = "macos")]
pub(crate) fn type_stream_text(
    text: &str,
    _policy: &InsertionPolicy,
    _expected_window: isize,
) -> (TypeOutcome, usize) {
    clear_type_stop();
    macos_imp::type_stream_text(text)
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(crate) fn type_stream_text(
    _text: &str,
    _policy: &InsertionPolicy,
    _expected_window: isize,
) -> (TypeOutcome, usize) {
    clear_type_stop();
    (TypeOutcome::Failed, 0)
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
pub fn paste_text(
    text: &str,
    method: &str,
    submit: Option<&str>,
    paste_delay_ms: u64,
    paste_delay_after_ms: u64,
    restore_clipboard: bool,
    terminal_direct: bool,
    expected_window: isize,
    verify_field: bool,
) -> Result<PasteReport, String> {
    imp::paste_text(
        text,
        method,
        submit,
        paste_delay_ms,
        paste_delay_after_ms,
        restore_clipboard,
        terminal_direct,
        expected_window,
        verify_field,
    )
}

#[cfg(target_os = "linux")]
#[allow(clippy::too_many_arguments)]
pub fn paste_text(
    text: &str,
    method: &str,
    submit: Option<&str>,
    paste_delay_ms: u64,
    paste_delay_after_ms: u64,
    restore_clipboard: bool,
    terminal_direct: bool,
    expected_window: isize,
    verify_field: bool,
) -> Result<PasteReport, String> {
    linux_imp::paste_text(
        text,
        method,
        submit,
        paste_delay_ms,
        paste_delay_after_ms,
        restore_clipboard,
        terminal_direct,
        expected_window,
        verify_field,
    )
}

#[cfg(target_os = "macos")]
#[allow(clippy::too_many_arguments)]
pub fn paste_text(
    text: &str,
    method: &str,
    submit: Option<&str>,
    paste_delay_ms: u64,
    paste_delay_after_ms: u64,
    restore_clipboard: bool,
    terminal_direct: bool,
    expected_window: isize,
    verify_field: bool,
) -> Result<PasteReport, String> {
    macos_imp::paste_text(
        text,
        method,
        submit,
        paste_delay_ms,
        paste_delay_after_ms,
        restore_clipboard,
        terminal_direct,
        expected_window,
        verify_field,
    )
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn paste_text(
    _text: &str,
    _method: &str,
    _submit: Option<&str>,
    _paste_delay_ms: u64,
    _paste_delay_after_ms: u64,
    _restore_clipboard: bool,
    _terminal_direct: bool,
    _expected_window: isize,
    _verify_field: bool,
) -> Result<PasteReport, String> {
    Err("paste is not implemented on this platform".into())
}

/// Put text on the clipboard with the same privacy markers as pasted text.
#[cfg(windows)]
pub fn copy_to_clipboard(text: &str) -> Result<(), String> {
    imp::copy_text(text)
}

#[cfg(target_os = "linux")]
pub fn copy_to_clipboard(text: &str) -> Result<(), String> {
    linux_imp::copy_text(text)
}

#[cfg(target_os = "macos")]
pub fn copy_to_clipboard(text: &str) -> Result<(), String> {
    macos_imp::copy_text(text)
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn copy_to_clipboard(_text: &str) -> Result<(), String> {
    Err("clipboard is not implemented on this platform".into())
}

/// Handle to a Linux foreground clipboard owner process. On other platforms
/// the normal clipboard writer is used and there is no owner process.
pub(crate) struct ClipboardOwner {
    child: Option<std::process::Child>,
    #[cfg(target_os = "linux")]
    x11: Option<crate::x11_clipboard::X11Owner>,
}

impl ClipboardOwner {
    /// True while this process still owns the clipboard (Linux) or always on
    /// platforms without a foreground owner process.
    pub(crate) fn still_owns(&mut self) -> bool {
        #[cfg(target_os = "linux")]
        if let Some(owner) = self.x11.as_ref() {
            return owner.still_owns();
        }
        match self.child.as_mut() {
            Some(child) => matches!(child.try_wait(), Ok(None)),
            None => true,
        }
    }

    /// Restore the previous text only if the selection is still ours (#524).
    /// On X11 the switch happens inside the owner thread without claiming the
    /// selection again, so a foreign Copy between the check and the switch
    /// cannot be overwritten.
    #[cfg(target_os = "linux")]
    pub(crate) fn restore_if_owned(&mut self, previous: Option<&str>) -> bool {
        if let Some(owner) = self.x11.as_mut() {
            let restored = owner.replace_if_owned(previous.unwrap_or(""));
            if restored {
                // Keep serving the restored clipboard until another client
                // copies over it; do not close the X11 connection on drop.
                owner.detach();
            }
            return restored;
        }
        if !self.still_owns() {
            return false;
        }
        copy_to_clipboard(previous.unwrap_or("")).is_ok()
    }
}

#[cfg(target_os = "linux")]
pub fn copy_to_clipboard_owned(text: &str) -> Result<ClipboardOwner, String> {
    linux_imp::copy_text_owned(text)
}

#[cfg(not(target_os = "linux"))]
pub fn copy_to_clipboard_owned(text: &str) -> Result<ClipboardOwner, String> {
    copy_to_clipboard(text)?;
    Ok(ClipboardOwner { child: None })
}

/// Restore the clipboard only if it still holds `expected` (#524).
/// `previous == None` clears an originally empty clipboard.
#[cfg(windows)]
pub fn restore_clipboard_if_matches(expected: &str, previous: Option<&str>) -> bool {
    imp::restore_if_matches(expected, previous)
}

#[cfg(target_os = "linux")]
#[allow(dead_code)]
pub fn restore_clipboard_if_matches(expected: &str, previous: Option<&str>) -> bool {
    linux_imp::restore_if_matches(expected, previous)
}

#[cfg(target_os = "macos")]
pub fn restore_clipboard_if_matches(expected: &str, previous: Option<&str>) -> bool {
    macos_imp::restore_if_matches(expected, previous)
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn restore_clipboard_if_matches(_expected: &str, _previous: Option<&str>) -> bool {
    false
}

/// Shared compare-and-restore protocol for the Linux clipboard backend. The
/// clipboard is read once to compare and read again right before the write,
/// with a short settle gap, so a copy that lands while the first platform read
/// is in flight aborts the restore instead of being overwritten (#524). The
/// caller serializes VoiceDeck's own clipboard writers.
#[allow(dead_code)]
fn restore_matching_clipboard(
    expected: &str,
    previous: Option<&str>,
    mut read: impl FnMut() -> Option<String>,
    mut write: impl FnMut(&str) -> bool,
) -> bool {
    if read().as_deref() != Some(expected) {
        return false;
    }
    std::thread::sleep(std::time::Duration::from_millis(10));
    if read().as_deref() != Some(expected) {
        return false;
    }
    write(previous.unwrap_or(""))
}

#[cfg(windows)]
fn send_undo() -> Result<(), String> {
    imp::send_undo()
}

#[cfg(target_os = "linux")]
fn send_undo() -> Result<(), String> {
    linux_imp::send_undo()
}

#[cfg(target_os = "macos")]
fn send_undo() -> Result<(), String> {
    macos_imp::send_undo()
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn send_undo() -> Result<(), String> {
    Err("undo is not implemented on this platform".into())
}

/// Current clipboard text, used by snippet variables (#321).
#[cfg(windows)]
pub fn current_clipboard_text() -> Option<String> {
    imp::current_clipboard_text()
}

#[cfg(target_os = "linux")]
pub fn current_clipboard_text() -> Option<String> {
    linux_imp::current_clipboard_text()
}

#[cfg(target_os = "macos")]
pub fn current_clipboard_text() -> Option<String> {
    macos_imp::current_clipboard_text()
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn current_clipboard_text() -> Option<String> {
    None
}

/// Copy the current selection and restore the clipboard afterwards.
#[cfg(windows)]
pub fn copy_selection() -> Result<String, String> {
    imp::copy_selection()
}

#[cfg(target_os = "linux")]
pub fn copy_selection() -> Result<String, String> {
    linux_imp::copy_selection()
}

#[cfg(target_os = "macos")]
pub fn copy_selection() -> Result<String, String> {
    macos_imp::copy_selection()
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn copy_selection() -> Result<String, String> {
    Err("selection copy is not implemented on this platform".into())
}

/// What paste_text could verify before it pressed the submit key (#525).
#[derive(Clone, Copy, Debug, Default)]
pub struct PasteReport {
    /// `Some(true)`: the field contained the text right after typing and
    /// before auto-submit. `Some(false)`: it did not. `None`: unavailable or
    /// submit happens later (reliable clipboard path).
    pub confirmed_before_submit: Option<bool>,
    /// The submit key was not pressed because the readable field never showed
    /// the inserted text (#525): a real insertion failure, not an unverified
    /// send.
    pub submit_skipped: bool,
}

/// Result of one insertion, including optional per-app post-insert action (#349).
#[derive(Debug, Clone)]
pub struct PasteOutcome {
    pub inserted: bool,
    pub post_insert_action: Option<String>,
    pub post_insert_result: Option<String>,
    /// Idempotent insertion outcome (#496): insert_confirmed |
    /// duplicate_suppressed | insert_unverified | insert_failed.
    pub insert_status: Option<String>,
    /// Why the verified insertion protocol stopped (#569), persisted to
    /// history as `insert_reason` when present.
    pub insert_reason: Option<String>,
}

#[cfg(windows)]
fn paste_insertion_precheck(
    policy: &InsertionPolicy,
    expected_window: isize,
    text: &str,
) -> Option<crate::insert_protocol::StopReason> {
    imp::paste_insertion_block(policy, expected_window, text)
}

#[cfg(not(windows))]
fn paste_insertion_precheck(
    _policy: &InsertionPolicy,
    _expected_window: isize,
    _text: &str,
) -> Option<crate::insert_protocol::StopReason> {
    None
}

fn stopped_paste_outcome(
    app: &tauri::AppHandle,
    text: &str,
    settings: &crate::settings::Settings,
    policy: &InsertionPolicy,
    reason: crate::insert_protocol::StopReason,
) -> PasteOutcome {
    use tauri::Emitter;
    log::warn!(
        "paste: insertion stopped before write ({})",
        reason.as_str()
    );
    let msg = match policy.on_unverifiable {
        crate::insert_protocol::OnUnverifiable::Panel => {
            if !text.is_empty() {
                let _ = crate::result_panel::show(app, text, None);
            }
            crate::overlay::localized_message(
                app,
                "Вставка остановлена — текст в панели",
                "Insertion stopped — transcript is in the panel",
            )
        }
        crate::insert_protocol::OnUnverifiable::Clipboard => {
            if !text.is_empty() {
                let _ = copy_to_clipboard(text);
                let _ = crate::paste_fallback::open_fallback_app(text, settings);
            }
            crate::overlay::localized_message(
                app,
                "Вставка остановлена — текст в буфере обмена",
                "Insertion stopped — transcript is on the clipboard",
            )
        }
        crate::insert_protocol::OnUnverifiable::Block => {
            crate::overlay::localized_message(app, "Вставка остановлена", "Insertion stopped")
        }
    };
    crate::overlay::set_state(app, "error", None, Some(&msg));
    crate::notices::publish(
        app,
        "insert.stopped",
        "warning",
        &msg,
        serde_json::json!({
            "reason": reason.as_str(),
            "fallback": policy.on_unverifiable.as_str(),
        }),
        12_000,
    );
    let _ = app.emit("paste-error", msg);
    PasteOutcome {
        inserted: false,
        post_insert_action: None,
        post_insert_result: None,
        insert_status: Some("insert_failed".into()),
        insert_reason: Some(reason.as_str().to_string()),
    }
}

#[cfg(windows)]
pub(crate) fn secure_input_active() -> bool {
    imp::foreground_elevated()
}

#[cfg(target_os = "macos")]
pub(crate) fn secure_input_active() -> bool {
    crate::macos::secure_event_input()
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn secure_input_active() -> bool {
    false
}

#[cfg(windows)]
fn send_post_insert_key(key: &str) -> Result<(), String> {
    imp::send_post_insert_key(key)
}

#[cfg(target_os = "linux")]
fn send_post_insert_key(key: &str) -> Result<(), String> {
    linux_imp::send_post_insert_key(key)
}

#[cfg(target_os = "macos")]
fn send_post_insert_key(key: &str) -> Result<(), String> {
    macos_imp::send_post_insert_key(key)
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn send_post_insert_key(_key: &str) -> Result<(), String> {
    Err("post-insert key is not implemented on this platform".into())
}

/// Poll the focused field before auto-submit (#525): slow targets
/// (browsers/Electron) may apply the synthetic input asynchronously, so one
/// immediate read after typing can miss the text that is already accepted.
/// 30 polls x 20 ms (600 ms total) give a slow but working target time to
/// show the text before the submission decision; only when the field never
/// shows it within this window is the insertion treated as failed.
#[cfg(any(windows, target_os = "macos"))]
fn field_contains_settled(expected_window: isize, text: &str) -> Option<bool> {
    if expected_window == 0 || text.is_empty() {
        return None;
    }
    let mut last = None;
    for attempt in 0..30 {
        last = crate::corrections::focused_field_text(expected_window);
        if last.as_deref().is_some_and(|value| value.contains(text)) {
            return Some(true);
        }
        if attempt < 29 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    last.map(|value| value.contains(text))
}

/// Decide the History insert status from the available verification signals.
/// With auto-submit the post snapshot can be empty because Enter cleared the
/// field, and a slow target may accept the text only after the last
/// pre-submit poll but before Enter is processed (#525). Neither case is a
/// confirmed failure; only a no-submit snapshot mismatch can be Failed.
/// `submitted` means the submit key was actually pressed: an unconfirmed
/// readable field where Enter was skipped (`submit_skipped`) is a real
/// insertion failure, not an unverified send.
/// True when a key that can submit or clear the field was actually pressed:
/// the auto-submit key (unless it was skipped) or a sent post-insert key.
fn paste_was_submitted(has_submit_key: bool, submit_skipped: bool, post_insert_sent: bool) -> bool {
    (has_submit_key && !submit_skipped) || post_insert_sent
}

fn decide_paste_insert_outcome(
    confirmed_before_submit: Option<bool>,
    before: Option<&str>,
    after: Option<&str>,
    text: &str,
    submitted: bool,
) -> crate::insert_verify::InsertOutcome {
    use crate::insert_verify::InsertOutcome;
    match confirmed_before_submit {
        Some(true) => InsertOutcome::Confirmed,
        Some(false) if submitted => InsertOutcome::Unverified,
        Some(false) => InsertOutcome::Failed,
        None => {
            let decided = crate::insert_verify::decide_insert_outcome(before, after, text, true);
            if decided == InsertOutcome::Failed && submitted {
                InsertOutcome::Unverified
            } else {
                decided
            }
        }
    }
}

/// Longest gap between two inserts of the same transcript that still
/// counts as one delivery being retried (#680). A word dictated again on
/// purpose takes a hotkey press, the words and a transcription, far more
/// than this.
const DUPLICATE_SUPPRESS_WINDOW: std::time::Duration = std::time::Duration::from_millis(1200);

/// Transcript and time of the last insert, so an immediate retry of the same
/// delivery is recognised as a duplicate (#496, #680).
static LAST_TRANSCRIPT_INSERT: std::sync::Mutex<Option<(String, std::time::Instant)>> =
    std::sync::Mutex::new(None);

fn note_transcript_inserted(text: &str) {
    if let Ok(mut last) = LAST_TRANSCRIPT_INSERT.lock() {
        *last = Some((text.trim().to_string(), std::time::Instant::now()));
    }
}

fn last_same_transcript_insert_age(wanted: &str) -> Option<std::time::Duration> {
    let last = LAST_TRANSCRIPT_INSERT.lock().ok()?;
    let (text, at) = last.as_ref()?;
    (text == wanted.trim()).then(|| at.elapsed())
}

/// Whether the target field already showing the transcript is a duplicate of
/// the insert that just happened, or simply the words the user dictated
/// before (#680). The recovery replay of the delivery journal has its own
/// duplicate decision (`decide_recovery`); this one only covers a retry
/// within the same delivery.
fn duplicate_insert_is_suppressed(
    field_before: Option<&str>,
    wanted: &str,
    last_same_insert_age: Option<std::time::Duration>,
) -> bool {
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return false;
    }
    let shows_it = field_before.is_some_and(|value| {
        value.trim() == wanted || (wanted.chars().count() >= 12 && value.contains(wanted))
    });
    shows_it && last_same_insert_age.is_some_and(|age| age <= DUPLICATE_SUPPRESS_WINDOW)
}

/// Paste the finished transcript according to the persisted output prefs.
pub fn paste_transcript(app: &tauri::AppHandle, text: &str, expected_window: isize) -> bool {
    paste_transcript_ex(app, text, expected_window).inserted
}

pub fn paste_transcript_ex(
    app: &tauri::AppHandle,
    text: &str,
    expected_window: isize,
) -> PasteOutcome {
    paste_transcript_with_selection(app, text, expected_window, None)
}

/// Paste using the profile already resolved for this dictation (#409), so
/// site rules apply the same cleanup style and post-insert gate.
pub fn paste_transcript_ex_with_profile(
    app: &tauri::AppHandle,
    text: &str,
    expected_window: isize,
    selection: Option<&crate::app_modes::ProfileSelection>,
) -> PasteOutcome {
    paste_transcript_with_selection(app, text, expected_window, selection)
}

fn paste_transcript_with_selection(
    app: &tauri::AppHandle,
    text: &str,
    expected_window: isize,
    selection: Option<&crate::app_modes::ProfileSelection>,
) -> PasteOutcome {
    use tauri::Emitter;
    let target_exe = crate::app_modes::target_exe(expected_window);
    let (_, title) = crate::app_modes::foreground_app();
    let mut settings = crate::settings::load(app);
    if let Some(selection) = selection {
        crate::app_modes::apply_selection(&mut settings, selection);
    } else {
        crate::app_modes::apply_overrides_for(&mut settings, &target_exe, &title);
    }
    let method = settings
        .paste_method
        .clone()
        .unwrap_or_else(|| "clipboard".into());
    let submit = if settings.auto_submit.unwrap_or(false) && method != "none" {
        Some(
            settings
                .auto_submit_key
                .clone()
                .unwrap_or_else(|| "enter".into()),
        )
    } else {
        None
    };
    let post_insert = settings
        .post_insert
        .as_ref()
        .and_then(|profile| profile.normalized());
    let delay = settings.paste_delay_ms.unwrap_or(0) as u64;
    let delay_after = settings.paste_delay_after_ms.unwrap_or(800).min(3_000) as u64;
    let restore_clipboard =
        restore_clipboard_for(settings.clipboard_handling.as_deref().unwrap_or("restore"));
    let terminal_direct = settings.terminal_direct.unwrap_or(true);
    let verify_text = expected_pasted_text(text, &method, terminal_direct, &target_exe);
    let read_supported = expected_window != 0
        && !verify_text.is_empty()
        && crate::insert_verify::read_allowed(&settings, &target_exe);
    let before = if read_supported {
        crate::corrections::focused_field_text(expected_window)
    } else {
        None
    };
    let duplicate = read_supported
        && duplicate_insert_is_suppressed(
            before.as_deref(),
            &verify_text,
            last_same_transcript_insert_age(&verify_text),
        );
    if duplicate {
        log::info!(
            "paste: the same transcript was just inserted into the target; suppressing duplicate"
        );
        // A retry of the same delivery keeps the window open for its next
        // attempt; the user's next dictation is far beyond it (#680).
        note_transcript_inserted(&verify_text);
        return PasteOutcome {
            inserted: true,
            post_insert_action: None,
            post_insert_result: None,
            insert_status: Some("duplicate_suppressed".into()),
            insert_reason: None,
        };
    }
    let insertion_policy = crate::insert_protocol::InsertionPolicy::from_settings(&settings);
    if method != "none" && !text.trim().is_empty() {
        if let Some(reason) = paste_insertion_precheck(&insertion_policy, expected_window, text) {
            return stopped_paste_outcome(app, text, &settings, &insertion_policy, reason);
        }
    }
    match paste_text(
        text,
        &method,
        submit.as_deref(),
        delay,
        delay_after,
        restore_clipboard,
        terminal_direct,
        expected_window,
        read_supported,
    ) {
        Ok(report) => {
            log::info!("paste: ok via {method}");
            note_insert(expected_window);
            note_transcript_inserted(&verify_text);
            let _ = app.emit("paste-done", ());
            let mut outcome = PasteOutcome {
                inserted: true,
                post_insert_action: None,
                post_insert_result: None,
                insert_status: None,
                insert_reason: None,
            };
            let mut post_insert_sent = false;
            if let Some((key, delay_ms)) = post_insert {
                let blocked_reason = |settings: &crate::settings::Settings| {
                    if crate::app_modes::is_private_app(settings, &target_exe) {
                        Some("excluded-app")
                    } else if secure_input_active() {
                        Some("secure-input")
                    } else if expected_window != 0 && foreground_window() != expected_window {
                        Some("window-changed")
                    } else {
                        None
                    }
                };
                // When auto-submit was skipped the field never confirmed the
                // transcript; sending Return here would submit an empty or
                // foreign message (#543).
                let mut blocked = if report.submit_skipped {
                    Some("submit-skipped")
                } else {
                    blocked_reason(&settings)
                };
                if blocked.is_none() && delay_ms > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(delay_ms as u64));
                    // Focus can move to another window (or a secure prompt)
                    // while the configured delay elapses; re-check before
                    // sending the keystroke.
                    blocked = blocked_reason(&settings);
                }
                outcome.post_insert_action = Some(key.to_string());
                if let Some(reason) = blocked {
                    log::warn!("post-insert: blocked ({reason})");
                    outcome.post_insert_result = Some(format!("blocked:{reason}"));
                } else {
                    match send_post_insert_key(key) {
                        Ok(()) => {
                            log::info!("post-insert: sent {key}");
                            outcome.post_insert_result = Some("sent".into());
                            post_insert_sent = true;
                        }
                        Err(e) => {
                            log::warn!("post-insert: failed ({e})");
                            outcome.post_insert_result = Some(format!("failed:{e}"));
                        }
                    }
                }
            }
            outcome.insert_status = Some(if !read_supported || before.is_none() {
                "insert_unverified".to_string()
            } else {
                let after = crate::corrections::focused_field_text(expected_window);
                // Terminals are never read here: `insert_verify::read_allowed`
                // refuses them, because a terminal buffer is scrollback, not
                // a field (the comparison there both false-fails on wrapping
                // and would suppress a command the user really repeats) (#676).
                let decided = decide_paste_insert_outcome(
                    report.confirmed_before_submit,
                    before.as_deref(),
                    after.as_deref(),
                    &verify_text,
                    paste_was_submitted(submit.is_some(), report.submit_skipped, post_insert_sent),
                );
                log::info!("paste: verification outcome={}", decided.as_str());
                if decided == crate::insert_verify::InsertOutcome::Failed {
                    outcome.inserted = false;
                    let msg = crate::overlay::localized_message(
                        app,
                        "Не удалось подтвердить вставку текста",
                        "Could not confirm the inserted text",
                    );
                    // The island must not stay on "transcribing" (#673) and
                    // the failure has to be visible there (#682).
                    crate::overlay::set_state(app, "error", None, Some(&msg));
                    crate::notices::publish(
                        app,
                        "paste.failed",
                        "error",
                        &msg,
                        serde_json::json!({ "reason": "insert_not_confirmed" }),
                        12_000,
                    );
                }
                decided.as_str().to_string()
            });
            outcome
        }
        Err(e) if e == WINDOW_CHANGED => {
            log::warn!("paste: target window changed; the transcript goes to the clipboard");
            let _ = copy_to_clipboard(text);
            let msg = crate::overlay::localized_message(
                app,
                "Окно изменилось — текст в буфере обмена",
                "Window changed — the transcript is on the clipboard",
            );
            crate::overlay::set_state(app, "error", None, Some(&msg));
            crate::notices::publish(
                app,
                "paste.window-changed",
                "warning",
                &msg,
                serde_json::json!({}),
                10_000,
            );
            let _ = app.emit("paste-error", msg);
            if let Err(fallback) = crate::paste_fallback::open_fallback_app(text, &settings) {
                log::warn!("paste fallback: {fallback}");
            }
            PasteOutcome {
                inserted: false,
                post_insert_action: None,
                post_insert_result: None,
                insert_status: Some("insert_failed".into()),
                insert_reason: None,
            }
        }
        Err(e) if e == CLIPBOARD_FALLBACK => {
            log::warn!("paste: {e}; the transcript stays on the clipboard");
            let msg = crate::overlay::localized_message(
                app,
                "Текст в буфере обмена — нажмите Ctrl+V",
                "Transcript is on the clipboard — press Ctrl+V",
            );
            crate::overlay::set_state(app, "error", None, Some(&msg));
            crate::notices::publish(
                app,
                "paste.clipboard-fallback",
                "warning",
                &msg,
                serde_json::json!({}),
                12_000,
            );
            let _ = app.emit("paste-error", msg);
            if let Err(fallback) = crate::paste_fallback::open_fallback_app(text, &settings) {
                log::warn!("paste fallback: {fallback}");
            }
            PasteOutcome {
                inserted: false,
                post_insert_action: None,
                post_insert_result: None,
                insert_status: Some("insert_failed".into()),
                insert_reason: None,
            }
        }
        Err(e) => {
            log::error!("paste failed: {e}");
            // Leave the island (#673) and show the reason there (#682).
            let shown = crate::overlay::localized_error(app, &e);
            crate::overlay::set_state(app, "error", None, Some(&shown));
            crate::notices::publish(
                app,
                "paste.failed",
                "error",
                &e,
                serde_json::json!({}),
                15_000,
            );
            let _ = app.emit("paste-error", e);
            if let Err(fallback) = crate::paste_fallback::open_fallback_app(text, &settings) {
                log::warn!("paste fallback: {fallback}");
            }
            PasteOutcome {
                inserted: false,
                post_insert_action: None,
                post_insert_result: None,
                insert_status: Some("insert_failed".into()),
                insert_reason: None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        duplicate_insert_is_suppressed, effective_paste_method, flatten_control_chars,
        ime_blocks_post_insert, is_punto_process_name, restore_clipboard_for,
        sanitize_clipboard_text,
    };

    #[test]
    fn post_insert_keys_are_withheld_while_an_input_method_composes() {
        // #679: Return, Escape and Tab would confirm, cancel or pick inside
        // the composition instead of reaching the form.
        assert!(ime_blocks_post_insert(true).is_err());
        assert!(ime_blocks_post_insert(false).is_ok());
    }

    #[test]
    fn windows_ask_the_ime_composition_before_submit_and_post_insert_keys() {
        // #679: both key paths of the Windows backend guard their keys.
        let src = include_str!("paste.rs");
        let post_insert = src
            .find("pub(super) fn send_post_insert_key")
            .expect("post-insert key");
        let body = &src[post_insert..];
        let body = &body[..body.find("\n    }").expect("end of the function")];
        assert!(
            body.contains("ime_composing()"),
            "post-insert Return/Tab/Esc skip the IME check"
        );
        let submit = src.find("fn send_submit(").expect("submit key");
        let submit_body = &src[submit..submit + 600];
        assert!(
            submit_body.contains("ime_composing()"),
            "auto-submit Enter skips the IME check"
        );
    }

    #[test]
    fn a_failed_injection_on_the_reliable_path_is_an_error_not_a_success() {
        // #675: the main Windows clipboard path returns the Ctrl+V failure
        // and skips the classic fallback: the caller reports it and opens
        // the paste window instead of a silent success, and the island names
        // the cause in the UI language.
        let src = include_str!("paste.rs");
        let reliable = src
            .find("fn paste_via_clipboard_reliable")
            .expect("reliable path");
        let body = &src[reliable..];
        let body = &body[..body.find("\n    }\n").expect("end of the function")];
        assert!(
            body.contains("return Err(super::CTRL_V_NOT_SENT.into());"),
            "the reliable path still treats a failed Ctrl+V as success"
        );
        let text_fn = src.find("pub fn paste_text(").expect("paste_text");
        let rest = &src[text_fn..];
        let text_body = &rest[..rest.find("\n    }\n").expect("end of paste_text")];
        assert!(
            text_body.contains(
                "Err(e) if e == super::WINDOW_CHANGED || e == super::CTRL_V_NOT_SENT => return Err(e),"
            ),
            "the failed injection falls into the classic fallback"
        );
        assert!(
            crate::overlay::error_cause(super::CTRL_V_NOT_SENT).is_some(),
            "the island shows the raw English message to a Russian user"
        );
    }

    #[test]
    fn a_restore_keeps_the_non_text_formats_of_the_clipboard() {
        // #677: the paste restore and the result-panel restore write the
        // previous text back without dropping images, HTML or custom
        // formats; rich text counts as non-text on the Linux target list.
        let src = include_str!("paste.rs");
        assert!(src.contains("fn clipboard_set_text_keeping_formats("));
        // Four restore branches use the keeping variant; this test's own
        // literal is counted as a fifth occurrence.
        assert_eq!(
            src.matches("let _ = clipboard_set_text_keeping_formats(")
                .count(),
            5,
            "a restore branch still writes the text without the formats"
        );
        assert!(
            !src.contains(concat!("clipboard_set_private_text(", "&prev)")),
            "a restore branch still writes text only"
        );
        let restore = src
            .find("pub fn restore_if_matches(")
            .expect("restore_if_matches");
        let body = &src[restore..restore + 1600];
        assert!(
            body.contains("let keep = snapshot_open_formats();")
                && body.contains("clipboard_apply_formats(&keep);"),
            "the result-panel copy restore drops the non-text formats"
        );
        assert!(super::non_text_targets("text/html"));
        assert!(super::non_text_targets("text/rtf\nTARGETS"));
        assert!(super::non_text_targets("image/png\nTARGETS"));
        assert!(!super::non_text_targets(
            "text/plain\ntext/plain;charset=utf-8\nTARGETS\nTIMESTAMP"
        ));
    }

    #[test]
    fn one_terminal_list_drives_the_paste_path_and_terminals_are_not_read() {
        // #676: tabby, foot, openconsole and wezterm-gui are terminals for
        // every decision (expected text, typing method, read lockout), and
        // the unreachable terminal comparison is gone.
        assert!(crate::result_panel::is_terminal_exe("tabby.exe"));
        assert!(crate::result_panel::is_terminal_exe("foot"));
        assert!(crate::result_panel::is_terminal_exe("OpenConsole.exe"));
        assert!(crate::result_panel::is_terminal_exe("wezterm-gui.exe"));
        assert_eq!(
            super::expected_pasted_text("первая строка\nвторая", "clipboard", true, "tabby.exe"),
            "первая строка вторая",
            "a terminal types flattened text: the old local list kept the newlines here"
        );
        let settings = crate::settings::Settings::default();
        for exe in ["tabby.exe", "foot", "OpenConsole.exe", "wezterm-gui.exe"] {
            assert!(
                !crate::insert_verify::read_allowed(&settings, exe),
                "{exe} must not be read for verification"
            );
        }
        let src = include_str!("paste.rs");
        assert!(
            !src.contains(concat!("fn terminal_", "comparable(")),
            "the dead terminal comparison is back"
        );
        assert!(
            !src.contains("\"openconsole\""),
            "a second terminal list is back in paste.rs"
        );
    }

    #[test]
    fn punto_switcher_typing_goes_through_the_clipboard() {
        // #683: Punto Switcher processes are recognised by name, and while
        // one runs the typing method becomes the clipboard method.
        assert!(is_punto_process_name("Punto.exe"));
        assert!(is_punto_process_name("PUNTO.EXE"));
        assert!(is_punto_process_name("PuntoSwitcher.exe"));
        assert!(!is_punto_process_name("punto.txt"));
        assert!(!is_punto_process_name("notepad.exe"));
        assert!(!is_punto_process_name("puntoware.exe"));
        assert_eq!(effective_paste_method("direct", true), "clipboard");
        assert_eq!(effective_paste_method("direct", false), "direct");
        // The clipboard method itself and "none" are untouched either way.
        assert_eq!(effective_paste_method("clipboard", true), "clipboard");
        assert_eq!(effective_paste_method("none", true), "none");
    }

    #[test]
    fn a_retry_of_the_same_insert_is_a_duplicate_and_a_repeat_is_not() {
        use std::time::Duration;
        // A retry of the same delivery right after the insert: the field
        // already shows the transcript and the insert just happened (#606).
        assert!(duplicate_insert_is_suppressed(
            Some("Привет"),
            "Привет",
            Some(Duration::from_millis(120))
        ));
        // The user dictated the same word again on purpose: it comes later
        // and must be inserted (#680).
        assert!(!duplicate_insert_is_suppressed(
            Some("Привет"),
            "Привет",
            Some(Duration::from_secs(5))
        ));
        // Nothing was inserted by this delivery (fresh process, or the field
        // text came from somewhere else): not a duplicate.
        assert!(!duplicate_insert_is_suppressed(
            Some("Привет"),
            "Привет",
            None
        ));
        // Another field content is not it.
        assert!(!duplicate_insert_is_suppressed(
            Some("Другое"),
            "Привет",
            Some(Duration::from_millis(50))
        ));
        // Long transcripts are still suppressed inside a longer field, within
        // the window only.
        let long = "Проверка связи один два три";
        assert!(duplicate_insert_is_suppressed(
            Some("начало Проверка связи один два три"),
            long,
            Some(Duration::from_millis(200))
        ));
        assert!(!duplicate_insert_is_suppressed(
            Some("начало Проверка связи один два три"),
            long,
            Some(Duration::from_secs(3))
        ));
    }

    #[test]
    fn clipboard_handling_defaults_to_restore() {
        assert!(restore_clipboard_for("restore"));
        assert!(restore_clipboard_for(""));
        assert!(restore_clipboard_for("unknown"));
        assert!(!restore_clipboard_for("leave"));
    }

    #[test]
    fn flatten_removes_control_chars_and_newlines() {
        assert_eq!(flatten_control_chars("hello\r\nworld\u{7}"), "hello world");
        assert_eq!(flatten_control_chars("  a   b  "), "a b");
    }

    #[test]
    fn sanitize_keeps_lines_but_strips_controls() {
        assert_eq!(sanitize_clipboard_text("a\nb\tc\u{0}d\u{1b}e"), "a\nb\tcde");
    }

    #[test]
    fn clipboard_restore_rechecks_before_writing() {
        use super::restore_matching_clipboard;
        use std::cell::RefCell;
        let board = RefCell::new(Some("answer".to_string()));
        assert!(restore_matching_clipboard(
            "answer",
            Some("original"),
            || board.borrow().clone(),
            |text| {
                *board.borrow_mut() = Some(text.to_string());
                true
            },
        ));
        assert_eq!(board.borrow().as_deref(), Some("original"));

        // A copy that lands while the first read is in flight is seen by the
        // fresh pre-write check and is not overwritten.
        let board = RefCell::new(Some("answer".to_string()));
        let reads = std::cell::Cell::new(0);
        assert!(!restore_matching_clipboard(
            "answer",
            Some("original"),
            || {
                let n = reads.get();
                reads.set(n + 1);
                if n == 0 {
                    board.borrow().clone()
                } else {
                    *board.borrow_mut() = Some("external copy".to_string());
                    board.borrow().clone()
                }
            },
            |text| {
                *board.borrow_mut() = Some(text.to_string());
                true
            },
        ));
        assert_eq!(board.borrow().as_deref(), Some("external copy"));
    }

    #[test]
    fn sent_post_insert_counts_as_submitted() {
        use super::paste_was_submitted;
        assert!(paste_was_submitted(true, false, false));
        assert!(!paste_was_submitted(true, true, false));
        assert!(paste_was_submitted(false, false, true));
        assert!(paste_was_submitted(true, true, true));
    }

    #[test]
    fn submit_miss_is_unverified_not_failed() {
        use super::decide_paste_insert_outcome;
        use crate::insert_verify::InsertOutcome;
        assert_eq!(
            decide_paste_insert_outcome(Some(true), Some(""), Some(""), "sent", true),
            InsertOutcome::Confirmed
        );
        // Poll missed, but the target may have accepted text just before Enter.
        assert_eq!(
            decide_paste_insert_outcome(Some(false), Some(""), Some(""), "sent", true),
            InsertOutcome::Unverified
        );
        // Readable field never showed the text and Enter was skipped: a real
        // insertion failure, not an unverified send.
        assert_eq!(
            decide_paste_insert_outcome(Some(false), Some(""), Some(""), "sent", false),
            InsertOutcome::Failed
        );
        // Post-submit snapshot after Enter cleared the field.
        assert_eq!(
            decide_paste_insert_outcome(None, Some(""), Some(""), "sent", true),
            InsertOutcome::Unverified
        );
        // No submit: a missing text is a real failed insertion.
        assert_eq!(
            decide_paste_insert_outcome(None, Some(""), Some(""), "sent", false),
            InsertOutcome::Failed
        );
        assert_eq!(
            decide_paste_insert_outcome(None, Some(""), Some("prefix sent"), "sent", false),
            InsertOutcome::Confirmed
        );
    }

    #[test]
    fn punto_switcher_also_closes_the_terminal_and_fallback_typing_paths() {
        // #683: with Punto running the Windows paste path must not type
        // through SendInput anywhere: not in a terminal, not when the
        // clipboard holds an image and not when the clipboard is locked.
        let src = include_str!("paste.rs");
        let imp = src.find("pub fn paste_text(").expect("windows paste_text");
        let body = &src[imp..];
        let body = &body[..body.find("\n    }\n").expect("end of paste_text")];
        assert!(
            body.contains("if method != \"direct\" && terminal_direct && is_terminal && !punto {")
        );
        assert!(body.contains("if restore_clipboard && clipboard_has_non_text() && !punto {"));
        assert!(
            body.contains("if punto {"),
            "the failed-clipboard fallback still types under Punto"
        );
        let expected = src
            .find("pub(crate) fn expected_pasted_text(")
            .expect("expected text");
        let expected_body = &src[expected..expected + 900];
        assert!(expected_body.contains("let punto = punto_switcher_running();"));
        assert!(expected_body.contains("(terminal_direct && is_terminal && !punto)"));
    }

    #[test]
    fn expected_pasted_text_matches_typing_and_clipboard_paths() {
        assert_eq!(
            super::expected_pasted_text("line one\nline two", "direct", false, "notepad.exe"),
            "line one line two"
        );
        assert_eq!(
            super::expected_pasted_text("line one\nline two", "clipboard", true, "notepad.exe"),
            "line one\nline two"
        );
        assert_eq!(
            super::expected_pasted_text(
                "line one\nline two",
                "clipboard",
                true,
                "windowsterminal.exe"
            ),
            "line one line two"
        );
    }
}
