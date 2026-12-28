//! Pure state machine for the auto-detected meeting confirmation gate (#422).
//!
//! The gate never touches the OS or timers: it only answers whether an
//! auto-detected call should arm a cancelable countdown, start immediately,
//! or be ignored, and guarantees that cancellation and shutdown are
//! idempotent and stale timers cannot start a recording after a cancel.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CancelReason {
    User,
    DictationStarted,
    Shutdown,
}

impl CancelReason {
    pub fn as_str(self) -> &'static str {
        match self {
            CancelReason::User => "user",
            CancelReason::DictationStarted => "dictation",
            CancelReason::Shutdown => "shutdown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmDecision {
    /// Nothing to do (duplicate event, stale timer, nothing armed).
    None,
    /// Arm a cancelable countdown with this token.
    Arm { token: u64 },
    /// Confirmation is disabled: start without a countdown.
    StartImmediate,
    /// Countdown elapsed: start recording with confirmed=countdown.
    StartFromCountdown { token: u64 },
    /// Countdown cancelled exactly once.
    Cancelled { token: u64, reason: CancelReason },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConfirmGate {
    awaiting: Option<u64>,
    last_token: u64,
}

impl ConfirmGate {
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub fn is_awaiting(&self) -> bool {
        self.awaiting.is_some()
    }

    /// React to an auto-detected call. A duplicate detection while a
    /// countdown is already armed is ignored.
    pub fn on_auto_detected(&mut self, confirm_enabled: bool) -> ConfirmDecision {
        if self.awaiting.is_some() {
            return ConfirmDecision::None;
        }
        if !confirm_enabled {
            return ConfirmDecision::StartImmediate;
        }
        self.last_token = self.last_token.wrapping_add(1).max(1);
        self.awaiting = Some(self.last_token);
        ConfirmDecision::Arm {
            token: self.last_token,
        }
    }

    /// Timer fired for `token`; only the current armed token starts.
    pub fn on_timeout(&mut self, token: u64) -> ConfirmDecision {
        if self.awaiting == Some(token) {
            self.awaiting = None;
            ConfirmDecision::StartFromCountdown { token }
        } else {
            ConfirmDecision::None
        }
    }

    /// Cancel the armed countdown. A second cancel returns `None`, so no
    /// second notice or history event is produced.
    pub fn on_cancel(&mut self, reason: CancelReason) -> ConfirmDecision {
        if let Some(token) = self.awaiting.take() {
            ConfirmDecision::Cancelled { token, reason }
        } else {
            ConfirmDecision::None
        }
    }

    /// Reset when a manual recording or another state takes over.
    pub fn reset(&mut self) {
        self.awaiting = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countdown_then_timeout_starts_exactly_once() {
        let mut gate = ConfirmGate::new();
        let ConfirmDecision::Arm { token } = gate.on_auto_detected(true) else {
            panic!("expected arm");
        };
        assert!(gate.is_awaiting());
        assert_eq!(
            gate.on_timeout(token.wrapping_add(9)),
            ConfirmDecision::None
        );
        assert_eq!(
            gate.on_timeout(token),
            ConfirmDecision::StartFromCountdown { token }
        );
        assert_eq!(gate.on_timeout(token), ConfirmDecision::None);
        assert!(!gate.is_awaiting());
    }

    #[test]
    fn duplicate_detection_while_armed_is_ignored() {
        let mut gate = ConfirmGate::new();
        let first = gate.on_auto_detected(true);
        assert!(matches!(first, ConfirmDecision::Arm { .. }));
        assert_eq!(gate.on_auto_detected(true), ConfirmDecision::None);
    }

    #[test]
    fn cancel_is_idempotent_and_blocks_stale_timer() {
        let mut gate = ConfirmGate::new();
        let ConfirmDecision::Arm { token } = gate.on_auto_detected(true) else {
            panic!("expected arm");
        };
        assert_eq!(
            gate.on_cancel(CancelReason::User),
            ConfirmDecision::Cancelled {
                token,
                reason: CancelReason::User
            }
        );
        assert_eq!(gate.on_cancel(CancelReason::User), ConfirmDecision::None);
        assert_eq!(gate.on_timeout(token), ConfirmDecision::None);
    }

    #[test]
    fn dictation_and_shutdown_cancel_the_countdown() {
        let mut gate = ConfirmGate::new();
        assert!(matches!(
            gate.on_auto_detected(true),
            ConfirmDecision::Arm { .. }
        ));
        assert!(matches!(
            gate.on_cancel(CancelReason::DictationStarted),
            ConfirmDecision::Cancelled {
                reason: CancelReason::DictationStarted,
                ..
            }
        ));
        assert!(matches!(
            gate.on_auto_detected(true),
            ConfirmDecision::Arm { .. }
        ));
        assert!(matches!(
            gate.on_cancel(CancelReason::Shutdown),
            ConfirmDecision::Cancelled {
                reason: CancelReason::Shutdown,
                ..
            }
        ));
        assert_eq!(
            gate.on_auto_detected(false),
            ConfirmDecision::StartImmediate
        );
    }

    #[test]
    fn manual_reset_disarms_without_a_cancel_decision() {
        let mut gate = ConfirmGate::new();
        assert!(matches!(
            gate.on_auto_detected(true),
            ConfirmDecision::Arm { .. }
        ));
        gate.reset();
        assert!(!gate.is_awaiting());
        assert_eq!(gate.on_cancel(CancelReason::User), ConfirmDecision::None);
    }
}
