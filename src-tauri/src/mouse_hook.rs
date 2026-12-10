//! Global mouse-button hotkeys (#42): a low-level mouse hook maps X1/X2 or
//! the middle button to the same press/release state machine as the keyboard
//! shortcut.

use std::sync::OnceLock;

use tauri::Manager;
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, SetWindowsHookExW, MSG, MSLLHOOKSTRUCT, WH_MOUSE_LL,
    WM_MBUTTONDOWN, WM_MBUTTONUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
};

static APP: OnceLock<tauri::AppHandle> = OnceLock::new();

fn configured_button() -> Option<&'static str> {
    let app = APP.get()?;
    let hm = app.state::<crate::hotkey_manager::HotkeyManager>();
    let code = hm.mouse_button.load(std::sync::atomic::Ordering::Relaxed);
    crate::hotkey_manager::mouse_button_name(code)
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let (button, pressed) = match wparam.0 as u32 {
            WM_XBUTTONDOWN => {
                let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
                let x = ((info.mouseData >> 16) & 0xFFFF) as u16;
                (if x == 1 { "x1" } else { "x2" }, true)
            }
            WM_XBUTTONUP => {
                let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
                let x = ((info.mouseData >> 16) & 0xFFFF) as u16;
                (if x == 1 { "x1" } else { "x2" }, false)
            }
            WM_MBUTTONDOWN => ("middle", true),
            WM_MBUTTONUP => ("middle", false),
            _ => return CallNextHookEx(None, code, wparam, lparam),
        };
        if configured_button() == Some(button) {
            if let Some(app) = APP.get() {
                // handle_button only enqueues; keep the low-level hook fast.
                crate::hotkey_manager::handle_button(app, pressed);
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// Install the hook once on a dedicated thread with its own message pump.
pub fn install(app: tauri::AppHandle) {
    if APP.set(app).is_err() {
        return;
    }
    std::thread::spawn(|| unsafe {
        let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), None, 0);
        match hook {
            Ok(_) => log::info!("mouse hook installed"),
            Err(e) => {
                log::warn!("mouse hook install failed: {e}");
                return;
            }
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {}
    });
}
