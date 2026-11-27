//! The pixel check behind the capture test (OVL-010, F-OV-07).
//!
//! While the test runs, the panel paints itself solid [`MARKER_RGB`]. A capture through
//! the normal screenshot path then looks inside the overlay's on-screen rectangle:
//!
//! - marker pixels there mean the panel is visible in captures (exclusion off or failed);
//! - an almost entirely pure-black rectangle means the `WDA_MONITOR` fallback (the panel
//!   shows as a black box);
//! - anything else is the desktop behind the panel: the test passes.

use image::RgbaImage;

use crate::{MonitorInfo, PixelRect};

/// The colour the panel paints during the test: magenta, which almost never fills a
/// desktop area by chance.
pub const MARKER_RGB: [u8; 3] = [255, 0, 255];

/// How far (per channel) a pixel may be from [`MARKER_RGB`] and still count as marker.
const MARKER_TOLERANCE: u8 = 40;
/// Pixels at or below this value on every channel count as black.
const BLACK_MAX: u8 = 8;
/// More marker than this fraction of the rectangle fails the test.
pub const MAX_MARKER_FRACTION: f32 = 0.02;
/// At least this fraction of black means a black box (`WDA_MONITOR`).
pub const BLACK_BOX_FRACTION: f32 = 0.95;
/// Inset from the panel edge, physical px, skipping rounded corners and the drop of
/// anti-aliasing at the border.
const INSET_PX: u32 = 12;
/// Sample every n-th pixel on each axis; plenty for a solid fill.
const STEP: u32 = 4;

/// What was found inside the overlay's rectangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Coverage {
    /// Fraction of sampled pixels that are marker-coloured.
    pub marker: f32,
    /// Fraction of sampled pixels that are pure black.
    pub black: f32,
    /// Pixels sampled.
    pub sampled: u32,
}

/// The outcome of the capture test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The panel is absent from the capture.
    Hidden,
    /// The panel's content is visible in the capture.
    Visible,
    /// The panel shows as a black box (`WDA_MONITOR` fallback).
    BlackBox,
    /// The overlay isn't on the captured monitor, so nothing could be checked.
    NotOnMonitor,
}

impl Verdict {
    /// Whether the test passed.
    pub fn passed(self) -> bool {
        self == Verdict::Hidden
    }
}

/// Maps the overlay's desktop rectangle into `frame` pixel coordinates (the frame can be a
/// different size from the monitor's desktop rectangle), clipped to the frame and inset
/// by [`INSET_PX`]. `None` when nothing of the overlay is on this monitor.
pub fn overlay_in_frame(
    monitor: &MonitorInfo,
    frame_w: u32,
    frame_h: u32,
    overlay: PixelRect,
) -> Option<PixelRect> {
    let on = monitor.rect.intersect(&overlay)?;
    let sx = f64::from(frame_w) / f64::from(monitor.rect.width.max(1));
    let sy = f64::from(frame_h) / f64::from(monitor.rect.height.max(1));
    let x0 = (f64::from(on.x - monitor.rect.x) * sx).round() as i64 + i64::from(INSET_PX);
    let y0 = (f64::from(on.y - monitor.rect.y) * sy).round() as i64 + i64::from(INSET_PX);
    let x1 =
        ((on.right() - i64::from(monitor.rect.x)) as f64 * sx).round() as i64 - i64::from(INSET_PX);
    let y1 = ((on.bottom() - i64::from(monitor.rect.y)) as f64 * sy).round() as i64
        - i64::from(INSET_PX);
    let (x1, y1) = (x1.min(i64::from(frame_w)), y1.min(i64::from(frame_h)));
    (x1 > x0 && y1 > y0 && x0 >= 0 && y0 >= 0).then(|| PixelRect {
        x: x0 as i32,
        y: y0 as i32,
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
    })
}

