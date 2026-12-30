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
pub fn disk_free_bytes(path: &std::path::Path) -> Option<u64> {
    use std::ffi::CString;
    // statvfs needs an existing directory: walk up to the nearest ancestor
    // that exists so a not-yet-created download folder still reports its disk.
    let mut probe = path.to_path_buf();
    while !probe.exists() {
        if !probe.pop() {
            return None;
        }
    }
    let c = CString::new(probe.to_string_lossy().as_bytes()).ok()?;
    let mut vfs: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(c.as_ptr(), &mut vfs) };
    if rc == 0 {
        Some(vfs.f_bavail as u64 * vfs.f_frsize as u64)
    } else {
        None
    }
}

/// Absolute path of the system open handler; avoids resolving a same-named
/// binary from a user-writable directory in PATH.
#[cfg(not(windows))]
pub(crate) fn open_handler() -> std::path::PathBuf {
    #[cfg(target_os = "linux")]
    {
        let absolute = std::path::PathBuf::from("/usr/bin/xdg-open");
        if absolute.is_file() {
            return absolute;
        }
        std::path::PathBuf::from("xdg-open")
    }
    #[cfg(target_os = "macos")]
    {
        std::path::PathBuf::from("/usr/bin/open")
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        std::path::PathBuf::from("xdg-open")
    }
}

/// Absolute path of the Windows file manager, or `/usr/bin/open`/xdg-open on
/// Unix-like systems.
pub(crate) fn file_manager() -> std::path::PathBuf {
    #[cfg(windows)]
    {
        if let Some(root) = std::env::var_os("SystemRoot") {
            let candidate = std::path::PathBuf::from(root).join("explorer.exe");
            if candidate.is_file() {
                return candidate;
            }
        }
        std::path::PathBuf::from("explorer.exe")
    }
    #[cfg(not(windows))]
    {
        open_handler()
    }
}

/// Open a folder or file with the platform's default handler.
pub fn open_path(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        std::process::Command::new(file_manager())
            .arg(path)
            .spawn()
            .map(|_| ())
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new(open_handler())
            .arg(path)
            .spawn()
            .map(|_| ())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new(open_handler())
            .arg(path)
            .spawn()
            .map(|_| ())
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = path;
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "opening folders is not supported on this platform",
        ))
    }
}

/// Reveal a file in the platform file manager: selected in Explorer, selected
/// in Finder, or its folder opened on Linux.
pub fn reveal_path(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        // Explorer wants the plain drive path, not the \\?\ prefix that
        // canonicalize produces.
        let display = path
            .display()
            .to_string()
            .strip_prefix(r"\\?\")
            .map(str::to_string)
            .unwrap_or_else(|| path.display().to_string());
        std::process::Command::new(file_manager())
            .arg(format!("/select,{display}"))
            .spawn()
            .map(|_| ())
    }
    #[cfg(target_os = "linux")]
    {
        let dir = path
            .parent()
            .map(|dir| dir.to_path_buf())
            .unwrap_or_else(|| path.to_path_buf());
        std::process::Command::new(open_handler())
            .arg(dir)
            .spawn()
            .map(|_| ())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new(open_handler())
            .arg("-R")
            .arg(path)
            .spawn()
            .map(|_| ())
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = path;
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "revealing files is not supported on this platform",
        ))
    }
}

pub fn logs_dir() -> PathBuf {
    voicedeck_dir()
        .map(|p| p.join("logs"))
        .unwrap_or_else(|| PathBuf::from("logs"))
}

#[cfg(test)]
mod disk_tests {
    use super::disk_free_bytes;

    #[test]
    fn free_space_is_reported_for_an_existing_folder() {
        let free = disk_free_bytes(&std::env::temp_dir());
        assert!(free.is_some_and(|bytes| bytes > 0), "free={free:?}");
    }

    #[cfg(not(windows))]
    #[test]
    fn free_space_walks_up_to_an_existing_ancestor() {
        let missing = std::env::temp_dir()
            .join("vd-not-created-yet")
            .join("nested");
        let free = disk_free_bytes(&missing);
        assert!(free.is_some_and(|bytes| bytes > 0), "free={free:?}");
    }
}
