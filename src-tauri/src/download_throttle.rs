//! Download rate limit (#481): shared by model, runtime-package and local
//! LLM downloads. `download_limit_kbps` is a global setting in KB/s; 0 means
//! unlimited.

use std::time::{Duration, Instant};

/// How long to sleep after `bytes` have arrived when `limit_kbps` (KB/s,
/// 1024 bytes each) is in force and `elapsed` has passed since the download
/// run started.
pub(crate) fn throttle_delay(limit_kbps: u32, bytes: u64, elapsed: Duration) -> Duration {
    if limit_kbps == 0 || bytes == 0 {
        return Duration::ZERO;
    }
    let rate = limit_kbps as u64 * 1024;
    let allowed = Duration::from_secs_f64(bytes as f64 / rate as f64);
    allowed.saturating_sub(elapsed)
}

/// Stateful limiter for one download run: call `throttle(n)` after every
/// written chunk.
pub(crate) struct Throttle {
    limit_kbps: u32,
    start: Instant,
    bytes: u64,
}

impl Throttle {
    pub(crate) fn from_settings(settings: &crate::settings::Settings) -> Option<Self> {
        let limit_kbps = settings.download_limit_kbps_value();
        (limit_kbps > 0).then(|| Self {
            limit_kbps,
            start: Instant::now(),
            bytes: 0,
        })
    }

    pub(crate) fn throttle(&mut self, bytes: u64) {
        self.bytes = self.bytes.saturating_add(bytes);
        let delay = throttle_delay(self.limit_kbps, self.bytes, self.start.elapsed());
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_limit_never_sleeps() {
        assert_eq!(
            throttle_delay(0, 10_000_000, Duration::ZERO),
            Duration::ZERO
        );
        assert_eq!(throttle_delay(100, 0, Duration::ZERO), Duration::ZERO);
    }

    #[test]
    fn bytes_beyond_the_limit_wait_for_their_slot() {
        // 100 KB at 100 KB/s needs one full second.
        let delay = throttle_delay(100, 100 * 1024, Duration::ZERO);
        assert_eq!(delay, Duration::from_secs(1));
        // Half the bytes may take 0.5 s at 100 KB/s; 0.25 s already passed,
        // so 0.25 s remain.
        let delay = throttle_delay(100, 50 * 1024, Duration::from_millis(250));
        assert_eq!(delay, Duration::from_millis(250));
        // Slower than the limit: nothing to wait for.
        assert_eq!(
            throttle_delay(100, 100 * 1024, Duration::from_secs(3)),
            Duration::ZERO
        );
    }

    #[test]
    fn settings_limit_is_clamped_and_zero_is_off() {
        let mut settings = crate::settings::Settings::default();
        assert_eq!(settings.download_limit_kbps_value(), 0);
        assert!(Throttle::from_settings(&settings).is_none());
        settings.download_limit_kbps = Some(5);
        assert_eq!(settings.download_limit_kbps_value(), 32);
        assert!(Throttle::from_settings(&settings).is_some());
        settings.download_limit_kbps = Some(9_999_999);
        assert_eq!(settings.download_limit_kbps_value(), 100_000);
    }
}