/// Samples `rect` (frame coordinates) of `frame`.
pub fn coverage(frame: &RgbaImage, rect: PixelRect) -> Coverage {
    let near = |a: u8, b: u8| a.abs_diff(b) <= MARKER_TOLERANCE;
    let (mut marker, mut black, mut sampled) = (0u32, 0u32, 0u32);
    let x_end = (rect.right() as u32).min(frame.width());
    let y_end = (rect.bottom() as u32).min(frame.height());
    for y in (rect.y.max(0) as u32..y_end).step_by(STEP as usize) {
        for x in (rect.x.max(0) as u32..x_end).step_by(STEP as usize) {
            let [r, g, b, _] = frame.get_pixel(x, y).0;
            sampled += 1;
            if near(r, MARKER_RGB[0]) && near(g, MARKER_RGB[1]) && near(b, MARKER_RGB[2]) {
                marker += 1;
            } else if r <= BLACK_MAX && g <= BLACK_MAX && b <= BLACK_MAX {
                black += 1;
            }
        }
    }
    let frac = |n: u32| {
        if sampled == 0 {
            0.0
        } else {
            n as f32 / sampled as f32
        }
    };
    Coverage {
        marker: frac(marker),
        black: frac(black),
        sampled,
    }
}

/// Judges a capture: where the overlay was, and what the frame shows there.
pub fn judge(
    monitor: &MonitorInfo,
    frame: &RgbaImage,
    overlay: PixelRect,
) -> (Verdict, Option<Coverage>) {
    let Some(rect) = overlay_in_frame(monitor, frame.width(), frame.height(), overlay) else {
        return (Verdict::NotOnMonitor, None);
    };
    let c = coverage(frame, rect);
    let v = if c.sampled == 0 {
        Verdict::NotOnMonitor
    } else if c.marker > MAX_MARKER_FRACTION {
        Verdict::Visible
    } else if c.black >= BLACK_BOX_FRACTION {
        Verdict::BlackBox
    } else {
        Verdict::Hidden
    };
    (v, Some(c))
}

#[cfg(test)]
mod tests {
    use image::Rgba;

    use super::*;

    fn monitor() -> MonitorInfo {
        MonitorInfo {
            name: "m".into(),
            rect: PixelRect {
                x: -1920,
                y: 0,
                width: 1920,
                height: 1080,
            },
            is_primary: false,
        }
    }

    const PANEL: PixelRect = PixelRect {
        x: -600,
        y: 100,
        width: 420,
        height: 560,
    };

    /// A desktop-like frame with the panel area painted `fill`.
    fn frame_with(fill: Option<[u8; 3]>) -> RgbaImage {
        RgbaImage::from_fn(1920, 1080, |x, y| {
            let in_panel = (1320..1740).contains(&x) && (100..660).contains(&y);
            match (in_panel, fill) {
                (true, Some([r, g, b])) => Rgba([r, g, b, 255]),
                _ => Rgba([(x % 200) as u8 + 30, (y % 150) as u8 + 40, 90, 255]),
            }
        })
    }

    #[test]
    fn hidden_panel_passes() {
        let (v, c) = judge(&monitor(), &frame_with(None), PANEL);
        assert_eq!(v, Verdict::Hidden);
        assert!(v.passed());
        assert!(c.unwrap().sampled > 1000);
    }

    #[test]
    fn visible_marker_fails() {
        let (v, c) = judge(&monitor(), &frame_with(Some([250, 6, 248])), PANEL);
        assert_eq!(v, Verdict::Visible);
        assert!(c.unwrap().marker > 0.95);
    }

    #[test]
    fn black_box_fails() {
        let (v, _) = judge(&monitor(), &frame_with(Some([0, 0, 0])), PANEL);
        assert_eq!(v, Verdict::BlackBox);
        assert!(!v.passed());
    }

    #[test]
    fn overlay_on_another_monitor_is_not_checked() {
        let elsewhere = PixelRect { x: 200, ..PANEL };
        assert_eq!(
            judge(&monitor(), &frame_with(None), elsewhere).0,
            Verdict::NotOnMonitor
        );
    }

    #[test]
    fn frame_scale_differs_from_desktop_rect() {
        // A 2x frame of a monitor reported at 1920x1080.
        let r = overlay_in_frame(&monitor(), 3840, 2160, PANEL).unwrap();
        assert_eq!((r.x, r.y), (2640 + 12, 200 + 12));
        assert_eq!((r.width, r.height), (840 - 24, 1120 - 24));
    }
}
