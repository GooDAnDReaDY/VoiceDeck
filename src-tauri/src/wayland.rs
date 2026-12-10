//! Wayland-specific defaults.
//!
//! Tauri/GTK can create the transient island on Wayland, but compositors
//! differ in focus and layer-shell behaviour. Keep the island opt-in there
//! (`VOICEDECK_WAYLAND_ISLAND=1`) and rely on the tray/Studio otherwise.

#[cfg(target_os = "linux")]
pub(crate) fn is_wayland() -> bool {
    std::env::var("XDG_SESSION_TYPE")
        .map(|v| v.eq_ignore_ascii_case("wayland"))
        .unwrap_or(false)
        || std::env::var_os("WAYLAND_DISPLAY").is_some()
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn is_wayland() -> bool {
    false
}

/// Whether the floating recording island should be shown for this session.
pub(crate) fn island_enabled() -> bool {
    if !is_wayland() {
        return true;
    }
    std::env::var("VOICEDECK_WAYLAND_ISLAND")
        .map(|v| v == "1")
        .unwrap_or(false)
}
