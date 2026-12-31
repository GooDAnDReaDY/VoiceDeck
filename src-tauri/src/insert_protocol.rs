//! Safety protocol for direct insertion into standard edit controls (#569).
//!
//! Most of this module is consumed by the Windows verified-edit path; keep
//! the pure API available on every target for tests and future ports.
#![cfg_attr(not(windows), allow(dead_code))]
//!
//! The protocol is deliberately split into pure decisions and OS calls:
//! `pre_check` validates the target field before anything is written, and
//! `verify_append` compares the field with the exact expected suffix after
//! the write. A stopped check never falls through to Backspace or a document
//! replacement; the caller degrades to the existing paste/panel path.

/// Policy for direct suffix insertion. Defaults follow the reference contract
/// (Edit, RichEdit20W, RichEdit50W); other controls keep the existing
/// clipboard/SendInput path so browser and Electron hosts are not regressed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InsertionPolicy {
    pub whitelist: Vec<String>,
    pub verify_after_write: bool,
    pub on_unverifiable: OnUnverifiable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OnUnverifiable {
    Panel,
    Clipboard,
    Block,
}

impl OnUnverifiable {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Panel => "panel",
            Self::Clipboard => "clipboard",
            Self::Block => "block",
        }
    }
}

impl Default for InsertionPolicy {
    fn default() -> Self {
        Self {
            whitelist: vec![
                "edit".to_string(),
                "richedit20w".to_string(),
                "richedit50w".to_string(),
            ],
            verify_after_write: true,
            on_unverifiable: OnUnverifiable::Clipboard,
        }
    }
}

impl InsertionPolicy {
    /// Read optional overrides from settings while keeping the safe defaults.
    pub(crate) fn from_settings(settings: &crate::settings::Settings) -> Self {
        let mut policy = Self::default();
        if let Some(whitelist) = settings.insertion_whitelist.as_ref() {
            let cleaned: Vec<String> = whitelist
                .iter()
                .map(|class| class.trim().to_ascii_lowercase())
                .filter(|class| !class.is_empty())
                .collect();
            if !cleaned.is_empty() {
                policy.whitelist = cleaned;
            }
        }
        if let Some(verify) = settings.insertion_verify_after_write {
            policy.verify_after_write = verify;
        }
        if let Some(mode) = settings.insertion_on_unverifiable.as_deref() {
            policy.on_unverifiable = match mode.trim().to_ascii_lowercase().as_str() {
                "panel" => OnUnverifiable::Panel,
                "block" => OnUnverifiable::Block,
                "clipboard" => OnUnverifiable::Clipboard,
                _ => policy.on_unverifiable,
            };
        }
        policy
    }
}

/// Snapshot of the focused field gathered before a write. `None` values mean
/// the platform could not read that part of the state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FieldSnapshot {
    pub class_name: String,
    pub password: bool,
    pub read_only: bool,
    pub focus_window: isize,
    pub expected_window: isize,
    pub text: Option<String>,
    /// Selection start/end in UTF-16 code units (the unit used by Win32
    /// edit controls). None when the platform cannot read the caret.
    pub selection: Option<(usize, usize)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StopReason {
    NotWhitelisted,
    Password,
    ReadOnly,
    FocusChanged,
    RichEditWithCr,
    Unreadable,
    CaretNotAtEnd,
    AppendFailed,
    VerifyMismatch,
}

impl StopReason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::NotWhitelisted => "control_not_whitelisted",
            Self::Password => "password_field",
            Self::ReadOnly => "read_only_field",
            Self::FocusChanged => "focus_changed",
            Self::RichEditWithCr => "richedit_with_cr",
            Self::Unreadable => "field_unreadable",
            Self::CaretNotAtEnd => "caret_not_at_end",
            Self::AppendFailed => "append_failed",
            Self::VerifyMismatch => "verify_mismatch",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PreCheck {
    Applied { before: String },
    Stopped(StopReason),
}

fn is_rich_edit(class_name: &str) -> bool {
    matches!(class_name, "richedit20w" | "richedit50w")
}

