//! `MockScreenSource`: returns a generated test-pattern PNG.

use async_trait::async_trait;

use crate::{CaptureOpts, CapturedImage, ScreenSource, UserError};

/// Returns a colour-bar PNG instead of a real screenshot. The image is always PNG,
/// whatever `opts.format` asks for, sized to fit `opts.max_side_px` (16:9).
#[derive(Debug, Default, Clone, Copy)]
pub struct MockScreenSource;

#[async_trait]
impl ScreenSource for MockScreenSource {
    async fn capture(&self, opts: CaptureOpts) -> Result<CapturedImage, UserError> {
        let width = opts.max_side_px.clamp(16, 640);
        let height = (width * 9 / 16).max(9);
        Ok(CapturedImage {
            bytes: test_pattern_png(width, height),
            mime: "image/png".into(),
            width,
            height,
        })
    }
}

/// Encodes vertical colour bars as an RGB PNG using stored (uncompressed) deflate blocks.
fn test_pattern_png(width: u32, height: u32) -> Vec<u8> {
    const BARS: [[u8; 3]; 7] = [
        [192, 192, 192],
        [192, 192, 0],
        [0, 192, 192],
        [0, 192, 0],
        [192, 0, 192],
        [192, 0, 0],
        [0, 0, 192],
    ];
    // Every row is identical: filter byte 0 (none) followed by the bars.
    let mut row = Vec::with_capacity(1 + width as usize * 3);
    row.push(0);
    for x in 0..width {
        let bar = (x as usize * BARS.len()) / width as usize;
        row.extend_from_slice(&BARS[bar]);
    }
    let raw = row.repeat(height as usize);

    // zlib stream with stored blocks.
    let mut z = vec![0x78, 0x01];
    let mut chunks = raw.chunks(65_535).peekable();
    while let Some(block) = chunks.next() {
        z.push(u8::from(chunks.peek().is_none()));
        let len = block.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(block);
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB

    let mut png = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", &z);
    chunk(&mut png, b"IEND", &[]);
    png
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in data {
        a = (a + u32::from(x)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_matches_known_value() {
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
    }
}
