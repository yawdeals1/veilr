//! Dev-only WAV dump of what each channel sends to STT (A2-08).
//!
//! Compiled only with the `debug-wav` cargo feature, which is off by default and refused
//! in release builds (see `lib.rs`), so release builds contain no code that writes audio
//! to disk (AUD-009). Each channel worker writes its 16 kHz mono output as 16-bit PCM to
//! `$VEILR_DEBUG_WAV_DIR` (default `%TEMP%\veilr-debug-wav`), one file per opened stream:
//! `you-<unix ms>.wav` and `them-<unix ms>.wav`. Paused audio is not written, because it
//! is not sent to STT.

use std::fs::{self, File};
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use veilr_contract::{Channel, STT_SAMPLE_RATE_HZ};

/// Environment variable that overrides the output directory.
pub const DIR_ENV: &str = "VEILR_DEBUG_WAV_DIR";

/// Bytes before the sample data in a canonical PCM WAV file.
const HEADER_LEN: u32 = 44;

/// Rewrite the header sizes about once a second, so a crash leaves a playable file.
const PATCH_EVERY_SAMPLES: u32 = STT_SAMPLE_RATE_HZ;

/// Where dumps go: `$VEILR_DEBUG_WAV_DIR`, or `veilr-debug-wav` in the temp directory.
pub fn output_dir() -> PathBuf {
    std::env::var_os(DIR_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("veilr-debug-wav"))
}

/// A 16 kHz mono 16-bit PCM WAV file, finalised on drop.
pub struct WavWriter {
    out: BufWriter<File>,
    samples: u32,
    since_patch: u32,
}

impl WavWriter {
    /// Creates `<dir>/<you|them>-<unix ms>.wav` for `channel`.
    pub fn create_for(dir: &Path, channel: Channel) -> io::Result<(Self, PathBuf)> {
        fs::create_dir_all(dir)?;
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let name = match channel {
            Channel::You => "you",
            Channel::Them => "them",
        };
        let path = dir.join(format!("{name}-{ms}.wav"));
        Ok((Self::create(&path)?, path))
    }

    /// Creates (or truncates) `path` and writes an empty header.
    pub fn create(path: &Path) -> io::Result<Self> {
        let mut out = BufWriter::new(File::create(path)?);
        write_header(&mut out, 0)?;
        Ok(Self {
            out,
            samples: 0,
            since_patch: 0,
        })
    }

    /// Appends samples, clamped to -1.0..=1.0 and converted to 16-bit PCM.
    pub fn write(&mut self, samples: &[f32]) -> io::Result<()> {
        for &s in samples {
            let v = (s.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16;
            self.out.write_all(&v.to_le_bytes())?;
        }
        let n = u32::try_from(samples.len()).unwrap_or(u32::MAX);
        self.samples = self.samples.saturating_add(n);
        self.since_patch = self.since_patch.saturating_add(n);
        if self.since_patch >= PATCH_EVERY_SAMPLES {
            self.since_patch = 0;
            self.patch_header()?;
        }
        Ok(())
    }

    /// Writes the final sizes and flushes.
    pub fn finish(&mut self) -> io::Result<()> {
        self.patch_header()
    }

    fn patch_header(&mut self) -> io::Result<()> {
        self.out.seek(SeekFrom::Start(0))?;
        write_header(&mut self.out, self.samples)?;
        self.out.seek(SeekFrom::End(0))?;
        self.out.flush()
    }
}

impl Drop for WavWriter {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

fn write_header(out: &mut impl Write, samples: u32) -> io::Result<()> {
    let data_len = samples.saturating_mul(2);
    let rate = STT_SAMPLE_RATE_HZ;
    out.write_all(b"RIFF")?;
    out.write_all(&(HEADER_LEN - 8).saturating_add(data_len).to_le_bytes())?;
    out.write_all(b"WAVEfmt ")?;
    out.write_all(&16u32.to_le_bytes())?; // fmt chunk size
    out.write_all(&1u16.to_le_bytes())?; // PCM
    out.write_all(&1u16.to_le_bytes())?; // mono
    out.write_all(&rate.to_le_bytes())?;
    out.write_all(&(rate * 2).to_le_bytes())?; // byte rate
    out.write_all(&2u16.to_le_bytes())?; // block align
    out.write_all(&16u16.to_le_bytes())?; // bits per sample
    out.write_all(b"data")?;
    out.write_all(&data_len.to_le_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32_at(b: &[u8], i: usize) -> u32 {
        u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
    }

    #[test]
    fn writes_a_valid_16k_mono_pcm_file() {
        let dir = std::env::temp_dir().join(format!("veilr-wav-test-{}", std::process::id()));
        let (mut w, path) = WavWriter::create_for(&dir, Channel::Them).unwrap();
        assert!(path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("them-"));
        w.write(&[0.0, 1.0, -1.0, 2.0]).unwrap();
        w.write(&vec![0.5; 20_000]).unwrap();
        drop(w);

        let b = fs::read(&path).unwrap();
        let samples = 20_004u32;
        assert_eq!(&b[0..4], b"RIFF");
        assert_eq!(u32_at(&b, 4), 36 + samples * 2);
        assert_eq!(&b[8..16], b"WAVEfmt ");
        assert_eq!(u32_at(&b, 24), 16_000);
        assert_eq!(&b[36..40], b"data");
        assert_eq!(u32_at(&b, 40), samples * 2);
        assert_eq!(b.len() as u32, HEADER_LEN + samples * 2);
        let s = |i: usize| i16::from_le_bytes([b[44 + 2 * i], b[45 + 2 * i]]);
        assert_eq!((s(0), s(1), s(2), s(3)), (0, i16::MAX, -i16::MAX, i16::MAX));
        let _ = fs::remove_dir_all(&dir);
    }
}
