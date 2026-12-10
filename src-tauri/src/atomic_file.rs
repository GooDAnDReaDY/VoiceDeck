//! Crash-safe replacement for small state files. The temporary name is unique
//! to this process and attempt (`create_new`), so a leftover file from an
//! interrupted save can never be truncated or reused.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;

fn create_temp(parent: &Path, stem: &str) -> Result<(PathBuf, File), String> {
    let pid = std::process::id();
    for attempt in 0..64u32 {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let name = format!(".{stem}.{pid}.{nanos}.{attempt}.tmp");
        let path = parent.join(name);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        match options.open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("create temp file: {e}")),
        }
    }
    Err("could not allocate a unique temp file".into())
}

/// Write `contents` to `path` through a synced unique temp file and rename it
/// into place. The destination is either the old complete file or the new
/// complete file, never a truncated mixture.
pub fn write_atomic(path: &Path, contents: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "target path has no parent directory".to_string())?;
    std::fs::create_dir_all(parent).map_err(|e| format!("create target dir: {e}"))?;
    let stem = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "state".into());
    let (tmp, mut file) = create_temp(parent, &stem)?;
    if let Err(e) = file.write_all(contents).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("write temp file: {e}"));
    }
    drop(file);
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("replace target file: {e}"));
    }
    sync_dir(parent);
    Ok(())
}

/// Best-effort directory sync so the rename itself is durable after a power
/// loss. Windows has no directory fsync; the file sync above still applies.
#[cfg(unix)]
pub fn sync_dir(dir: &Path) {
    if let Ok(file) = File::open(dir) {
        let _ = file.sync_all();
    }
}

#[cfg(not(unix))]
pub fn sync_dir(_dir: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("voicedeck-atomic-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("test dir");
        dir
    }

    #[test]
    fn replaces_content_and_ignores_a_stale_fixed_temp_name() {
        let dir = test_dir("replace");
        let path = dir.join("history.jsonl");
        let stale = path.with_extension("jsonl.tmp");
        std::fs::write(&stale, b"sentinel").expect("stale temp");

        write_atomic(&path, b"first").expect("first write");
        write_atomic(&path, b"second").expect("second write");

        assert_eq!(std::fs::read(&path).unwrap(), b"second");
        assert_eq!(std::fs::read(&stale).unwrap(), b"sentinel");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_write_keeps_the_previous_file() {
        let dir = test_dir("failure");
        let path = dir.join("settings.json");
        write_atomic(&path, b"old").expect("initial");

        // A directory in place of the temp target cannot be renamed over the
        // destination; simulate failure by asking for a path under a file.
        let blocked = path.join("child");
        assert!(write_atomic(&blocked, b"new").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
