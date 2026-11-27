//! PER-008 on real hardware: capture and encode the primary monitor in 300 ms or less.
//!
//! Needs a real display, so it is ignored by default. Run in release, the way Veilr ships:
//!
//! ```powershell
//! cargo test -p veilr-screen --release --test live_capture -- --ignored --nocapture
//! ```
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::sync::Arc;
use std::time::Instant;

use veilr_contract::{CaptureOpts, ImageFormat, MonitorSel};
use veilr_screen::{NoOverlay, ScreenCapturer};

const BUDGET_MS: u128 = 300;

#[test]
#[ignore = "needs a real display; run in release"]
fn capture_and_encode_within_budget() {
    let c = ScreenCapturer::new(Arc::new(NoOverlay));
    for (label, format) in [
        ("jpeg85", ImageFormat::Jpeg { quality: 85 }),
        ("png", ImageFormat::Png),
    ] {
        let opts = CaptureOpts {
            monitor: MonitorSel::Primary,
            format,
            ..CaptureOpts::default()
        };
        // First call pays one-off GDI setup; time the steady state too.
        let mut times = Vec::new();
        let mut last = None;
        for _ in 0..10 {
            let t = Instant::now();
            last = Some(c.capture_blocking(&opts).unwrap());
            times.push(t.elapsed().as_millis());
        }
        let img = last.unwrap();
        times.sort_unstable();
        let (p50, max) = (times[times.len() / 2], times[times.len() - 1]);
        println!(
            "{label}: {}x{} {} KB, p50 {p50} ms, max {max} ms",
            img.width,
            img.height,
            img.bytes.len() / 1024
        );
        assert!(img.width.max(img.height) <= 1920);
        assert!(
            max <= BUDGET_MS,
            "{label} took {max} ms (budget {BUDGET_MS} ms)"
        );
    }
}
