//! Cross-platform locations for mutable application data.
//!
//! Windows keeps the historical `%LOCALAPPDATA%\VoiceDeck` layout. Linux uses
//! the XDG data home and macOS the Application Support directory, so runtime
//! packages, logs, and the Silero VAD model resolve to the same place on every
//! desktop.

use std::path::PathBuf;

/// Create a directory with owner-only permissions on Unix.
pub fn ensure_private_dir(path: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Restrict an existing file to the owner on Unix; no-op elsewhere.
pub fn restrict_file(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

/// Base directory for application data, before the VoiceDeck folder name.
pub fn platform_data_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
            let p = PathBuf::from(xdg);
            if p.is_absolute() {
                return Some(p);
            }
        }
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share"))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join("Library").join("Application Support"))
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

/// Tauri's app-data root (`.../com.goodandready.voicedeck`). On Windows this
/// is roaming `%APPDATA%`, matching `AppHandle::path().app_data_dir()`.
pub fn app_data_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("LOCALAPPDATA"))
        .map(PathBuf::from);
    #[cfg(target_os = "linux")]
    let base = platform_data_dir();
    #[cfg(target_os = "macos")]
    let base = platform_data_dir();
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    let base = None;
    base.map(|p| p.join("com.goodandready.voicedeck"))
}

/// VoiceDeck data root (`.../VoiceDeck`).
pub fn voicedeck_dir() -> Option<PathBuf> {
    platform_data_dir().map(|p| p.join("VoiceDeck"))
}

/// Downloadable runtime components (models, VAD, MT worker and models).
pub fn runtime_dir() -> Option<PathBuf> {
    voicedeck_dir().map(|p| p.join("runtime"))
}

/// Application logs. Falls back to a relative directory only when the OS
/// provides no data home at all.
/// Free disk space in bytes for the drive holding `path` (#383).
#[cfg(windows)]
pub fn disk_free_bytes(path: &std::path::Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let root = std::path::Path::new(path)
        .ancestors()
        .last()
        .unwrap_or(path)
        .to_path_buf();
    let wide: Vec<u16> = root
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut free = 0u64;
    let ok = unsafe {
        windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            windows::core::PCWSTR(wide.as_ptr()),
            Some(&mut free),
            None,
            None,
        )
    };
    ok.is_ok().then_some(free)
}

#[cfg(not(windows))]
pub fn disk_free_bytes(_path: &std::path::Path) -> Option<u64> {
    // libc::statvfs requires the directory to exist; return None on
    // platforms where we cannot query it and rely on the write error.
    None
}

pub fn logs_dir() -> PathBuf {
    voicedeck_dir()
        .map(|p| p.join("logs"))
        .unwrap_or_else(|| PathBuf::from("logs"))
}
