//! Safe wrappers around the Objective-C helpers in `macos_platform.m`.
//! macOS only; the module is compiled under `#[cfg(target_os = "macos")]`.
#![cfg(target_os = "macos")]

use std::ffi::{c_char, c_int, c_long, c_void, CStr, CString};

extern "C" {
    fn vd_free(ptr: *mut c_void);
    fn vd_pasteboard_change_count() -> c_long;
    fn vd_pasteboard_read_text() -> *mut c_char;
    fn vd_pasteboard_write_text(text: *const c_char) -> bool;
    fn vd_pasteboard_write_text_transient(text: *const c_char) -> bool;
    fn vd_pasteboard_clear() -> bool;
    fn vd_pasteboard_restore_if_matches(expected: *const c_char, previous: *const c_char) -> bool;
    fn vd_pasteboard_snapshot_save() -> *mut c_void;
    fn vd_pasteboard_snapshot_free(snapshot: *mut c_void);
    fn vd_pasteboard_restore_snapshot_if_matches(
        expected: *const c_char,
        snapshot: *mut c_void,
    ) -> bool;
    fn vd_send_key(keycode: u16, flags: u32);
    fn vd_type_unicode(units: *const u16, length: usize) -> bool;
    fn vd_fn_tap_start(callback: extern "C" fn(c_int)) -> bool;
    fn vd_fn_tap_stop();
    fn vd_accessibility_trusted(prompt: bool) -> bool;
    fn vd_listen_event_access(prompt: bool) -> bool;
    fn vd_secure_event_input() -> bool;
    fn vd_microphone_status() -> c_int;
    fn vd_request_microphone() -> bool;
    fn vd_open_accessibility_settings();
    fn vd_open_microphone_settings();
    fn vd_open_input_monitoring_settings();
    fn vd_frontmost_pid() -> c_int;
    fn vd_frontmost_exe_path() -> *mut c_char;
    fn vd_frontmost_bundle_id() -> *mut c_char;
    fn vd_frontmost_name() -> *mut c_char;
    fn vd_exe_path_for_pid(pid: c_int) -> *mut c_char;
    fn vd_window_title(pid: c_int) -> *mut c_char;
    fn vd_focused_text_for_pid(pid: c_int) -> *mut c_char;
    fn vd_beep();
    fn vd_output_get_mute(muted: *mut bool) -> bool;
    fn vd_output_set_mute(muted: bool) -> bool;
    fn vd_output_get_volume(volume: *mut f32) -> bool;
    fn vd_output_set_volume(volume: f32) -> bool;
    fn vd_media_remote_send(command: c_int) -> bool;
    fn vd_media_remote_playing() -> c_int;
    fn vd_media_remote_available() -> bool;
    fn vd_system_audio_available() -> bool;
}

/// macOS virtual key codes used by paste/undo/submit.
pub(crate) const KEY_C: u16 = 0x08;
pub(crate) const KEY_V: u16 = 0x09;
pub(crate) const KEY_Z: u16 = 0x06;
pub(crate) const KEY_RETURN: u16 = 0x24;
pub(crate) const KEY_TAB: u16 = 0x30;
pub(crate) const KEY_ESCAPE: u16 = 0x35;

/// CGEventFlags modifier masks.
pub(crate) const FLAG_SHIFT: u32 = 1 << 17;
pub(crate) const FLAG_CONTROL: u32 = 1 << 18;
pub(crate) const FLAG_OPTION: u32 = 1 << 19;
pub(crate) const FLAG_COMMAND: u32 = 1 << 20;

