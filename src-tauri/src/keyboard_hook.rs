//! Hold-Space mute for dictation: a low-level keyboard hook swallows Space
//! while a capture session is active and silences the input until release.
//! All work happens on a worker thread; the hook itself only reads atomics.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};

use crate::side_hotkey::{PressedMods, SideCombo};

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CAPITAL, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, SetWindowsHookExW, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL,
    WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

const VK_SPACE: u32 = 0x20;
const LLKHF_INJECTED: u32 = 0x10;

static APP: OnceLock<tauri::AppHandle> = OnceLock::new();
static SPACE_HELD: AtomicBool = AtomicBool::new(false);
static CAPS_HELD: AtomicBool = AtomicBool::new(false);
/// Bare Caps Lock as the dictation key is handled by this hook so its normal
/// case-toggle side effect can be suppressed while the app runs (#574).
static CAPS_DICTATION: AtomicBool = AtomicBool::new(false);
/// When the dictation hotkey is a bare Space, hold-Space mute is
/// disabled: the two gestures are the same key and cannot coexist.
static TRANSCRIBE_IS_SPACE: AtomicBool = AtomicBool::new(false);
static MUTE_TX: OnceLock<mpsc::Sender<bool>> = OnceLock::new();
/// Side-specific shortcuts (#476) matched on the main key down/up.
static SIDE_BINDINGS: OnceLock<Mutex<Vec<(String, SideCombo)>>> = OnceLock::new();
static SIDE_ACTIVE: OnceLock<Mutex<Option<(String, u32)>>> = OnceLock::new();

/// Replace the side-specific shortcut bindings (called when hotkeys re-register).
pub fn set_side_hotkeys(bindings: Vec<(String, SideCombo)>) {
    let slot = SIDE_BINDINGS.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(mut list) = slot.lock() {
        *list = bindings;
    }
    if let Some(active) = SIDE_ACTIVE.get() {
        if let Ok(mut active) = active.lock() {
            *active = None;
        }
    }
}

fn key_down(vk: i32) -> bool {
    unsafe { GetAsyncKeyState(vk) as u16 & 0x8000 != 0 }
}

fn pressed_mods() -> PressedMods {
    PressedMods {
        ctrl_left: key_down(0xA2),
        ctrl_right: key_down(0xA3),
        shift_left: key_down(0xA0),
        shift_right: key_down(0xA1),
        alt_left: key_down(0xA4),
        alt_right: key_down(0xA5),
        super_down: key_down(0x5B) || key_down(0x5C),
    }
}

fn handle_side_hotkey(vk: u32, pressed: bool) {
    // A hotkey being captured in Studio must reach the capture handler.
    if crate::hotkey_manager::capture_suspended() {
        return;
    }
    let Some(bindings) = SIDE_BINDINGS.get() else {
        return;
    };
    let active_cell = SIDE_ACTIVE.get_or_init(|| Mutex::new(None));
    if pressed {
        let mods = pressed_mods();
        let matched = {
            let Ok(list) = bindings.lock() else {
                return;
            };
            list.iter()
                .find(|(_, combo)| combo.matches_vk(vk, &mods))
                .map(|(role, _)| role.clone())
        };
        let Some(role) = matched else {
            return;
        };
        let mut started = false;
        if let Ok(mut active) = active_cell.lock() {
            let already = matches!(&*active, Some((current, current_vk)) if current == &role && *current_vk == vk);
            if !already {
                *active = Some((role.clone(), vk));
                started = true;
            }
        }
        if started {
            if let Some(app) = APP.get() {
                crate::hotkey_manager::dispatch_side_hotkey(app, &role, true);
            }
        }
    } else {
        let released = active_cell.lock().ok().and_then(|mut active| {
            if matches!(&*active, Some((_, current_vk)) if *current_vk == vk) {
                active.take()
            } else {
                None
            }
        });
        if let Some((role, _)) = released {
            if let Some(app) = APP.get() {
                crate::hotkey_manager::dispatch_side_hotkey(app, &role, false);
            }
        }
    }
}

fn request_mute(muted: bool) {
    if let Some(tx) = MUTE_TX.get() {
        let _ = tx.send(muted);
    }
}

fn modifier_held() -> bool {
    unsafe {
        GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000 != 0
            || GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000 != 0
            || GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000 != 0
            || GetAsyncKeyState(VK_LWIN.0 as i32) as u16 & 0x8000 != 0
            || GetAsyncKeyState(VK_RWIN.0 as i32) as u16 & 0x8000 != 0
    }
}

/// Whether a Caps Lock key event belongs to the dictation hook: only the
/// configured bare dictation key, never injected events, during capture
/// rebinding, or with another modifier held.
fn caps_lock_handled(
    vk: u32,
    injected: bool,
    modifiers: bool,
    capture_suspended: bool,
    caps_enabled: bool,
) -> bool {
    vk == VK_CAPITAL.0 as u32 && caps_enabled && !injected && !modifiers && !capture_suspended
}

