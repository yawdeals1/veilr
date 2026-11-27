//! Downmix and resample to 16 kHz mono f32 (AUD-003, SRS A.2).
//!
//! Runs in the channel worker, never in the capture loop. Input is interleaved f32 at the
//! device's mix format; output is mono at [`STT_SAMPLE_RATE_HZ`].

use audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};
use veilr_contract::STT_SAMPLE_RATE_HZ;

/// Input chunk handed to the resampler: 10 ms at the input rate.
const CHUNK_MS: u32 = 10;

/// Errors creating a converter.
#[derive(Debug, thiserror::Error)]
pub enum ConvertError {
    /// The device format can't be resampled.
    #[error("unsupported audio format: {rate} Hz, {channels} channels")]
    Unsupported {
        /// Input rate.
        rate: u32,
        /// Input channels.
        channels: u16,
    },
}

/// Stateful converter from one device format to 16 kHz mono.
pub struct ToStt {
    channels: usize,
    resampler: Option<Fft<f32>>,
    /// Mono input waiting for a full resampler chunk.
    pending: Vec<f32>,
    /// Resampler output scratch.
    scratch: Vec<f32>,
    /// Output frames still to discard to cancel the resampler's start-up delay.
    skip: usize,
}

impl ToStt {
    /// A converter for interleaved input at `rate` Hz with `channels` channels.
    pub fn new(rate: u32, channels: u16) -> Result<Self, ConvertError> {
        if rate == 0 || channels == 0 {
            return Err(ConvertError::Unsupported { rate, channels });
        }
        let (resampler, scratch, skip, chunk) = if rate == STT_SAMPLE_RATE_HZ {
            (None, Vec::new(), 0, 0)
        } else {
            let chunk = (rate * CHUNK_MS / 1000).max(1) as usize;
            let r = Fft::<f32>::new(
                rate as usize,
                STT_SAMPLE_RATE_HZ as usize,
                chunk,
                1,
                FixedSync::Input,
            )
            .map_err(|_| ConvertError::Unsupported { rate, channels })?;
            let scratch = vec![0.0; r.output_frames_max()];
            let skip = r.output_delay();
            (Some(r), scratch, skip, chunk)
        };
        Ok(Self {
            channels: channels as usize,
            resampler,
            pending: Vec::with_capacity(chunk * 4),
            scratch,
            skip,
        })
    }

    /// Converts interleaved `input` (a whole number of frames) and appends 16 kHz mono
    /// samples to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        let Some(resampler) = self.resampler.as_mut() else {
            downmix_into(input, self.channels, out);
            return;
        };
        downmix_into(input, self.channels, &mut self.pending);

        let mut used = 0;
        loop {
            let need = resampler.input_frames_next();
            if self.pending.len() - used < need {
                break;
            }
            let chunk = &self.pending[used..used + need];
            let out_len = self.scratch.len();
            let (Ok(inp), Ok(mut outp)) = (
                InterleavedSlice::new(chunk, 1, need),
                InterleavedSlice::new_mut(&mut self.scratch, 1, out_len),
            ) else {
                break;
            };
            match resampler.process_into_buffer(&inp, &mut outp, None) {
                Ok((consumed, produced)) => {
                    used += consumed;
                    let skip = self.skip.min(produced);
                    self.skip -= skip;
                    out.extend_from_slice(&self.scratch[skip..produced]);
                }
                Err(e) => {
                    tracing::warn!(error = %e, "resampler failed; dropping a chunk");
                    used += need;
                }
            }
        }
        self.pending.drain(..used);
    }
}

/// Averages the channels of each interleaved frame and appends the result to `out`.
pub fn downmix_into(input: &[f32], channels: usize, out: &mut Vec<f32>) {
    if channels <= 1 {
        out.extend_from_slice(input);
        return;
    }
    let scale = 1.0 / channels as f32;
    out.extend(
        input
            .chunks_exact(channels)
            .map(|f| f.iter().sum::<f32>() * scale),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, channels: u16, freq: f32, secs: f32) -> Vec<f32> {
        let frames = (rate as f32 * secs) as usize;
        let mut v = Vec::with_capacity(frames * channels as usize);
        for i in 0..frames {
            let s = (2.0 * std::f32::consts::PI * freq * i as f32 / rate as f32).sin() * 0.5;
            for _ in 0..channels {
                v.push(s);
            }
        }
        v
    }

    /// Estimated frequency from rising zero crossings.
    fn freq_of(samples: &[f32], rate: u32) -> f32 {
        let crossings = samples
            .windows(2)
            .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
            .count();
        crossings as f32 * rate as f32 / samples.len() as f32
    }

    fn convert_in_blocks(rate: u32, channels: u16, input: &[f32], block_frames: usize) -> Vec<f32> {
        let mut c = ToStt::new(rate, channels).unwrap();
        let mut out = Vec::new();
        for block in input.chunks(block_frames * channels as usize) {
            c.process(block, &mut out);
        }
        out
    }

    fn check(rate: u32, channels: u16) {
        let secs = 2.0;
        let input = sine(rate, channels, 440.0, secs);
        // Odd block size, like WASAPI packets that don't line up with the chunk.
        let out = convert_in_blocks(rate, channels, &input, 333);
        let expected = (STT_SAMPLE_RATE_HZ as f32 * secs) as usize;
        // Up to one chunk plus the start-up delay is still inside the resampler.
        let slack = (STT_SAMPLE_RATE_HZ as usize * 40) / 1000;
        assert!(
            out.len() <= expected && out.len() + slack >= expected,
            "{rate} Hz x{channels}: {} samples, expected about {expected}",
            out.len()
        );
        let tail = &out[out.len() / 4..];
        let f = freq_of(tail, STT_SAMPLE_RATE_HZ);
        assert!((f - 440.0).abs() < 5.0, "{rate} Hz: measured {f} Hz");
        let peak = tail.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!((peak - 0.5).abs() < 0.05, "{rate} Hz: peak {peak}");
    }

    #[test]
    fn stereo_48k_to_16k_mono() {
        check(48_000, 2);
    }

    #[test]
    fn stereo_44_1k_to_16k_mono() {
        check(44_100, 2);
    }

    #[test]
    fn mono_44_1k_and_multichannel_48k() {
        check(44_100, 1);
        check(48_000, 6);
    }

    #[test]
    fn sixteen_k_mono_passes_through() {
        let input = sine(16_000, 1, 440.0, 0.1);
        let out = convert_in_blocks(16_000, 1, &input, 100);
        assert_eq!(out, input);
    }

    #[test]
    fn downmix_averages_channels() {
        let mut out = Vec::new();
        downmix_into(&[1.0, 0.0, 0.5, 0.5, -1.0, 1.0], 2, &mut out);
        assert_eq!(out, vec![0.5, 0.5, 0.0]);
    }

    #[test]
    fn rejects_zero_rate() {
        assert!(ToStt::new(0, 2).is_err());
        assert!(ToStt::new(48_000, 0).is_err());
    }
}
