//! Mic and loopback capture, ring buffers, resampling and VAD for Veilr.
//!
//! **Owner: Track A (Native & Shell).** Only Track A (Native & Shell) edits this crate (see `AGENTS.md`, ownership rules).
//!
//! Pipeline per channel (SRS A.2):
//!
//! ```text
//! WASAPI stream thread â”€â”€(lock-free ring, 2 s)â”€â”€â–¶ worker thread â”€â”€â–¶ FrameSink
//!  mic: shared mode          ring.rs                downmix + rubato    (16 kHz mono f32)
//!  them: loopback            gapfill.rs             RMS â†’ LevelMeter â”€â”€â–¶ audio://levels @ 10 Hz
//! ```
//!
//! [`AudioEngine`] owns both channels, applies device selection and per-channel enable
//! from `AudioSettings`, and emits `state://listening`, `audio://levels` and device errors
//! through the contract's `EventSink`.

// AUD-009: raw audio is never written to disk in a release build. The WAV dump is a
// dev-only feature, and enabling it in a release build is a compile error.
#[cfg(all(feature = "debug-wav", not(debug_assertions)))]
compile_error!("the `debug-wav` feature is for dev builds only; release builds must never write audio (AUD-009)");

pub mod backend;
pub mod convert;
#[cfg(feature = "debug-wav")]
pub mod debug_wav;
pub mod engine;
pub mod gapfill;
pub mod level;
pub mod ring;
pub mod vad;

pub use backend::{platform, AudioBackend, CaptureError, Endpoint, StreamFormat};
pub use engine::{AudioEngine, FrameSink, NullFrameSink};
pub use vad::{FixedWindowConfig, Segmenter, SegmenterSpec, VadConfig};
