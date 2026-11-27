//! Screen capture types (SRS §4.7).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Default longest side of a screenshot after downscaling (SCR-003).
pub const DEFAULT_MAX_SIDE_PX: u32 = 1920;

/// Most screenshots one Coding help request carries: shots queued with the add-screenshot
/// hotkey plus the one taken when the request is sent (SCR-005).
pub const MAX_SHOTS_PER_REQUEST: usize = 4;

/// Which monitor to capture.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum MonitorSel {
    /// The monitor the overlay is on (SCR-001 default).
    #[default]
    Overlay,
    /// The primary monitor.
    Primary,
    /// A monitor by its OS name.
    Named {
        /// Monitor name as reported by the OS.
        name: String,
    },
}

/// Output encoding (SCR-003).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum ImageFormat {
    /// JPEG at the given quality (default 85).
    Jpeg {
        /// 1..=100.
        quality: u8,
    },
    /// Lossless PNG (coding help, keeps text sharp).
    Png,
}

impl Default for ImageFormat {
    fn default() -> Self {
        ImageFormat::Jpeg { quality: 85 }
    }
}

/// Options for one capture.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CaptureOpts {
    /// Monitor to capture.
    pub monitor: MonitorSel,
    /// Longest side after downscaling.
    pub max_side_px: u32,
    /// Encoding.
    pub format: ImageFormat,
}

impl Default for CaptureOpts {
    fn default() -> Self {
        Self {
            monitor: MonitorSel::default(),
            max_side_px: DEFAULT_MAX_SIDE_PX,
            format: ImageFormat::default(),
        }
    }
}

/// An encoded screenshot, held in memory only (SCR-004).
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CapturedImage {
    /// Encoded image bytes.
    pub bytes: Vec<u8>,
    /// MIME type, for example `image/jpeg`.
    pub mime: String,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl std::fmt::Debug for CapturedImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never dump pixel data into logs.
        f.debug_struct("CapturedImage")
            .field("bytes", &format_args!("<{} bytes>", self.bytes.len()))
            .field("mime", &self.mime)
            .field("width", &self.width)
            .field("height", &self.height)
            .finish()
    }
}
