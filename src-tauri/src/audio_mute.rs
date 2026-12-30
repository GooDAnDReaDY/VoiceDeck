//! Output helpers used while recording from the microphone: mute (#136)
//! and volume ducking. Both capture the previous state and restore it.

#[cfg(windows)]
pub fn set_mute(mute: bool) -> Option<bool> {
    use windows::Win32::Foundation::S_OK;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };
    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let result = (|| {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
            let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
            let previous = volume.GetMute().ok()?.as_bool();
            volume.SetMute(mute, std::ptr::null()).ok()?;
            Some(previous)
        })();
        if hr == S_OK {
            CoUninitialize();
        }
        result
    }
}

#[cfg(windows)]
pub fn get_volume() -> Option<f32> {
    use windows::Win32::Foundation::S_OK;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };
    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let result = (|| {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
            let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
            volume.GetMasterVolumeLevelScalar().ok()
        })();
        if hr == S_OK {
            CoUninitialize();
        }
        result
    }
}

#[cfg(windows)]
pub fn set_volume(level: f32) -> Option<f32> {
    use windows::Win32::Foundation::S_OK;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };
    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let result = (|| {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
            let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
            let previous = volume.GetMasterVolumeLevelScalar().ok()?;
            volume
                .SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null())
                .ok()?;
            Some(previous)
        })();
        if hr == S_OK {
            CoUninitialize();
        }
        result
    }
}

#[cfg(target_os = "linux")]
pub fn get_volume() -> Option<f32> {
    let out = std::process::Command::new("pactl")
        .args(["get-sink-volume", "@DEFAULT_SINK@"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let pct = text.split('%').next()?.rsplit([' ', '\t']).next()?;
    pct.parse::<f32>().ok().map(|v| v / 100.0)
}

#[cfg(target_os = "linux")]
pub fn set_volume(level: f32) -> Option<f32> {
    let prev = get_volume()?;
    let pct = (level * 100.0) as u32;
    std::process::Command::new("pactl")
        .args(["set-sink-volume", "@DEFAULT_SINK@", &format!("{pct}%")])
        .output()
        .ok()?;
    Some(prev)
}

#[cfg(target_os = "macos")]
pub fn get_volume() -> Option<f32> {
    crate::macos::output_volume()
}

#[cfg(target_os = "macos")]
pub fn set_volume(level: f32) -> Option<f32> {
    let previous = crate::macos::output_volume()?;
    if crate::macos::set_output_volume(level) {
        Some(previous)
    } else {
        None
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn get_volume() -> Option<f32> {
    None
}
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn set_volume(_level: f32) -> Option<f32> {
    None
}

#[cfg(target_os = "linux")]
pub fn set_mute(mute: bool) -> Option<bool> {
    let status = std::process::Command::new("pactl")
        .args(["get-sink-mute", "@DEFAULT_SINK@"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&status.stdout).to_ascii_lowercase();
    let previous = if text.contains("yes") {
        true
    } else if text.contains("no") {
        false
    } else {
        return None;
    };
    let arg = if mute { "1" } else { "0" };
    let ok = std::process::Command::new("pactl")
        .args(["set-sink-mute", "@DEFAULT_SINK@", arg])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    ok.then_some(previous)
}

#[cfg(target_os = "macos")]
pub fn set_mute(mute: bool) -> Option<bool> {
    let previous = crate::macos::output_mute()?;
    if crate::macos::set_output_mute(mute) {
        Some(previous)
    } else {
        None
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn set_mute(_mute: bool) -> Option<bool> {
    None
}

/// Restore the mute state captured at session start. Safe to call when no
/// session muted the output; also used on quit so a mid-recording exit does
/// not leave the system muted (#136).
/// Persist the pre-session mute state so a crash cannot leave the system
/// sink muted (audit 0.1.112).
pub(crate) fn persist_previous(previous: bool) {
    let Some(dir) = crate::paths::app_data_dir() else {
        return;
    };
    let path = dir.join("audio-muted.json");
    let json = format!("{{\"previous\":{previous}}}");
    let _ = crate::atomic_file::write_atomic(&path, json.as_bytes());
    crate::paths::restrict_file(&path);
}

fn clear_marker() {
    if let Some(dir) = crate::paths::app_data_dir() {
        let _ = std::fs::remove_file(dir.join("audio-muted.json"));
    }
}

/// Restore the sink if a previous run muted it and never got to restore
/// (crash/kill). Runs once at startup.
pub(crate) fn reconcile_on_startup() {
    let Some(dir) = crate::paths::app_data_dir() else {
        return;
    };
    let path = dir.join("audio-muted.json");
    if !path.exists() {
        return;
    }
    let previous = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("previous").and_then(|x| x.as_bool()))
        .unwrap_or(false);
    let _ = set_mute(previous);
    log::info!("audio output mute reconciled after an unclean exit");
    let _ = std::fs::remove_file(&path);
}

pub(crate) fn restore(app: &tauri::AppHandle) {
    use tauri::Manager;
    let shared = {
        let am = app.state::<crate::audio_manager::AudioManager>();
        std::sync::Arc::clone(&am.inner)
    };
    let Ok(mut inner) = shared.lock() else {
        return;
    };
    if let Some(previous) = inner.muted.take() {
        let _ = set_mute(previous);
        clear_marker();
        log::info!("audio output mute restored");
    }
    if let Some(previous) = inner.duck_prev.take() {
        let _ = set_volume(previous);
        clear_volume_marker();
        log::info!("audio output volume restored");
    }
}

/// Persist the pre-duck volume so a crash cannot leave the system sink
/// turned down (mirrors the mute marker).
pub(crate) fn persist_previous_volume(previous: f32) {
    let Some(dir) = crate::paths::app_data_dir() else {
        return;
    };
    let path = dir.join("audio-volume.json");
    let json = format!("{{\"previous\":{previous}}}");
    let _ = crate::atomic_file::write_atomic(&path, json.as_bytes());
    crate::paths::restrict_file(&path);
}

fn clear_volume_marker() {
    if let Some(dir) = crate::paths::app_data_dir() {
        let _ = std::fs::remove_file(dir.join("audio-volume.json"));
    }
}

/// Restore the sink volume if a previous run ducked it and never got to
/// restore (crash/kill). Runs once at startup.
pub(crate) fn reconcile_volume_on_startup() {
    let Some(dir) = crate::paths::app_data_dir() else {
        return;
    };
    let path = dir.join("audio-volume.json");
    if !path.exists() {
        return;
    }
    let previous = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("previous").and_then(|x| x.as_f64()))
        .filter(|v| v.is_finite() && (0.0..=1.0).contains(v));
    // A malformed marker falls back to full volume rather than leaving the
    // sink at the ducked level.
    let _ = set_volume(previous.unwrap_or(1.0) as f32);
    log::info!("audio output volume reconciled after an unclean exit");
    let _ = std::fs::remove_file(&path);
}

#[cfg(test)]
mod tests {
    #[test]
    fn volume_marker_round_trips() {
        for previous in [0.0f32, 0.25, 0.8, 1.0] {
            let json = format!("{{\"previous\":{previous}}}");
            let value: serde_json::Value = serde_json::from_str(&json).expect("valid json");
            let parsed = value.get("previous").and_then(|v| v.as_f64()).unwrap();
            assert!((parsed - f64::from(previous)).abs() < 1e-6);
        }
    }
}
