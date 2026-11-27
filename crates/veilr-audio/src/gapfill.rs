//! Silence gap-fill (SRS A.2).
//!
//! WASAPI loopback delivers no packets while nothing is playing. If the capture loop
//! only forwarded what it received, the sample count, and so every timestamp derived
//! from it, would fall behind the wall clock by the length of each quiet stretch. The
//! [`GapFiller`] tracks how many frames a stream has produced and, once packets have
//! stopped for longer than [`IDLE_BEFORE_FILL`], says how many frames of silence bring
//! it back in line with the clock.
//!
//! Silence is only inserted while the device is idle, never between packets that are
//! flowing, so clock drift between the device and the wall clock never cuts into audio.
//! Drift that builds up while audio flows is corrected at the next quiet stretch.

use std::time::Duration;

/// How long a stream must deliver nothing before the gap is treated as silence. Longer
/// than any normal WASAPI period (10 ms) plus scheduling jitter.
pub const IDLE_BEFORE_FILL: Duration = Duration::from_millis(60);

/// Keeps one stream's frame count aligned with elapsed wall-clock time.
#[derive(Debug, Clone)]
pub struct GapFiller {
    sample_rate: u32,
    /// Frames produced so far, real or filled.
    frames: u64,
    /// Elapsed time (since the stream started) at the last real packet.
    last_packet: Duration,
}

impl GapFiller {
    /// A filler for a stream of `sample_rate` Hz that started at elapsed time zero.
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate,
            frames: 0,
            last_packet: Duration::ZERO,
        }
    }

    /// Records `frames` real frames received at elapsed time `now`.
    pub fn on_packet(&mut self, frames: u64, now: Duration) {
        self.frames += frames;
        self.last_packet = now;
    }

    /// Frames of silence to insert at elapsed time `now`, or 0. The returned frames
    /// count as produced, so calling again right away returns 0.
    pub fn fill(&mut self, now: Duration) -> u64 {
        if now.saturating_sub(self.last_packet) < IDLE_BEFORE_FILL {
            return 0;
        }
        let expected = frames_at(now, self.sample_rate);
        let missing = expected.saturating_sub(self.frames);
        self.frames += missing;
        missing
    }

    /// Frames produced so far, real or filled.
    pub fn frames(&self) -> u64 {
        self.frames
    }
}

/// Number of frames at `rate` Hz in `t`.
fn frames_at(t: Duration, rate: u32) -> u64 {
    (t.as_micros() * u128::from(rate) / 1_000_000) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn ms(v: u64) -> Duration {
        Duration::from_millis(v)
    }

    #[test]
    fn steady_packets_need_no_fill() {
        let mut g = GapFiller::new(RATE);
        for i in 1..=1000u64 {
            g.on_packet(480, ms(i * 10));
            assert_eq!(g.fill(ms(i * 10)), 0);
        }
        assert_eq!(g.frames(), 480_000);
    }

    #[test]
    fn short_stall_waits_for_packets() {
        let mut g = GapFiller::new(RATE);
        g.on_packet(480, ms(10));
        assert_eq!(g.fill(ms(50)), 0);
    }

    /// The A2-02 acceptance case: 60 s with no playback keeps the timeline on the clock.
    #[test]
    fn sixty_second_gap_stays_aligned() {
        let mut g = GapFiller::new(RATE);
        // 5 s of audio.
        for i in 1..=500u64 {
            g.on_packet(480, ms(i * 10));
        }
        // 60 s of nothing, polled every 20 ms the way the capture loop does.
        let mut t = 5_000;
        while t < 65_000 {
            t += 20;
            g.fill(ms(t));
        }
        assert_eq!(g.frames(), frames_at(ms(65_000), RATE));
        // Playback resumes; packets carry on from the clock position.
        g.on_packet(480, ms(65_010));
        assert_eq!(g.fill(ms(65_010)), 0);
        let drift_ms = (g.frames() as i64 * 1000 / RATE as i64) - 65_010;
        assert!(drift_ms.abs() <= 1, "drift {drift_ms} ms");
    }

    #[test]
    fn drift_is_corrected_at_the_next_quiet_stretch() {
        let mut g = GapFiller::new(RATE);
        // Device delivers 0.1% fewer frames than the clock says, for 100 s.
        for i in 1..=10_000u64 {
            g.on_packet(479, ms(i * 10));
        }
        assert!(g.frames() < frames_at(ms(100_000), RATE));
        assert!(g.fill(ms(100_100)) > 0);
        assert_eq!(g.frames(), frames_at(ms(100_100), RATE));
    }

    #[test]
    fn stream_that_never_plays_is_all_silence() {
        let mut g = GapFiller::new(16_000);
        assert_eq!(g.fill(ms(1_000)), 16_000);
        assert_eq!(g.fill(ms(1_000)), 0);
    }
}
