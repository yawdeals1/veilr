//! The OS capture call, behind a trait so the rest is testable without displays
//! (POR-001).

use image::RgbaImage;

use crate::{CaptureError, MonitorInfo, PixelRect};

/// Lists displays and grabs one as RGBA.
pub trait Backend: Send + Sync {
    /// Every attached display.
    fn monitors(&self) -> Result<Vec<MonitorInfo>, CaptureError>;
    /// A full-resolution frame of `monitor`. Blocking.
    fn capture(&self, monitor: &MonitorInfo) -> Result<RgbaImage, CaptureError>;
}

/// `xcap` (GDI `BitBlt`), chosen in `docs/decisions/screen-capture.md`. GDI respects
/// `WDA_EXCLUDEFROMCAPTURE`, so the overlay is never in the frame (SCR-002).
#[derive(Debug, Default, Clone, Copy)]
pub struct XcapBackend;

fn backend_err(e: xcap::XCapError) -> CaptureError {
    CaptureError::Backend(e.to_string())
}

fn info(m: &xcap::Monitor) -> Result<MonitorInfo, CaptureError> {
    Ok(MonitorInfo {
        name: m.name().map_err(backend_err)?,
        rect: PixelRect {
            x: m.x().map_err(backend_err)?,
            y: m.y().map_err(backend_err)?,
            width: m.width().map_err(backend_err)?,
            height: m.height().map_err(backend_err)?,
        },
        is_primary: m.is_primary().map_err(backend_err)?,
    })
}

impl Backend for XcapBackend {
    fn monitors(&self) -> Result<Vec<MonitorInfo>, CaptureError> {
        let all = xcap::Monitor::all().map_err(backend_err)?;
        // A monitor that vanishes mid-enumeration is skipped, not fatal.
        Ok(all.iter().filter_map(|m| info(m).ok()).collect())
    }

    fn capture(&self, monitor: &MonitorInfo) -> Result<RgbaImage, CaptureError> {
        // Look the display up again by its centre point: handles are not kept between
        // calls, so a re-plugged monitor is picked up.
        let r = monitor.rect;
        let cx = (i64::from(r.x) + i64::from(r.width) / 2) as i32;
        let cy = (i64::from(r.y) + i64::from(r.height) / 2) as i32;
        let m = xcap::Monitor::from_point(cx, cy).map_err(backend_err)?;
        m.capture_image().map_err(backend_err)
    }
}
