//! The capture test (OVL-010, F-OV-07): does the panel show up in screenshots?
//!
//! 1. Show the panel (without focus) if it is hidden, and have it paint itself solid
//!    magenta ([`veilr_screen::analyze::MARKER_RGB`]) for a moment.
//! 2. Capture its monitor through the same path Assist uses ([`veilr_screen::ScreenCapturer`]).
//! 3. Look for the marker inside the panel's on-screen rectangle
//!    ([`veilr_screen::analyze::judge`]); restore the panel and return a thumbnail.
//!
//! With `WDA_EXCLUDEFROMCAPTURE` working the capture shows the desktop behind the panel and
//! the test passes. With exclusion off it shows the marker; with the `WDA_MONITOR` fallback
//! a black box. Both fail.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use tauri::{AppHandle, Manager};
use veilr_contract::{AppWindow, CaptureTestResult, ImageFormat, MonitorSel, UserError};
use veilr_screen::analyze::{self, Verdict};
use veilr_screen::encode;

use crate::app_state::AppState;
use crate::wm::{self, overlay::OverlayGeometry};

/// Long enough for the webview to paint the marker and DWM to compose it.
const PAINT_WAIT: Duration = Duration::from_millis(300);
/// Thumbnail size (longest side, px) and quality.
const THUMB_SIDE: u32 = 480;
const THUMB_QUALITY: u8 = 70;

/// Script toggling the marker; the overlay's CSS paints it (`html[data-capture-test]`).
fn marker_script(on: bool) -> &'static str {
    if on {
        "document.documentElement.setAttribute('data-capture-test', '')"
    } else {
        "document.documentElement.removeAttribute('data-capture-test')"
    }
}

/// Runs the test. Async; call off the main thread.
pub async fn run(app: &AppHandle) -> Result<CaptureTestResult, UserError> {
    let state = app
        .try_state::<AppState>()
        .ok_or_else(|| UserError::internal("Veilr is still starting up."))?
        .inner()
        .clone();
    let window = app
        .get_webview_window(AppWindow::Overlay.label())
        .ok_or_else(|| UserError::internal("The Veilr panel isn't running. Restart Veilr."))?;

    let was_visible = window.is_visible().unwrap_or(false);
    if !was_visible {
        wm::on_main_thread(app, wm::overlay::show).await?;
    }
    window.eval(marker_script(true)).map_err(wm::window_error)?;
    tokio::time::sleep(PAINT_WAIT).await;

    let grabbed = state.capturer.grab(MonitorSel::Overlay).await;

    // Restore the panel whatever happened.
    if let Err(e) = window.eval(marker_script(false)) {
        tracing::warn!(error = %e, "could not clear the capture-test marker");
    }
    if !was_visible {
        let _ = wm::on_main_thread(app, wm::overlay::hide).await;
    }

    let (monitor, frame) = grabbed?;
    let overlay = app
        .try_state::<Arc<OverlayGeometry>>()
        .and_then(|g| g.get())
        .map(|r| veilr_screen::PixelRect {
            x: r.x,
            y: r.y,
            width: r.width,
            height: r.height,
        })
        .ok_or_else(|| UserError::internal("Veilr couldn't tell where the panel is. Try again."))?;
    let (verdict, coverage) = analyze::judge(&monitor, &frame, overlay);
    tracing::info!(?verdict, ?coverage, monitor = %monitor.name, "capture test");

    let thumb = tauri::async_runtime::spawn_blocking(move || {
        encode::encode(
            &frame,
            THUMB_SIDE,
            ImageFormat::Jpeg {
                quality: THUMB_QUALITY,
            },
        )
    })
    .await
    .map_err(|_| UserError::internal("The capture test was interrupted. Try again."))??;

    if verdict == Verdict::NotOnMonitor {
        return Err(UserError::internal(
            "Veilr couldn't find the panel on its monitor during the test. Move the panel \
             fully onto one screen and try again.",
        ));
    }
    Ok(CaptureTestResult {
        passed: verdict.passed(),
        thumbnail_b64: base64::engine::general_purpose::STANDARD.encode(&thumb.bytes),
    })
}

/// Debug builds only: `VEILR_CAPTURE_TEST_ON_START=1` runs the test once after launch and
/// logs the verdict, so it can be checked on a machine without clicking through Settings.
/// Combine with `VEILR_FORCE_CAPTURE_FALLBACK=fail` to see it fail.
pub fn maybe_run_on_start(app: &AppHandle) {
    if !cfg!(debug_assertions) || std::env::var("VEILR_CAPTURE_TEST_ON_START").as_deref() != Ok("1")
    {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // Let the panel load and paint first.
        tokio::time::sleep(Duration::from_secs(3)).await;
        match run(&app).await {
            Ok(r) => tracing::info!(
                passed = r.passed,
                thumbnail_bytes = r.thumbnail_b64.len(),
                "capture test on start"
            ),
            Err(e) => tracing::warn!(error = %e.message, "capture test on start failed to run"),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_script_matches_the_overlay_css() {
        let css = include_str!("../../src/windows/overlay/overlay.css");
        assert!(css.contains("html[data-capture-test]"));
        assert!(
            css.contains("rgb(255 0 255)"),
            "marker colour must match MARKER_RGB"
        );
        assert_eq!(analyze::MARKER_RGB, [255, 0, 255]);
        assert!(marker_script(true).contains("data-capture-test"));
        assert!(marker_script(false).contains("removeAttribute"));
    }
}