fn handle_caps_dictation(pressed: bool) {
    if let Some(app) = APP.get() {
        crate::hotkey_manager::dispatch_side_hotkey(app, "transcribe", pressed);
    }
}

unsafe extern "system" fn key_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let info = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let injected = info.flags.0 & LLKHF_INJECTED != 0;
        if info.vkCode == VK_CAPITAL.0 as u32 && CAPS_DICTATION.load(Ordering::Relaxed) && !injected
        {
            let pressed = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let released = matches!(wparam.0 as u32, WM_KEYUP | WM_SYSKEYUP);
            // Always finish a press that we swallowed, even if modifiers were
            // pressed meanwhile, so the hold/toggle state machine cannot stick.
            if released && CAPS_HELD.swap(false, Ordering::SeqCst) {
                if !crate::hotkey_manager::capture_suspended() {
                    handle_caps_dictation(false);
                }
                return LRESULT(1);
            }
            if pressed
                && caps_lock_handled(
                    info.vkCode,
                    injected,
                    modifier_held(),
                    crate::hotkey_manager::capture_suspended(),
                    CAPS_DICTATION.load(Ordering::Relaxed),
                )
            {
                if !CAPS_HELD.swap(true, Ordering::SeqCst) {
                    handle_caps_dictation(true);
                }
                return LRESULT(1);
            }
        }
        if info.vkCode == VK_SPACE
            && info.flags.0 & LLKHF_INJECTED == 0
            && !TRANSCRIBE_IS_SPACE.load(Ordering::Relaxed)
        {
            let pressed = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let released = matches!(wparam.0 as u32, WM_KEYUP | WM_SYSKEYUP);
            // A held Space is always released by us, even when the session
            // ended between the keydown and this keyup: otherwise a stray
            // space lands in the focused app.
            if released && SPACE_HELD.swap(false, Ordering::SeqCst) {
                request_mute(false);
                return LRESULT(1);
            }
            if pressed
                && crate::audio_manager::capture_active()
                && crate::audio_manager::HOLD_SPACE_MUTE.load(Ordering::Relaxed)
                // Modifier combos (Ctrl+Space push-to-talk, shortcuts) are
                // the dictation hotkey itself: they must reach it untouched.
                && !modifier_held()
            {
                if !SPACE_HELD.swap(true, Ordering::SeqCst) {
                    request_mute(true);
                }
                // Auto-repeat is swallowed as well.
                return LRESULT(1);
            }
        }
        if info.flags.0 & LLKHF_INJECTED == 0
            && matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN)
        {
            handle_side_hotkey(info.vkCode, true);
        } else if info.flags.0 & LLKHF_INJECTED == 0
            && matches!(wparam.0 as u32, WM_KEYUP | WM_SYSKEYUP)
        {
            handle_side_hotkey(info.vkCode, false);
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// Install the hook once on a dedicated thread with its own message pump.
pub fn set_transcribe_is_space(v: bool) {
    TRANSCRIBE_IS_SPACE.store(v, Ordering::Relaxed);
}

pub fn set_capslock_dictation(v: bool) {
    CAPS_DICTATION.store(v, Ordering::Relaxed);
    CAPS_HELD.store(false, Ordering::SeqCst);
}

pub fn install(app: tauri::AppHandle) {
    if APP.set(app).is_err() {
        return;
    }
    // Mirror the saved preference before the first key can arrive.
    if let Some(app) = APP.get() {
        let enabled = crate::settings::load(app).hold_space_mute.unwrap_or(true);
        crate::audio_manager::HOLD_SPACE_MUTE.store(enabled, Ordering::Relaxed);
    }
    let (tx, rx) = mpsc::channel::<bool>();
    if MUTE_TX.set(tx).is_err() {
        return;
    }
    std::thread::spawn(move || {
        for muted in rx {
            if let Some(app) = APP.get() {
                crate::audio_manager::set_capture_muted(app, muted);
            }
        }
    });
    std::thread::spawn(|| unsafe {
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_proc), None, 0);
        match hook {
            Ok(_) => log::info!("keyboard hook installed (hold-Space mute)"),
            Err(e) => {
                log::warn!("keyboard hook install failed: {e}");
                return;
            }
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {}
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_hook_only_handles_the_configured_solo_key() {
        let caps = VK_CAPITAL.0 as u32;
        assert!(caps_lock_handled(caps, false, false, false, true));
        assert!(!caps_lock_handled(caps, true, false, false, true)); // injected
        assert!(!caps_lock_handled(caps, false, true, false, true)); // Ctrl/Alt
        assert!(!caps_lock_handled(caps, false, false, true, true)); // capture UI
        assert!(!caps_lock_handled(caps, false, false, false, false)); // not configured
        assert!(!caps_lock_handled(0x20, false, false, false, true)); // Space
    }
}
