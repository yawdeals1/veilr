//! Retry backoff for cloud STT failures: 1, 2, 4, 8 s and so on, capped at 30 s
//! (STT-009).

use std::time::Duration;

/// First retry delay.
pub const BACKOFF_START: Duration = Duration::from_secs(1);
/// Longest retry delay.
pub const BACKOFF_MAX: Duration = Duration::from_secs(30);

/// Exponential backoff state for one stream.
#[derive(Debug, Default, Clone)]
pub struct Backoff {
    failures: u32,
}

impl Backoff {
    /// A fresh backoff (no failures yet).
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a failure and returns how long to wait before the next attempt.
    pub fn next_delay(&mut self) -> Duration {
        let secs = BACKOFF_START
            .as_secs()
            .saturating_mul(1u64 << self.failures.min(16));
        self.failures = self.failures.saturating_add(1);
        Duration::from_secs(secs).min(BACKOFF_MAX)
    }

    /// The delay [`Self::next_delay`] would return, without recording a failure.
    pub fn peek(&self) -> Duration {
        self.clone().next_delay()
    }

    /// Whether the last attempt failed.
    pub fn failing(&self) -> bool {
        self.failures > 0
    }

    /// Call after a success.
    pub fn reset(&mut self) {
        self.failures = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stt_009_schedule() {
        let mut b = Backoff::new();
        assert!(!b.failing());
        let got: Vec<u64> = (0..8).map(|_| b.next_delay().as_secs()).collect();
        assert_eq!(got, [1, 2, 4, 8, 16, 30, 30, 30]);
        assert!(b.failing());
        for _ in 0..100 {
            assert_eq!(b.next_delay(), BACKOFF_MAX);
        }
        b.reset();
        assert_eq!(b.peek(), BACKOFF_START);
        assert_eq!(b.next_delay(), BACKOFF_START);
    }
}
