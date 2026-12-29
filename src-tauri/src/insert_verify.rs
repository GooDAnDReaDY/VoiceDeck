//! Idempotent insertion outcomes (#496).
//!
//! Outcome table for `decide_insert_outcome(before, after, target, read_supported)`:
//!
//! | read_supported | before contains target | after contains target | outcome              |
//! |----------------|------------------------|-----------------------|----------------------|
//! | false          | -                      | -                     | `insert_unverified`  |
//! | true           | yes                    | -                     | `duplicate_suppressed` |
//! | true           | no / None              | yes                   | `insert_confirmed`   |
//! | true           | no / None              | no                    | `insert_failed`      |
//! | true           | -                      | None (read lost)      | `insert_unverified`  |
//!
//! Rule: without a confirmed field snapshot we never claim success or a
//! duplicate; the fallback chain runs exactly as before. Reading follows the
//! existing privacy policy: private apps, secure input and terminals are
//! never read.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertOutcome {
    Confirmed,
    DuplicateSuppressed,
    Unverified,
    Failed,
}

impl InsertOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Confirmed => "insert_confirmed",
            Self::DuplicateSuppressed => "duplicate_suppressed",
            Self::Unverified => "insert_unverified",
            Self::Failed => "insert_failed",
        }
    }
}

/// Pure decision function (no OS/UI access): see the table in the module doc.
pub fn decide_insert_outcome(
    before: Option<&str>,
    after: Option<&str>,
    target_text: &str,
    read_supported: bool,
) -> InsertOutcome {
    if !read_supported || target_text.is_empty() {
        return InsertOutcome::Unverified;
    }
    let Some(before) = before else {
        return InsertOutcome::Unverified;
    };
    if before.contains(target_text) {
        return InsertOutcome::DuplicateSuppressed;
    }
    match after {
        None => InsertOutcome::Unverified,
        Some(after) if after.contains(target_text) => InsertOutcome::Confirmed,
        Some(_) => InsertOutcome::Failed,
    }
}

/// Whether reading the focused field is allowed for this target.
pub fn read_allowed(settings: &crate::settings::Settings, exe: &str) -> bool {
    !(crate::app_modes::is_private_app(settings, exe)
        || crate::paste::secure_input_active()
        || crate::result_panel::is_terminal_exe(exe))
}

/// Best-effort check whether the target field already contains `text`.
/// Returns false when reading is unavailable.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn field_contains_text(expected_window: isize, text: &str) -> bool {
    if expected_window == 0 || text.is_empty() {
        return false;
    }
    crate::corrections::focused_field_text(expected_window)
        .is_some_and(|value| value.contains(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outcome_table_matches_the_contract() {
        assert_eq!(
            decide_insert_outcome(None, Some("hello world"), "world", false),
            InsertOutcome::Unverified
        );
        assert_eq!(
            decide_insert_outcome(Some("hello world"), Some("hello world"), "world", true),
            InsertOutcome::DuplicateSuppressed
        );
        assert_eq!(
            decide_insert_outcome(Some("hello "), Some("hello world"), "world", true),
            InsertOutcome::Confirmed
        );
        assert_eq!(
            decide_insert_outcome(Some("hello "), Some("hello "), "world", true),
            InsertOutcome::Failed
        );
        assert_eq!(
            decide_insert_outcome(Some("hello "), None, "world", true),
            InsertOutcome::Unverified
        );
        assert_eq!(
            decide_insert_outcome(None, Some("hello world"), "world", true),
            InsertOutcome::Unverified
        );
        assert_eq!(
            decide_insert_outcome(Some(""), Some(""), "", true),
            InsertOutcome::Unverified
        );
    }

    /// Fake field provider reproducing the Electron case: the first insertion
    /// step succeeds, and a buggy second step would paste the same text again.
    #[test]
    fn fake_field_chain_stops_after_the_first_confirmed_step() {
        struct FakeField {
            value: String,
            read_supported: bool,
            writes: usize,
        }
        fn run_step(field: &mut FakeField, text: &str) {
            field.writes += 1;
            field.value.push_str(text);
        }
        let mut field = FakeField {
            value: "prompt: ".into(),
            read_supported: true,
            writes: 0,
        };
        let target = "dictated text";
        let before = field.read_supported.then(|| field.value.clone());
        let first = decide_insert_outcome(
            before.as_deref(),
            Some("prompt: dictated text"),
            target,
            field.read_supported,
        );
        if first != InsertOutcome::DuplicateSuppressed {
            run_step(&mut field, target);
        }
        let after_first = field.read_supported.then(|| field.value.clone());
        let confirmed = decide_insert_outcome(
            before.as_deref(),
            after_first.as_deref(),
            target,
            field.read_supported,
        );
        assert_eq!(confirmed, InsertOutcome::Confirmed);
        // Stop the chain after confirmation: no second step, one occurrence.
        assert_eq!(field.writes, 1);
        assert_eq!(field.value.matches(target).count(), 1);
    }
}