fn take_string(ptr: *mut c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let text = unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned();
    unsafe { vd_free(ptr as *mut c_void) };
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

pub(crate) fn pasteboard_change_count() -> i64 {
    unsafe { vd_pasteboard_change_count() as i64 }
}

pub(crate) fn pasteboard_read_text() -> Option<String> {
    take_string(unsafe { vd_pasteboard_read_text() })
}

pub(crate) fn pasteboard_write_text(text: &str) -> bool {
    let Ok(value) = CString::new(text) else {
        return false;
    };
    unsafe { vd_pasteboard_write_text(value.as_ptr()) }
}

pub(crate) fn pasteboard_write_text_transient(text: &str) -> bool {
    let Ok(value) = CString::new(text) else {
        return false;
    };
    unsafe { vd_pasteboard_write_text_transient(value.as_ptr()) }
}

/// Opaque full NSPasteboard snapshot (all items and types).
pub(crate) struct PasteboardSnapshot(*mut c_void);

unsafe impl Send for PasteboardSnapshot {}

impl Drop for PasteboardSnapshot {
    fn drop(&mut self) {
        unsafe { vd_pasteboard_snapshot_free(self.0) };
    }
}

pub(crate) fn pasteboard_snapshot() -> Option<PasteboardSnapshot> {
    let ptr = unsafe { vd_pasteboard_snapshot_save() };
    if ptr.is_null() {
        None
    } else {
        Some(PasteboardSnapshot(ptr))
    }
}

/// Restore a full snapshot only when the current plain text still equals
/// `expected`; comparison and restore happen in one native call.
pub(crate) fn pasteboard_restore_snapshot_if_matches(
    expected: &str,
    snapshot: &PasteboardSnapshot,
) -> bool {
    let Ok(expected) = CString::new(expected) else {
        return false;
    };
    unsafe { vd_pasteboard_restore_snapshot_if_matches(expected.as_ptr(), snapshot.0) }
}

pub(crate) fn pasteboard_clear() -> bool {
    unsafe { vd_pasteboard_clear() }
}

/// Compare the pasteboard text and write `previous` in one native call.
pub(crate) fn pasteboard_restore_if_matches(expected: &str, previous: Option<&str>) -> bool {
    let Ok(expected) = CString::new(expected) else {
        return false;
    };
    let previous = match previous {
        Some(text) => match CString::new(text) {
            Ok(value) => Some(value),
            Err(_) => return false,
        },
        None => None,
    };
    unsafe {
        vd_pasteboard_restore_if_matches(
            expected.as_ptr(),
            previous
                .as_ref()
                .map_or(std::ptr::null(), |value| value.as_ptr()),
        )
    }
}

pub(crate) fn send_key(keycode: u16, flags: u32) {
    unsafe { vd_send_key(keycode, flags) }
}

/// Start the listen-only Fn/Globe flagsChanged tap. Returns false when Input
/// Monitoring is not granted or the tap could not be created.
pub(crate) fn start_fn_hotkey(callback: extern "C" fn(c_int)) -> bool {
    unsafe { vd_fn_tap_start(callback) }
}

pub(crate) fn stop_fn_hotkey() {
    unsafe { vd_fn_tap_stop() }
}

pub(crate) fn listen_event_access(prompt: bool) -> bool {
    unsafe { vd_listen_event_access(prompt) }
}

pub(crate) fn open_input_monitoring_settings() {
    unsafe { vd_open_input_monitoring_settings() }
}

/// Type text as UTF-16 code units without touching the clipboard.
pub(crate) fn type_unicode(text: &str) -> bool {
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.is_empty() {
        return true;
    }
    unsafe { vd_type_unicode(units.as_ptr(), units.len()) }
}

pub(crate) fn accessibility_trusted(prompt: bool) -> bool {
    unsafe { vd_accessibility_trusted(prompt) }
}

pub(crate) fn secure_event_input() -> bool {
    unsafe { vd_secure_event_input() }
}

/// 0 notDetermined, 1 restricted, 2 denied, 3 authorized.
pub(crate) fn microphone_status() -> i32 {
    unsafe { vd_microphone_status() as i32 }
}

pub(crate) fn request_microphone() -> bool {
    unsafe { vd_request_microphone() }
}

pub(crate) fn open_accessibility_settings() {
    unsafe { vd_open_accessibility_settings() }
}

pub(crate) fn open_microphone_settings() {
    unsafe { vd_open_microphone_settings() }
}

pub(crate) fn frontmost_pid() -> i32 {
    unsafe { vd_frontmost_pid() as i32 }
}

pub(crate) fn frontmost_exe_path() -> Option<String> {
    take_string(unsafe { vd_frontmost_exe_path() })
}

pub(crate) fn frontmost_bundle_id() -> Option<String> {
    take_string(unsafe { vd_frontmost_bundle_id() })
}

pub(crate) fn frontmost_name() -> Option<String> {
    take_string(unsafe { vd_frontmost_name() })
}

pub(crate) fn exe_path_for_pid(pid: i32) -> Option<String> {
    take_string(unsafe { vd_exe_path_for_pid(pid as c_int) })
}

pub(crate) fn window_title(pid: i32) -> Option<String> {
    take_string(unsafe { vd_window_title(pid as c_int) })
}

pub(crate) fn focused_text(pid: i32) -> Option<String> {
    take_string(unsafe { vd_focused_text_for_pid(pid as c_int) })
}

pub(crate) fn beep() {
    unsafe { vd_beep() }
}

pub(crate) fn output_mute() -> Option<bool> {
    let mut muted = false;
    if unsafe { vd_output_get_mute(&mut muted) } {
        Some(muted)
    } else {
        None
    }
}

pub(crate) fn set_output_mute(muted: bool) -> bool {
    unsafe { vd_output_set_mute(muted) }
}

pub(crate) fn output_volume() -> Option<f32> {
    let mut volume = 0.0f32;
    if unsafe { vd_output_get_volume(&mut volume) } {
        Some(volume)
    } else {
        None
    }
}

pub(crate) fn set_output_volume(volume: f32) -> bool {
    unsafe { vd_output_set_volume(volume) }
}

/// MediaRemote commands: 0 play, 1 pause, 2 toggle play/pause.
pub(crate) fn media_remote_send(command: i32) -> bool {
    unsafe { vd_media_remote_send(command as c_int) }
}

/// -1 unknown/unavailable, 0 paused, 1 playing.
pub(crate) fn media_remote_playing() -> i32 {
    unsafe { vd_media_remote_playing() as i32 }
}

/// True when the MediaRemote symbols are present on this macOS version.
pub(crate) fn media_remote_available() -> bool {
    unsafe { vd_media_remote_available() }
}

/// True on macOS 13+ where ScreenCaptureKit audio capture exists.
pub(crate) fn system_audio_available() -> bool {
    unsafe { vd_system_audio_available() }
}
