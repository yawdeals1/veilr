//! The OS capture layer, behind the [`AudioBackend`] trait (POR-001).
//!
//! On Windows this is WASAPI shared mode ([`crate::backend::wasapi`]); elsewhere every call
//! fails with [`CaptureError::Unsupported`]. Tests drive the engine with fake backends.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use veilr_contract::AudioDevices;

use crate::ring::RingReader;

/// Which source to open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Endpoint {
    /// A capture endpoint (microphone). Default: Windows default communications device.
    Mic,
    /// Loopback on a render endpoint (system audio). Default: Windows default output.
    Loopback,
}

/// Interleaved f32 format a stream delivers into its ring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamFormat {
    /// Frames per second.
    pub sample_rate: u32,
    /// Interleaved channels.
    pub channels: u16,
}

/// Capture-layer failures. Converted to `UserError` by the engine.
#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    /// The selected device id doesn't exist or isn't active.
    #[error("audio device not found")]
    DeviceNotFound,
    /// No device of this kind is available at all.
    #[error("no audio device available")]
    NoDevice,
    /// The OS audio API failed.
    #[error("audio API error: {0}")]
    Os(String),
    /// Capture isn't implemented on this platform.
    #[error("audio capture is only supported on Windows")]
    Unsupported,
}

/// A running capture stream. Its thread fills the ring returned next to it by
/// [`AudioBackend::open`]. Dropping the handle stops the stream.
pub struct CaptureHandle {
    stop: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl CaptureHandle {
    /// Wraps a capture thread that watches `stop` and clears `alive` when it exits.
    pub fn new(stop: Arc<AtomicBool>, alive: Arc<AtomicBool>, thread: JoinHandle<()>) -> Self {
        Self {
            stop,
            alive,
            thread: Some(thread),
        }
    }

    /// False once the stream has ended on its own (device removed, driver error).
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    /// Stops the stream and waits for its thread.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for CaptureHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// An opened stream: its format, the worker end of its ring and the handle that keeps
/// it running.
pub struct OpenedStream {
    /// Endpoint id the stream actually opened (the resolved default when none was asked
    /// for). `None` when the backend can't tell; default-change detection is then off.
    pub device_id: Option<String>,
    /// Format of the samples in `reader`.
    pub format: StreamFormat,
    /// Worker end of the ring.
    pub reader: RingReader,
    /// Keeps the capture thread running.
    pub handle: CaptureHandle,
}

/// Device enumeration and stream opening.
pub trait AudioBackend: Send + Sync {
    /// Active capture and render endpoints.
    fn list_devices(&self) -> Result<AudioDevices, CaptureError>;
    /// Opens `endpoint` on `device_id`, or on the role default when `None`.
    fn open(
        &self,
        endpoint: Endpoint,
        device_id: Option<&str>,
    ) -> Result<OpenedStream, CaptureError>;
    /// Id of the current role default for `endpoint` (AUD-005). The engine polls this to
    /// notice a default-device change. `None` when there is no default or it can't be read.
    fn default_device_id(&self, endpoint: Endpoint) -> Option<String> {
        let _ = endpoint;
        None
    }
}

/// The platform backend.
pub fn platform() -> Arc<dyn AudioBackend> {
    #[cfg(target_os = "windows")]
    {
        Arc::new(wasapi::WasapiBackend)
    }
    #[cfg(not(target_os = "windows"))]
    {
        Arc::new(Unsupported)
    }
}

/// Backend for platforms without capture support.
#[cfg(not(target_os = "windows"))]
struct Unsupported;

#[cfg(not(target_os = "windows"))]
impl AudioBackend for Unsupported {
    fn list_devices(&self) -> Result<AudioDevices, CaptureError> {
        Err(CaptureError::Unsupported)
    }
    fn open(&self, _: Endpoint, _: Option<&str>) -> Result<OpenedStream, CaptureError> {
        Err(CaptureError::Unsupported)
    }
}

#[cfg(target_os = "windows")]
pub mod wasapi;
