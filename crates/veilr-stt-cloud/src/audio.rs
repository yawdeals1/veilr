//! Sample conversion and WAV encoding for cloud engines.
//!
//! Audio only ever lives in memory here (AUD-009): WAV bytes are built in a `Vec` and
//! handed straight to the HTTP request.

use veilr_contract::STT_SAMPLE_RATE_HZ;

/// Samples per millisecond at [`STT_SAMPLE_RATE_HZ`].
pub const SAMPLES_PER_MS: u64 = STT_SAMPLE_RATE_HZ as u64 / 1000;

/// Converts one f32 sample (-1.0..=1.0) to signed 16-bit, clamping out-of-range values.
fn to_i16(s: f32) -> i16 {
    let v = if s.is_finite() {
        s.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    // In range after the clamp, so the cast can't overflow.
    (v * f32::from(i16::MAX)).round() as i16
}

/// Appends `samples` as little-endian signed 16-bit PCM (Deepgram `linear16`).
pub fn push_linear16(out: &mut Vec<u8>, samples: &[f32]) {
    out.reserve(samples.len() * 2);
    for &s in samples {
        out.extend_from_slice(&to_i16(s).to_le_bytes());
    }
}

/// `samples` as little-endian signed 16-bit PCM.
pub fn linear16(samples: &[f32]) -> Vec<u8> {
    let mut out = Vec::new();
    push_linear16(&mut out, samples);
    out
}

/// Encodes 16 kHz mono samples as a 16-bit PCM WAV file, in memory.
pub fn wav_16k_mono(samples: &[f32]) -> Vec<u8> {
    const CHANNELS: u16 = 1;
    const BITS: u16 = 16;
    let data_len = u32::try_from(samples.len() * 2).unwrap_or(u32::MAX - 36);
    let byte_rate = STT_SAMPLE_RATE_HZ * u32::from(CHANNELS) * u32::from(BITS) / 8;
    let block_align = CHANNELS * BITS / 8;

    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&CHANNELS.to_le_bytes());
    out.extend_from_slice(&STT_SAMPLE_RATE_HZ.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&BITS.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    push_linear16(&mut out, samples);
    out
}

/// Duration of `n` samples, in ms.
pub fn samples_to_ms(n: usize) -> u64 {
    n as u64 / SAMPLES_PER_MS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear16_clamps_and_is_little_endian() {
        let b = linear16(&[0.0, 1.0, -1.0, 2.0, f32::NAN]);
        assert_eq!(b.len(), 10);
        assert_eq!(&b[0..2], &[0, 0]);
        assert_eq!(i16::from_le_bytes([b[2], b[3]]), i16::MAX);
        assert_eq!(i16::from_le_bytes([b[4], b[5]]), -i16::MAX);
        assert_eq!(i16::from_le_bytes([b[6], b[7]]), i16::MAX);
        assert_eq!(&b[8..10], &[0, 0]);
    }

    #[test]
    fn wav_header_is_valid() {
        let w = wav_16k_mono(&[0.5; 1600]);
        assert_eq!(w.len(), 44 + 3200);
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes([w[4], w[5], w[6], w[7]]), 36 + 3200);
        assert_eq!(&w[8..16], b"WAVEfmt ");
        assert_eq!(u16::from_le_bytes([w[22], w[23]]), 1);
        assert_eq!(u32::from_le_bytes([w[24], w[25], w[26], w[27]]), 16_000);
        assert_eq!(u32::from_le_bytes([w[28], w[29], w[30], w[31]]), 32_000);
        assert_eq!(&w[36..40], b"data");
        assert_eq!(u32::from_le_bytes([w[40], w[41], w[42], w[43]]), 3200);
        assert_eq!(samples_to_ms(1600), 100);
    }
}
