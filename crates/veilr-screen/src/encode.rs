//! Downscale and encode a captured frame (SCR-003).

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
use image::imageops::{self, FilterType};
use image::{ExtendedColorType, ImageEncoder, RgbImage, RgbaImage};
use veilr_contract::{CapturedImage, ImageFormat};

use crate::CaptureError;

/// Smallest longest side we downscale to, whatever the caller asks for.
const MIN_SIDE_PX: u32 = 16;

/// Size after scaling `(width, height)` so the longest side is at most `max_side`,
/// keeping the aspect ratio. Never upscales.
pub fn downscaled_size(width: u32, height: u32, max_side: u32) -> (u32, u32) {
    let max_side = max_side.max(MIN_SIDE_PX);
    let longest = width.max(height);
    if longest <= max_side || longest == 0 {
        return (width, height);
    }
    let scale = |v: u32| {
        ((u64::from(v) * u64::from(max_side) + u64::from(longest) / 2) / u64::from(longest)).max(1)
            as u32
    };
    (scale(width), scale(height))
}

/// Drops the alpha channel. Screen captures are opaque; JPEG can't carry alpha anyway.
pub fn to_rgb(img: &RgbaImage) -> RgbImage {
    let (w, h) = img.dimensions();
    let mut out = Vec::with_capacity(w as usize * h as usize * 3);
    for px in img.as_raw().chunks_exact(4) {
        out.extend_from_slice(&px[..3]);
    }
    // Length is exactly w * h * 3, so this can't fail.
    RgbImage::from_raw(w, h, out).unwrap_or_else(|| RgbImage::new(w, h))
}

/// Downscales `img` to fit `max_side` and encodes it as `format`. In memory only (SCR-004).
pub fn encode(
    img: &RgbaImage,
    max_side: u32,
    format: ImageFormat,
) -> Result<CapturedImage, CaptureError> {
    let rgb = to_rgb(img);
    let (w, h) = downscaled_size(rgb.width(), rgb.height(), max_side);
    let rgb = if (w, h) == rgb.dimensions() {
        rgb
    } else {
        // Triangle (bilinear) keeps text legible at the usual 1440p/4K → 1920 ratios and is
        // several times faster than Lanczos.
        imageops::resize(&rgb, w, h, FilterType::Triangle)
    };
    encode_rgb(&rgb, format)
}

/// Encodes an RGB image as-is.
pub fn encode_rgb(rgb: &RgbImage, format: ImageFormat) -> Result<CapturedImage, CaptureError> {
    let (w, h) = rgb.dimensions();
    let mut bytes = Vec::with_capacity(w as usize * h as usize / 4);
    let mime = match format {
        ImageFormat::Jpeg { quality } => {
            JpegEncoder::new_with_quality(&mut bytes, quality.clamp(1, 100))
                .write_image(rgb.as_raw(), w, h, ExtendedColorType::Rgb8)
                .map_err(|e| CaptureError::Encode(e.to_string()))?;
            "image/jpeg"
        }
        ImageFormat::Png => {
            // Fast compression: a 1080p screenshot encodes in tens of ms instead of hundreds
            // (PER-008), and the bytes only travel to the provider once.
            PngEncoder::new_with_quality(&mut bytes, CompressionType::Fast, PngFilter::Adaptive)
                .write_image(rgb.as_raw(), w, h, ExtendedColorType::Rgb8)
                .map_err(|e| CaptureError::Encode(e.to_string()))?;
            "image/png"
        }
    };
    Ok(CapturedImage {
        bytes,
        mime: mime.into(),
        width: w,
        height: h,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn longest_side_is_capped_and_aspect_kept() {
        assert_eq!(downscaled_size(1920, 1080, 1920), (1920, 1080));
        assert_eq!(downscaled_size(2560, 1440, 1920), (1920, 1080));
        assert_eq!(downscaled_size(3840, 2160, 1920), (1920, 1080));
        assert_eq!(downscaled_size(1440, 2560, 1920), (1080, 1920));
        assert_eq!(downscaled_size(3440, 1440, 1920), (1920, 804));
        // Never upscales; silly limits are raised to the minimum.
        assert_eq!(downscaled_size(800, 600, 1920), (800, 600));
        assert_eq!(downscaled_size(800, 600, 0), (16, 12));
    }

    fn gradient(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| {
            image::Rgba([(x % 256) as u8, (y % 256) as u8, 128, 255])
        })
    }

    #[test]
    fn jpeg_and_png_round_trip() {
        let img = gradient(400, 300);
        let jpg = encode(&img, 200, ImageFormat::Jpeg { quality: 85 }).unwrap();
        assert_eq!(
            (jpg.mime.as_str(), jpg.width, jpg.height),
            ("image/jpeg", 200, 150)
        );
        assert_eq!(&jpg.bytes[..2], &[0xFF, 0xD8]);
        let back = image::load_from_memory(&jpg.bytes).unwrap();
        assert_eq!((back.width(), back.height()), (200, 150));

        let png = encode(&img, 1920, ImageFormat::Png).unwrap();
        assert_eq!(
            (png.mime.as_str(), png.width, png.height),
            ("image/png", 400, 300)
        );
        let back = image::load_from_memory(&png.bytes).unwrap().to_rgb8();
        // Lossless: pixels survive exactly.
        assert_eq!(back.get_pixel(123, 45).0, [123, 45, 128]);
    }
}
