from pathlib import Path

root = Path("/mnt/external/Project/DONE/voicedeck/.worktrees/release-029/src-tauri")


def patch(path, pairs):
    p = root / path
    s = p.read_text(encoding="utf-8")
    for old, new in pairs:
        assert s.count(old) == 1, (path, old[:70], s.count(old))
        s = s.replace(old, new)
    p.write_text(s, encoding="utf-8")


# --- decoder: optional filler retention -------------------------------------
patch(
    "crates/cleanup-core/src/decoder.rs",
    [
        (
            """pub fn cleanup_from_labels(raw_text: &str, labels: &[Label]) -> Result<String, String> {""",
            """pub fn cleanup_from_labels(raw_text: &str, labels: &[Label]) -> Result<String, String> {
    cleanup_from_labels_with(raw_text, labels, false)
}

/// Same as [`cleanup_from_labels`], but a caller can keep the filler words:
/// the user asked for punctuation without stripping "uh" and "you know".
pub fn cleanup_from_labels_with(
    raw_text: &str,
    labels: &[Label],
    keep_fillers: bool,
) -> Result<String, String> {""",
        ),
        (
            """        let mut delete = label.delete.as_str();
        if delete != "KEEP" && !unit.protected {""",
            """        let mut delete = label.delete.as_str();
        if keep_fillers && matches!(delete, "FILLER_VOCAL" | "FILLER_DISCOURSE") {
            delete = "KEEP";
        }
        if delete != "KEEP" && !unit.protected {""",
        ),
    ],
)

# --- runtime: pass the flag through ----------------------------------------
patch(
    "crates/cleanup-core/src/onnx.rs",
    [
        (
            """    pub fn cleanup(&mut self, raw_text: &str) -> Result<String, String> {
        let labels = self.predict_labels(raw_text)?;
        if labels.is_empty() {
            return Ok(raw_text.trim().to_string());
        }
        cleanup_from_labels(raw_text, &labels)
    }""",
            """    pub fn cleanup(&mut self, raw_text: &str) -> Result<String, String> {
        self.cleanup_with(raw_text, false)
    }

    /// Clean text, optionally keeping the filler words the model would drop.
    pub fn cleanup_with(&mut self, raw_text: &str, keep_fillers: bool) -> Result<String, String> {
        let labels = self.predict_labels(raw_text)?;
        if labels.is_empty() {
            return Ok(raw_text.trim().to_string());
        }
        cleanup_from_labels_with(raw_text, &labels, keep_fillers)
    }""",
        ),
        (
            """        cleanup_from_labels(raw_text, &labels)""",
            """        cleanup_from_labels(raw_text, &labels)""",
        ),
    ],
)
print("core patched")