/// Validate a field before writing a suffix. The decision is pure and
/// deterministic so the protocol can be covered by table-driven tests.
pub(crate) fn pre_check(policy: &InsertionPolicy, field: &FieldSnapshot, text: &str) -> PreCheck {
    let class = field.class_name.trim().to_ascii_lowercase();
    if field.expected_window != 0 && field.focus_window != field.expected_window {
        return PreCheck::Stopped(StopReason::FocusChanged);
    }
    if !policy.whitelist.iter().any(|item| item == &class) {
        return PreCheck::Stopped(StopReason::NotWhitelisted);
    }
    if field.password {
        return PreCheck::Stopped(StopReason::Password);
    }
    if field.read_only {
        return PreCheck::Stopped(StopReason::ReadOnly);
    }
    if is_rich_edit(&class) && text.contains('\r') {
        // RichEdit treats lone CR as a paragraph break and can reflow the
        // document; the protocol refuses instead of trying to repair it.
        return PreCheck::Stopped(StopReason::RichEditWithCr);
    }
    let Some(before) = field.text.as_deref() else {
        return PreCheck::Stopped(StopReason::Unreadable);
    };
    if let Some((start, end)) = field.selection {
        let len = before.encode_utf16().count();
        if start != end || end != len {
            return PreCheck::Stopped(StopReason::CaretNotAtEnd);
        }
    } else {
        return PreCheck::Stopped(StopReason::Unreadable);
    }
    PreCheck::Applied {
        before: before.to_string(),
    }
}

/// Pre-check for the general (non-suffix) paste/direct path. Only whitelisted
/// standard edit controls are inspected; every other host keeps the existing
/// chain. Unlike the suffix protocol, the caret may be anywhere in the field,
/// because ordinary dictation may replace a selection or insert mid-text.
pub(crate) fn typing_block(
    policy: &InsertionPolicy,
    field: &FieldSnapshot,
    text: &str,
) -> Option<StopReason> {
    let class = field.class_name.trim().to_ascii_lowercase();
    if !policy.whitelist.iter().any(|item| item == &class) {
        return None;
    }
    if field.expected_window != 0 && field.focus_window != field.expected_window {
        return Some(StopReason::FocusChanged);
    }
    if field.password {
        return Some(StopReason::Password);
    }
    if field.read_only {
        return Some(StopReason::ReadOnly);
    }
    if is_rich_edit(&class) && text.contains('\r') {
        return Some(StopReason::RichEditWithCr);
    }
    None
}

/// Normalize text for a verified append: control characters become spaces,
/// while ordinary spaces (including a trailing separator) are preserved so
/// chunk boundaries cannot merge words or drop punctuation gaps.
pub(crate) fn typing_suffix(text: &str) -> String {
    text.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}

