from pathlib import Path

p = Path("/mnt/external/Project/DONE/voicedeck/.worktrees/release-029/src-tauri/src/cleanup_engine.rs")
s = p.read_text(encoding="utf-8")


def sub(old, new):
    global s
    assert s.count(old) == 1, (old[:70], s.count(old))
    s = s.replace(old, new)


# Two models now ship: the Russian one and the English one.
sub(
    """const MANIFEST_JSON: &str = include_str!("../resources/cleanup/ru-v37/manifest.json");""",
    """const MANIFEST_JSON: &str = include_str!("../resources/cleanup/ru-v37/manifest.json");
/// English polish model: no Cyrillic in the text means this one runs.
const EN_MODEL_VERSION: &str = "en-v1";
const EN_MANIFEST_JSON: &str = include_str!("../resources/cleanup/en-v1/manifest.json");""",
)

# Per-prefix model lookup: the language decides which family is active.
sub(
    """pub(crate) fn model_dir() -> Option<PathBuf> {
    #[cfg(any(test, debug_assertions))]
    if let Some(path) = std::env::var_os("VOICEDECK_CLEANUP_MODEL_DIR") {
        let path = PathBuf::from(path);
        if !path.as_os_str().is_empty() && has_model_files(&path) {
            return Some(path);
        }
    }
    let mut best: Option<(u32, PathBuf)> = None;
    for root in model_roots() {""",
    """pub(crate) fn model_dir() -> Option<PathBuf> {
    model_dir_with_prefix("ru-v")
}

/// Newest installed version of one family ("ru-v" or "en-v").
fn model_dir_with_prefix(prefix: &str) -> Option<PathBuf> {
    #[cfg(any(test, debug_assertions))]
    if let Some(path) = std::env::var_os("VOICEDECK_CLEANUP_MODEL_DIR") {
        let path = PathBuf::from(path);
        if !path.as_os_str().is_empty() && has_model_files(&path) {
            return Some(path);
        }
    }
    let mut best: Option<(u32, PathBuf)> = None;
    for root in model_roots() {""",
)

sub(
    """            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.contains("-staging-") {""",
    """            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !name.starts_with(prefix) {
                continue;
            }
            if name.contains("-staging-") {""",
)

p.write_text(s, encoding="utf-8")
print("patched")
