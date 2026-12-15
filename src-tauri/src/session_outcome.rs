//! Dictation session outcome matrix (#287).
//!
//! Centralizes the policy for every terminal session state so UI, History and
//! recovery keep the same contract: failed ASR or a failed save retains the
//! audio for retry, an empty recording creates no History entry, cancelled
//! sessions leave no dangling metadata, and private-app sessions stay out of
//! History entirely.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum SessionOutcome {
    Success,
    EmptyRecording,
    CaptureStartFailed,
    SaveFailed,
    AsrFailed,
    Cancelled,
    FileSubstituted,
}

impl SessionOutcome {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::EmptyRecording => "empty",
            Self::CaptureStartFailed => "capture_start_failed",
            Self::SaveFailed => "save_failed",
            Self::AsrFailed => "asr_failed",
            Self::Cancelled => "cancelled",
            Self::FileSubstituted => "file_substituted",
        }
    }

    /// Audio must be kept in a salvage History entry (empty text) so the
    /// user can transcribe it again.
    pub(crate) fn should_salvage(self, has_audio: bool, private: bool) -> bool {
        has_audio && !private && matches!(self, Self::AsrFailed | Self::SaveFailed)
    }

    /// Whether a normal or salvage History entry is allowed.
    pub(crate) fn may_record_history(self, has_audio: bool, private: bool) -> bool {
        if private {
            return false;
        }
        match self {
            Self::Success => true,
            Self::AsrFailed | Self::SaveFailed => has_audio,
            Self::EmptyRecording
            | Self::CaptureStartFailed
            | Self::Cancelled
            | Self::FileSubstituted => false,
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_failure(self) -> bool {
        !matches!(self, Self::Success)
    }
}

#[cfg(test)]
mod tests {
    use super::SessionOutcome::*;

    #[test]
    fn failure_matrix_contract() {
        let cases = [
            (Success, true, false, false),
            (EmptyRecording, false, false, true),
            (CaptureStartFailed, false, false, true),
            (SaveFailed, true, true, true),
            (AsrFailed, true, true, true),
            (Cancelled, false, false, true),
            (FileSubstituted, false, false, true),
        ];
        for (outcome, history, salvage, is_failure) in cases {
            assert_eq!(
                outcome.may_record_history(true, false),
                history,
                "{outcome:?}"
            );
            assert_eq!(outcome.should_salvage(true, false), salvage, "{outcome:?}");
            assert_eq!(outcome.is_failure(), is_failure, "{outcome:?}");
        }
    }

    #[test]
    fn private_sessions_never_reach_history_or_salvage() {
        for outcome in [Success, AsrFailed, SaveFailed, EmptyRecording] {
            assert!(!outcome.may_record_history(true, true), "{outcome:?}");
            assert!(!outcome.should_salvage(true, true), "{outcome:?}");
        }
    }

    #[test]
    fn failed_salvage_requires_audio() {
        assert!(!AsrFailed.should_salvage(false, false));
        assert!(!SaveFailed.should_salvage(false, false));
        assert!(AsrFailed.should_salvage(true, false));
        assert!(SaveFailed.should_salvage(true, false));
    }
}
