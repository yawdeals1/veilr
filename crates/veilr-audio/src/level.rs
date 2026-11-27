//! Per-channel RMS levels for the UI meters (AUD-006).
//!
//! Each channel worker feeds its 16 kHz mono output into a [`RmsWindow`], which publishes
//! the RMS of every 100 ms window to a shared [`LevelMeter`]. The engine reads both
//! meters at 10 Hz and emits `audio://levels`.

use std::sync::atomic::{AtomicU32, Ordering};

use veilr_contract::STT_SAMPLE_RATE_HZ;

/// How often levels are published and emitted.
pub const LEVEL_INTERVAL_MS: u64 = 100;

/// Samples in one level window at 16 kHz.
const WINDOW: usize = (STT_SAMPLE_RATE_HZ as u64 * LEVEL_INTERVAL_MS / 1000) as usize;

/// The latest RMS of one channel, shared between its worker and the level emitter.
#[derive(Debug, Default)]
pub struct LevelMeter(AtomicU32);

impl LevelMeter {
    /// Stores a level, clamped to 0.0..=1.0.
    pub fn set(&self, rms: f32) {
        let v = if rms.is_finite() {
            rms.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.0.store(v.to_bits(), Ordering::Relaxed);
    }

    /// The latest level, 0.0..=1.0.
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
}

/// Accumulates samples and yields the RMS of each complete 100 ms window.
#[derive(Debug, Default)]
pub struct RmsWindow {
    sum_sq: f64,
    count: usize,
}

impl RmsWindow {
    /// Adds samples; publishes to `meter` each time a window completes.
    pub fn push(&mut self, samples: &[f32], meter: &LevelMeter) {
        for &s in samples {
            self.sum_sq += f64::from(s) * f64::from(s);
            self.count += 1;
            if self.count == WINDOW {
                meter.set((self.sum_sq / WINDOW as f64).sqrt() as f32);
                self.sum_sq = 0.0;
                self.count = 0;
            }
        }
    }
}

/// RMS of a block of samples (0 for an empty block).
pub fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum / samples.len() as f64).sqrt() as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rms_of_known_signals() {
        assert_eq!(rms(&[]), 0.0);
        assert!((rms(&[0.5; 100]) - 0.5).abs() < 1e-6);
        let sine: Vec<f32> = (0..16_000)
            .map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 16_000.0).sin())
            .collect();
        assert!((rms(&sine) - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-3);
    }

    #[test]
    fn window_publishes_every_100_ms() {
        let meter = LevelMeter::default();
        let mut w = RmsWindow::default();
        w.push(&vec![0.25; WINDOW - 1], &meter);
        assert_eq!(meter.get(), 0.0);
        w.push(&[0.25], &meter);
        assert!((meter.get() - 0.25).abs() < 1e-6);
        // Silence drops the level on the next window: the meter tracks speech.
        w.push(&vec![0.0; WINDOW], &meter);
        assert_eq!(meter.get(), 0.0);
    }

    #[test]
    fn meter_clamps() {
        let m = LevelMeter::default();
        m.set(3.0);
        assert_eq!(m.get(), 1.0);
        m.set(f32::NAN);
        assert_eq!(m.get(), 0.0);
    }
}
