//! Sidecar transcript files (#399): `lecture.mp4` -> `lecture.txt` next to the
//! source, with collision handling and a read-only folder that warns instead
//! of failing the job.

use std::path::{Path, PathBuf};

/// `lecture.mp4` -> `lecture.txt`; a file without an extension keeps its stem.
pub(crate) fn sidecar_name(original_filename: &str) -> String {
    let stem = Path::new(original_filename)
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_else(|| original_filename.to_string());
    let stem = stem.trim();
    if stem.is_empty() {
        return "transcript.txt".to_string();
    }
    format!("{stem}.txt")
}

/// The first free `stem.txt` / `stem (1).txt` / … name in `dir`. An existing
/// transcript is never silently overwritten: after a thousand taken names the
/// write is refused instead of reusing the last candidate.
fn unique_sidecar_path(dir: &Path, original_filename: &str) -> Result<PathBuf, String> {
    let base = sidecar_name(original_filename);
    let stem = base
        .strip_suffix(".txt")
        .map(str::to_string)
        .unwrap_or(base.clone());
    for run in 0..=1000u32 {
        let candidate = if run == 0 {
            dir.join(&base)
        } else {
            dir.join(format!("{stem} ({run}).txt"))
        };
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err("too many existing transcripts next to the source".to_string())
}

/// Write the transcript next to the source file. Returns the written path.
pub(crate) fn write_sidecar(
    dir: Option<&Path>,
    original_filename: &str,
    text: &str,
) -> Result<PathBuf, String> {
    let Some(dir) = dir else {
        return Err("no source folder".to_string());
    };
    // write_atomic creates missing parents; a transcript must never quietly
    // resurrect a folder the user moved or deleted, so the dir is required.
    if !dir.is_dir() {
        return Err(format!("source folder is gone: {}", dir.display()));
    }
    let target = unique_sidecar_path(dir, original_filename)?;
    crate::atomic_file::write_atomic(&target, text.as_bytes())?;
    crate::atomic_file::sync_dir(dir);
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidecar_name_uses_the_stem() {
        assert_eq!(sidecar_name("lecture.mp4"), "lecture.txt");
        assert_eq!(sidecar_name("lecture"), "lecture.txt");
        assert_eq!(sidecar_name("a.b.c.wav"), "a.b.c.txt");
        assert_eq!(sidecar_name(""), "transcript.txt");
    }

    #[test]
    fn collisions_get_numbered_names() {
        let root = std::env::temp_dir().join(format!("vd-txt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("dir");
        std::fs::write(root.join("lecture.txt"), b"first").expect("seed");
        let first = write_sidecar(Some(&root), "lecture.mp4", "second").expect("write");
        assert_eq!(first, root.join("lecture (1).txt"));
        let text = std::fs::read_to_string(&first).expect("text");
        assert_eq!(text, "second");
        assert_eq!(
            std::fs::read_to_string(root.join("lecture.txt")).expect("keep"),
            "first"
        );
        let second = write_sidecar(Some(&root), "lecture.mp4", "third").expect("write");
        assert_eq!(second, root.join("lecture (2).txt"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_folder_is_an_error_not_a_panic() {
        let missing = std::env::temp_dir().join(format!("vd-txt-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&missing);
        assert!(write_sidecar(Some(&missing), "lecture.mp4", "text").is_err());
    }
}
