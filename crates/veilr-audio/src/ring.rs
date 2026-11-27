//! The lock-free hand-off between a capture thread and its worker (AUD-004).
//!
//! The capture side only ever calls [`RingWriter::push`] / [`RingWriter::push_silence`],
//! which copy into memory allocated up front: no allocation, no lock, no logging and no
//! blocking. If the worker falls behind and the ring is full, the newest samples are
//! dropped and counted instead of waiting.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};

/// Minimum ring length, in seconds of audio (AUD-004 asks for at least 2 s).
pub const RING_SECONDS: u32 = 2;

/// Interleaved frames of zeros pushed per call when filling silence.
const SILENCE_CHUNK: usize = 1024;

/// Creates a ring for a stream of `sample_rate` Hz with `channels` interleaved channels,
/// sized for [`RING_SECONDS`] seconds.
pub fn ring(sample_rate: u32, channels: u16) -> (RingWriter, RingReader) {
    let samples = sample_rate as usize * channels.max(1) as usize * RING_SECONDS as usize;
    let (prod, cons) = HeapRb::<f32>::new(samples.max(1)).split();
    let dropped = Arc::new(AtomicU64::new(0));
    (
        RingWriter {
            prod,
            channels: channels.max(1) as usize,
            dropped: dropped.clone(),
            zeros: vec![0.0; SILENCE_CHUNK * channels.max(1) as usize],
        },
        RingReader {
            cons,
            channels: channels.max(1) as usize,
            dropped,
        },
    )
}

/// Capture-thread end of the ring.
pub struct RingWriter {
    prod: HeapProd<f32>,
    channels: usize,
    dropped: Arc<AtomicU64>,
    /// Pre-allocated block of silence for [`RingWriter::push_silence`].
    zeros: Vec<f32>,
}

impl RingWriter {
    /// Copies whole interleaved frames into the ring. Frames that don't fit are dropped
    /// and counted, never split. Never allocates, locks or blocks.
    #[inline]
    pub fn push(&mut self, samples: &[f32]) {
        push_frames(&mut self.prod, self.channels, &self.dropped, samples);
    }

    /// Pushes `samples` interleaved zero samples (gap-fill, SRS A.2). Never allocates.
    pub fn push_silence(&mut self, mut samples: usize) {
        while samples > 0 {
            let n = samples.min(self.zeros.len());
            push_frames(
                &mut self.prod,
                self.channels,
                &self.dropped,
                &self.zeros[..n],
            );
            samples -= n;
        }
    }
}

#[inline]
fn push_frames(prod: &mut HeapProd<f32>, channels: usize, dropped: &AtomicU64, samples: &[f32]) {
    let room = prod.vacant_len() / channels * channels;
    let n = samples.len().min(room);
    let written = prod.push_slice(&samples[..n]);
    if written < samples.len() {
        dropped.fetch_add((samples.len() - written) as u64, Ordering::Relaxed);
    }
}

impl RingWriter {
    /// Interleaved channels per frame.
    pub fn channels(&self) -> usize {
        self.channels
    }
}

/// Worker end of the ring.
pub struct RingReader {
    cons: HeapCons<f32>,
    channels: usize,
    dropped: Arc<AtomicU64>,
}

impl RingReader {
    /// Moves whole frames out of the ring, up to `out.len()` samples; returns how many
    /// samples were written (always a multiple of the channel count).
    pub fn pop(&mut self, out: &mut [f32]) -> usize {
        let want = self.cons.occupied_len().min(out.len()) / self.channels * self.channels;
        self.cons.pop_slice(&mut out[..want])
    }

    /// Samples waiting in the ring.
    pub fn available(&self) -> usize {
        self.cons.occupied_len()
    }

    /// Total samples the capture side had to drop because the ring was full.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holds_two_seconds() {
        let (mut w, mut r) = ring(48_000, 2);
        let block = vec![0.5f32; 48_000 * 2];
        w.push(&block);
        w.push(&block);
        assert_eq!(r.available(), 48_000 * 2 * 2);
        assert_eq!(r.dropped(), 0);
        let mut out = vec![0.0; 10];
        assert_eq!(r.pop(&mut out), 10);
        assert!(out.iter().all(|&s| s == 0.5));
    }

    #[test]
    fn full_ring_drops_and_counts() {
        let (mut w, r) = ring(10, 1);
        w.push(&[1.0; 15]);
        assert_eq!(r.available(), 15);
        w.push(&[1.0; 15]);
        assert_eq!(r.available(), 20);
        assert_eq!(r.dropped(), 10);
    }

    #[test]
    fn overflow_never_splits_a_frame() {
        // Stereo ring of 2 s at 3 Hz = 12 samples.
        let (mut w, mut r) = ring(3, 2);
        w.push(&[1.0; 10]);
        w.push(&[2.0, 3.0, 2.0, 3.0]);
        assert_eq!(r.available(), 12);
        let mut out = [0.0; 12];
        assert_eq!(r.pop(&mut out[..5]), 4, "pops whole frames only");
        assert_eq!(r.pop(&mut out), 8);
        assert_eq!(&out[6..8], &[2.0, 3.0]);
        assert_eq!(r.dropped(), 2);
    }

    #[test]
    fn silence_spans_several_chunks() {
        let (mut w, mut r) = ring(16_000, 1);
        w.push_silence(SILENCE_CHUNK * 3 + 7);
        assert_eq!(r.available(), SILENCE_CHUNK * 3 + 7);
        let mut out = vec![1.0; SILENCE_CHUNK * 4];
        let n = r.pop(&mut out);
        assert!(out[..n].iter().all(|&s| s == 0.0));
    }
}
