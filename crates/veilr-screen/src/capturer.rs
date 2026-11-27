//! [`ScreenCapturer`]: the [`ScreenSource`] the app hands to the Assistant.

use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use image::RgbaImage;
use veilr_contract::{CaptureOpts, CapturedImage, MonitorSel, ScreenSource, UserError};

use crate::backend::{Backend, XcapBackend};
use crate::queue::ShotQueue;
use crate::{encode, select, CaptureError, MonitorInfo, PixelRect};

/// Tells the capturer where the overlay is, so `MonitorSel::Overlay` can pick its monitor
/// (SCR-001). The app shell implements this from the overlay window's position.
pub trait OverlayLocator: Send + Sync {
    /// The overlay's outer rectangle in physical desktop pixels, if known.
    fn overlay_rect(&self) -> Option<PixelRect>;
}

/// No overlay: `MonitorSel::Overlay` captures the primary monitor.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoOverlay;

impl OverlayLocator for NoOverlay {
    fn overlay_rect(&self) -> Option<PixelRect> {
        None
    }
}

struct Inner {
    backend: Arc<dyn Backend>,
    locator: Arc<dyn OverlayLocator>,
    queue: ShotQueue,
}

/// Captures, downscales and encodes screenshots in memory (SCR-001..005). Cheap to clone;
/// clones share the Coding help queue.
#[derive(Clone)]
pub struct ScreenCapturer {
    inner: Arc<Inner>,
}

impl ScreenCapturer {
    /// A capturer using `xcap` (GDI), picking the overlay's monitor through `locator`.
    pub fn new(locator: Arc<dyn OverlayLocator>) -> Self {
        Self::with_backend(Arc::new(XcapBackend), locator)
    }

    /// A capturer on any backend (tests use a fake one).
    pub fn with_backend(backend: Arc<dyn Backend>, locator: Arc<dyn OverlayLocator>) -> Self {
        Self {
            inner: Arc::new(Inner {
                backend,
                locator,
                queue: ShotQueue::default(),
            }),
        }
    }

    /// Where the overlay is right now, as the locator reports it.
    pub fn overlay_rect(&self) -> Option<PixelRect> {
        self.inner.locator.overlay_rect()
    }

    /// Grabs the full-resolution frame of the monitor `sel` names. Blocking.
    pub fn grab_blocking(
        &self,
        sel: &MonitorSel,
    ) -> Result<(MonitorInfo, RgbaImage), CaptureError> {
        let monitors = self.inner.backend.monitors()?;
        let i =
            select::choose(&monitors, sel, self.overlay_rect()).ok_or(CaptureError::NoMonitor)?;
        let monitor = monitors.into_iter().nth(i).ok_or(CaptureError::NoMonitor)?;
        let frame = self.inner.backend.capture(&monitor)?;
        Ok((monitor, frame))
    }

    /// Captures, downscales and encodes one screenshot. Blocking.
    pub fn capture_blocking(&self, opts: &CaptureOpts) -> Result<CapturedImage, CaptureError> {
        let t0 = Instant::now();
        let (monitor, frame) = self.grab_blocking(&opts.monitor)?;
        let grabbed = t0.elapsed();
        let img = encode::encode(&frame, opts.max_side_px, opts.format)?;
        // Sizes and timings only: never pixel data (SCR-004).
        tracing::debug!(
            monitor = %monitor.name,
            src = %format_args!("{}x{}", frame.width(), frame.height()),
            out = %format_args!("{}x{}", img.width, img.height),
            mime = %img.mime,
            bytes = img.bytes.len(),
            grab_ms = grabbed.as_millis() as u64,
            total_ms = t0.elapsed().as_millis() as u64,
            "screenshot taken"
        );
        Ok(img)
    }

    /// Runs blocking capture work off the async runtime.
    async fn blocking<T: Send + 'static>(
        &self,
        f: impl FnOnce(&ScreenCapturer) -> Result<T, CaptureError> + Send + 'static,
    ) -> Result<T, CaptureError> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || f(&this))
            .await
            .map_err(|_| CaptureError::Cancelled)?
    }

    /// Async [`Self::grab_blocking`], for the capture test (OVL-010).
    pub async fn grab(&self, sel: MonitorSel) -> Result<(MonitorInfo, RgbaImage), UserError> {
        Ok(self.blocking(move |c| c.grab_blocking(&sel)).await?)
    }

    /// Takes a screenshot and adds it to the Coding help queue (SCR-005). Returns how many
    /// are queued now. Refuses without capturing when the queue is full.
    pub async fn queue_shot(&self, opts: CaptureOpts) -> Result<usize, UserError> {
        if !self.inner.queue.has_room() {
            return Err(CaptureError::QueueFull.into());
        }
        let shot = self.blocking(move |c| c.capture_blocking(&opts)).await?;
        Ok(self.inner.queue.push(shot)?)
    }

    /// Number of queued shots.
    pub fn queued(&self) -> usize {
        self.inner.queue.len()
    }

    /// Drops every queued shot.
    pub fn clear_queue(&self) {
        self.inner.queue.clear();
    }
}

#[async_trait]
impl ScreenSource for ScreenCapturer {
    async fn capture(&self, opts: CaptureOpts) -> Result<CapturedImage, UserError> {
        Ok(self.blocking(move |c| c.capture_blocking(&opts)).await?)
    }

