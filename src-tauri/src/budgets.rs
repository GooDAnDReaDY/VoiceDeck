//! Per-operation time budgets for LLM work (#282).
//!
//! Dictation cleanup runs on the critical insertion path, so it gets a
//! short default budget; explicit commands and long tasks keep a generous
//! deadline. Every value is clamped to a sane range and can be overridden
//! in settings.json.

use std::time::Duration;

use crate::settings::Settings;

pub(crate) const MIN_MS: u32 = 1_000;
pub(crate) const MAX_MS: u32 = 300_000;
pub(crate) const DEFAULT_DICTATION_MS: u32 = 20_000;
pub(crate) const DEFAULT_COMMAND_MS: u32 = 60_000;
pub(crate) const DEFAULT_LONG_MS: u32 = 180_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpKind {
    Dictation,
    Command,
    Long,
}

impl OpKind {
    pub fn default_ms(self) -> u32 {
        match self {
            Self::Dictation => DEFAULT_DICTATION_MS,
            Self::Command => DEFAULT_COMMAND_MS,
            Self::Long => DEFAULT_LONG_MS,
        }
    }

    pub fn timeout_ms(self, settings: &Settings) -> u32 {
        let configured = match self {
            Self::Dictation => settings.cleanup_budget_dictation_ms,
            Self::Command => settings.cleanup_budget_command_ms,
            Self::Long => settings.cleanup_budget_long_ms,
        };
        configured
            .unwrap_or(self.default_ms())
            .clamp(MIN_MS, MAX_MS)
    }

    pub fn timeout(self, settings: &Settings) -> Duration {
        Duration::from_millis(self.timeout_ms(settings) as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budgets_have_operation_defaults_and_are_clamped() {
        let mut s = Settings::default();
        assert_eq!(OpKind::Dictation.timeout_ms(&s), 20_000);
        assert_eq!(OpKind::Command.timeout_ms(&s), 60_000);
        assert_eq!(OpKind::Long.timeout_ms(&s), 180_000);

        s.cleanup_budget_dictation_ms = Some(5_000);
        assert_eq!(OpKind::Dictation.timeout_ms(&s), 5_000);
        s.cleanup_budget_command_ms = Some(0);
        assert_eq!(OpKind::Command.timeout_ms(&s), MIN_MS);
        s.cleanup_budget_long_ms = Some(999_999);
        assert_eq!(OpKind::Long.timeout_ms(&s), MAX_MS);
        assert_eq!(OpKind::Dictation.timeout(&s), Duration::from_secs(5));
    }
}