/// Verify that the field gained exactly the appended suffix. A disabled
/// verify check reports success without reading the field back.
pub(crate) fn verify_append(
    before: &str,
    after: Option<&str>,
    appended: &str,
    verify_after_write: bool,
) -> Result<(), StopReason> {
    if !verify_after_write {
        return Ok(());
    }
    let expected = format!("{before}{appended}");
    match after {
        Some(after) if after == expected => Ok(()),
        _ => Err(StopReason::VerifyMismatch),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> InsertionPolicy {
        InsertionPolicy::default()
    }

    fn field(class: &str) -> FieldSnapshot {
        FieldSnapshot {
            class_name: class.to_string(),
            password: false,
            read_only: false,
            focus_window: 100,
            expected_window: 100,
            text: Some("hello".to_string()),
            selection: Some((5, 5)),
        }
    }

    #[test]
    fn standard_edit_and_richedit_are_accepted() {
        for class in ["Edit", "RICHEDIT20W", "richedit50w"] {
            assert_eq!(
                pre_check(&policy(), &field(class), " world"),
                PreCheck::Applied {
                    before: "hello".to_string()
                }
            );
        }
    }

    #[test]
    fn protected_and_unlisted_controls_stop_with_explicit_reasons() {
        let mut password = field("Edit");
        password.password = true;
        assert_eq!(
            pre_check(&policy(), &password, "x"),
            PreCheck::Stopped(StopReason::Password)
        );
        let mut readonly = field("Edit");
        readonly.read_only = true;
        assert_eq!(
            pre_check(&policy(), &readonly, "x"),
            PreCheck::Stopped(StopReason::ReadOnly)
        );
        assert_eq!(
            pre_check(&policy(), &field("Chrome_RenderWidgetHostHWND"), "x"),
            PreCheck::Stopped(StopReason::NotWhitelisted)
        );
        assert_eq!(
            pre_check(&policy(), &field("RichEdit20W"), "a\rb"),
            PreCheck::Stopped(StopReason::RichEditWithCr)
        );
        // LF is allowed; only CR triggers the RichEdit guard.
        assert_eq!(
            pre_check(&policy(), &field("RichEdit20W"), "a\nb"),
            PreCheck::Applied {
                before: "hello".to_string()
            }
        );
    }

    #[test]
    fn focus_caret_and_unreadable_state_are_checked() {
        let mut moved = field("Edit");
        moved.focus_window = 200;
        assert_eq!(
            pre_check(&policy(), &moved, "x"),
            PreCheck::Stopped(StopReason::FocusChanged)
        );
        let mut middle = field("Edit");
        middle.selection = Some((2, 2));
        assert_eq!(
            pre_check(&policy(), &middle, "x"),
            PreCheck::Stopped(StopReason::CaretNotAtEnd)
        );
        let mut selection = field("Edit");
        selection.selection = Some((1, 5));
        assert_eq!(
            pre_check(&policy(), &selection, "x"),
            PreCheck::Stopped(StopReason::CaretNotAtEnd)
        );
        let mut unreadable = field("Edit");
        unreadable.text = None;
        assert_eq!(
            pre_check(&policy(), &unreadable, "x"),
            PreCheck::Stopped(StopReason::Unreadable)
        );
        let mut no_caret = field("Edit");
        no_caret.selection = None;
        assert_eq!(
            pre_check(&policy(), &no_caret, "x"),
            PreCheck::Stopped(StopReason::Unreadable)
        );
    }

    #[test]
    fn custom_whitelist_is_case_insensitive_and_settings_override_defaults() {
        let custom = InsertionPolicy {
            whitelist: vec!["myedit".to_string()],
            ..InsertionPolicy::default()
        };
        assert_eq!(
            pre_check(&custom, &field("MyEdit"), "x"),
            PreCheck::Applied {
                before: "hello".to_string()
            }
        );
        assert_eq!(
            pre_check(&custom, &field("Edit"), "x"),
            PreCheck::Stopped(StopReason::NotWhitelisted)
        );

        let mut settings = crate::settings::Settings {
            insertion_whitelist: Some(vec!["MyEdit".into(), " ".into()]),
            insertion_verify_after_write: Some(false),
            insertion_on_unverifiable: Some("panel".into()),
            ..Default::default()
        };
        let loaded = InsertionPolicy::from_settings(&settings);
        assert_eq!(loaded.whitelist, vec!["myedit"]);
        assert!(!loaded.verify_after_write);
        assert_eq!(loaded.on_unverifiable, OnUnverifiable::Panel);

        settings.insertion_on_unverifiable = Some("unknown".into());
        assert_eq!(
            InsertionPolicy::from_settings(&settings).on_unverifiable,
            OnUnverifiable::Clipboard
        );
    }

    #[test]
    fn verify_after_write_requires_the_exact_suffix() {
        assert_eq!(
            verify_append("hello", Some("hello world"), " world", true),
            Ok(())
        );
        assert_eq!(
            verify_append("hello", Some("hello there"), " world", true),
            Err(StopReason::VerifyMismatch)
        );
        assert_eq!(
            verify_append("hello", None, " world", true),
            Err(StopReason::VerifyMismatch)
        );
        assert_eq!(verify_append("hello", None, " world", false), Ok(()));
        assert_eq!(
            verify_append("hello", Some("hello world"), " world", false),
            Ok(())
        );
    }

    #[test]
    fn typing_block_only_guards_whitelisted_standard_controls() {
        assert_eq!(typing_block(&policy(), &field("Edit"), "hello"), None);
        let mut password = field("Edit");
        password.password = true;
        assert_eq!(
            typing_block(&policy(), &password, "x"),
            Some(StopReason::Password)
        );
        let mut readonly = field("Edit");
        readonly.read_only = true;
        assert_eq!(
            typing_block(&policy(), &readonly, "x"),
            Some(StopReason::ReadOnly)
        );
        let mut moved = field("Edit");
        moved.focus_window = 200;
        assert_eq!(
            typing_block(&policy(), &moved, "x"),
            Some(StopReason::FocusChanged)
        );
        // Non-whitelisted browser/Electron hosts keep the legacy path even
        // when the snapshot has no readable edit state.
        let mut browser = field("Chrome_RenderWidgetHostHWND");
        browser.password = true;
        assert_eq!(typing_block(&policy(), &browser, "x"), None);
    }

    #[test]
    fn typing_suffix_preserves_ordinary_spaces_and_replaces_controls() {
        assert_eq!(typing_suffix("hello "), "hello ");
        assert_eq!(typing_suffix("a\nb\rc"), "a b c");
        assert_eq!(typing_suffix("  два  слова "), "  два  слова ");
    }

    #[test]
    fn no_reason_mentions_a_destructive_repair() {
        for reason in [
            StopReason::NotWhitelisted,
            StopReason::Password,
            StopReason::ReadOnly,
            StopReason::FocusChanged,
            StopReason::RichEditWithCr,
            StopReason::Unreadable,
            StopReason::CaretNotAtEnd,
            StopReason::AppendFailed,
            StopReason::VerifyMismatch,
        ] {
            assert!(!reason.as_str().is_empty());
            assert!(!reason.as_str().contains("backspace"));
        }
    }
}
