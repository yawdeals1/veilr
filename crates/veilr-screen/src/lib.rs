//! Screen capture, downscaling and encoding for Veilr (SRS §4.7).
//!
//! **Owner: Track A (Native & Shell).** Only Track A (Native & Shell) edits this crate (see `AGENTS.md`, ownership rules).
//!
//! [`ScreenCapturer`] implements the contract's [`veilr_contract::ScreenSource`]:
//!
//! 1. pick the monitor ([`select`]): the one the overlay is on (SCR-001 default), the
//!    primary one, or one by name;
//! 2. grab it with `xcap`'s GDI path ([`backend`], decision in
//!    `docs/decisions/screen-capture.md`). The overlay uses `WDA_EXCLUDEFROMCAPTURE`, so it
//!    is not in the image and nothing has to be hidden first (SCR-002);
//! 3. downscale so the longest side is at most 1920 px and encode as JPEG 85, or PNG for
//!    coding help ([`encode`], SCR-003).
//!
//! Images live in memory only (SCR-004): nothing in this crate touches the disk. Coding
//! help can queue up to three extra shots before sending ([`queue`], SCR-005).
//! [`analyze`] holds the pixel check behind the capture test (OVL-010).

pub mod analyze;
pub mod backend;
mod capturer;
pub mod encode;
mod error;
pub mod queue;
pub mod select;

pub use capturer::{NoOverlay, OverlayLocator, ScreenCapturer};
pub use error::CaptureError;
pub use select::{MonitorInfo, PixelRect};