    /// The queued shots, oldest first, then the current screen. The fresh shot is taken
    /// first, so a failed capture leaves the queue as it was.
    async fn capture_batch(&self, opts: CaptureOpts) -> Result<Vec<CapturedImage>, UserError> {
        let fresh = self.capture(opts).await?;
        let mut shots = self.inner.queue.take();
        shots.push(fresh);
        Ok(shots)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

    use veilr_contract::{ImageFormat, MAX_SHOTS_PER_REQUEST};

    use super::*;

    /// Two monitors; each capture is filled with a grey level that counts up, so tests can
    /// tell shots apart.
    struct Fake {
        n: AtomicU8,
        fail: AtomicBool,
    }

    impl Backend for Fake {
        fn monitors(&self) -> Result<Vec<MonitorInfo>, CaptureError> {
            Ok(vec![
                MonitorInfo {
                    name: "primary".into(),
                    rect: PixelRect {
                        x: 0,
                        y: 0,
                        width: 640,
                        height: 360,
                    },
                    is_primary: true,
                },
                MonitorInfo {
                    name: "left".into(),
                    rect: PixelRect {
                        x: -800,
                        y: 0,
                        width: 800,
                        height: 600,
                    },
                    is_primary: false,
                },
            ])
        }

        fn capture(&self, m: &MonitorInfo) -> Result<RgbaImage, CaptureError> {
            if self.fail.load(Ordering::SeqCst) {
                return Err(CaptureError::Backend("fake".into()));
            }
            let v = self.n.fetch_add(1, Ordering::SeqCst);
            Ok(RgbaImage::from_pixel(
                m.rect.width,
                m.rect.height,
                image::Rgba([v, v, v, 255]),
            ))
        }
    }

    struct At(PixelRect);
    impl OverlayLocator for At {
        fn overlay_rect(&self) -> Option<PixelRect> {
            Some(self.0)
        }
    }

    fn capturer_with(overlay_x: i32) -> (ScreenCapturer, Arc<Fake>) {
        let fake = Arc::new(Fake {
            n: AtomicU8::new(10),
            fail: AtomicBool::new(false),
        });
        let c = ScreenCapturer::with_backend(
            fake.clone(),
            Arc::new(At(PixelRect {
                x: overlay_x,
                y: 10,
                width: 100,
                height: 100,
            })),
        );
        (c, fake)
    }

    fn capturer(overlay_x: i32) -> ScreenCapturer {
        capturer_with(overlay_x).0
    }

    fn png() -> CaptureOpts {
        CaptureOpts {
            format: ImageFormat::Png,
            ..CaptureOpts::default()
        }
    }

    #[tokio::test]
    async fn captures_the_overlay_monitor_downscaled() {
        let c = capturer(-500);
        let img = c
            .capture(CaptureOpts {
                max_side_px: 400,
                ..CaptureOpts::default()
            })
            .await
            .unwrap();
        // The 800x600 "left" monitor, where the overlay is, scaled to 400 wide.
        assert_eq!(
            (img.width, img.height, img.mime.as_str()),
            (400, 300, "image/jpeg")
        );
    }

    #[tokio::test]
    async fn batch_is_queued_shots_then_the_current_screen() {
        let c = capturer(100);
        assert_eq!(c.queue_shot(png()).await.unwrap(), 1);
        assert_eq!(c.queue_shot(png()).await.unwrap(), 2);
        let shots = c.capture_batch(png()).await.unwrap();
        let grey: Vec<u8> = shots
            .iter()
            .map(|s| {
                image::load_from_memory(&s.bytes)
                    .unwrap()
                    .to_rgb8()
                    .get_pixel(0, 0)
                    .0[0]
            })
            .collect();
        assert_eq!(grey, vec![10, 11, 12]);
        assert_eq!(c.queued(), 0);
    }

    #[tokio::test]
    async fn queue_caps_at_four_per_request() {
        let c = capturer(100);
        for _ in 0..MAX_SHOTS_PER_REQUEST - 1 {
            c.queue_shot(png()).await.unwrap();
        }
        let e = c.queue_shot(png()).await.unwrap_err();
        assert!(e.message.contains("Press Coding help"), "{}", e.message);
        assert_eq!(
            c.capture_batch(png()).await.unwrap().len(),
            MAX_SHOTS_PER_REQUEST
        );
    }

    #[tokio::test]
    async fn failed_capture_keeps_the_queue_and_explains() {
        let (c, fake) = capturer_with(100);
        c.queue_shot(png()).await.unwrap();
        fake.fail.store(true, Ordering::SeqCst);
        let e = c.capture_batch(png()).await.unwrap_err();
        assert_eq!(e.code, veilr_contract::ErrorCode::Device);
        assert!(e.message.contains("Try again"));
        assert_eq!(c.queued(), 1);
    }

    #[tokio::test]
    async fn without_an_overlay_the_primary_is_captured() {
        let c = ScreenCapturer::with_backend(
            Arc::new(Fake {
                n: AtomicU8::new(0),
                fail: AtomicBool::new(false),
            }),
            Arc::new(NoOverlay),
        );
        let (m, frame) = c.grab(MonitorSel::Overlay).await.unwrap();
        assert_eq!((m.name.as_str(), frame.width()), ("primary", 640));
    }
}
