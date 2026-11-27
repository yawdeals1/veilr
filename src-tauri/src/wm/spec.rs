//! Window definitions (OVL-001, SRS §5.1).
//!
//! Windows are built in code rather than in `tauri.conf.json` so the overlay can be
//! created hidden, have capture exclusion applied, and only then be shown. That way it is
//! never visible to a capture, not even for its first frame (OVL-002).

use tauri::{AppHandle, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use veilr_contract::AppWindow;

/// Static description of one window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowSpec {
    /// Which window.
    pub window: AppWindow,
    /// Title (shown in the taskbar for normal windows).
    pub title: &'static str,
    /// Page path relative to the frontend root.
    pub url: &'static str,
    /// Default inner size, logical px.
    pub size: (f64, f64),
    /// Minimum inner size, logical px.
    pub min_size: (f64, f64),
}

/// Overlay default size (SRS §5.1).
pub const OVERLAY_SIZE: (f64, f64) = (420.0, 560.0);
/// Overlay minimum size (SRS §5.1).
pub const OVERLAY_MIN_SIZE: (f64, f64) = (320.0, 200.0);
/// Gap between the overlay and the work-area edge on first launch, logical px.
pub const OVERLAY_EDGE_MARGIN: f64 = 24.0;

/// The spec for a window.
pub fn spec(window: AppWindow) -> WindowSpec {
    match window {
        AppWindow::Overlay => WindowSpec {
            window,
            title: "Veilr",
            url: "src/windows/overlay/index.html",
            size: OVERLAY_SIZE,
            min_size: OVERLAY_MIN_SIZE,
        },
        AppWindow::Settings => WindowSpec {
            window,
            title: "Veilr Settings",
            url: "src/windows/settings/index.html",
            size: (880.0, 640.0),
            min_size: (640.0, 480.0),
        },
        AppWindow::Library => WindowSpec {
            window,
            title: "Veilr Library",
            url: "src/windows/library/index.html",
            size: (960.0, 680.0),
            min_size: (640.0, 480.0),
        },
        AppWindow::Onboarding => WindowSpec {
            window,
            title: "Welcome to Veilr",
            url: "src/windows/onboarding/index.html",
            size: (720.0, 560.0),
            min_size: (600.0, 480.0),
        },
    }
}

/// Builds a window, hidden. The caller applies capture exclusion and then shows it.
pub fn build(app: &AppHandle, window: AppWindow) -> tauri::Result<WebviewWindow> {
    let s = spec(window);
    let builder = WebviewWindowBuilder::new(app, window.label(), WebviewUrl::App(s.url.into()))
        .title(s.title)
        .inner_size(s.size.0, s.size.1)
        .min_inner_size(s.min_size.0, s.min_size.1)
        .visible(false)
        // SEC-002: stay on bundled pages; links open in the default browser.
        .on_navigation(super::links::on_navigation)
        .on_new_window(|url, _features| {
            super::links::on_new_window(&url);
            tauri::webview::NewWindowResponse::Deny
        });

    let builder = if window == AppWindow::Overlay {
        // OVL-001: transparent, frameless, always on top, no taskbar entry, no shadow.
        // OVL-005: never activated on show or click (`focusable(false)` sets
        // WS_EX_NOACTIVATE through tao, so tao keeps it when it rewrites the window styles).
        builder
            .transparent(true)
            .decorations(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .shadow(false)
            .resizable(true)
            .maximizable(false)
            .minimizable(false)
            .focused(false)
            .focusable(false)
    } else {
        builder.center().resizable(true)
    };

    builder.build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_matches_srs_sizes() {
        let s = spec(AppWindow::Overlay);
        assert_eq!(s.size, (420.0, 560.0));
        assert_eq!(s.min_size, (320.0, 200.0));
    }

    #[test]
    fn every_window_has_its_own_page_and_label() {
        let all = [
            AppWindow::Overlay,
            AppWindow::Settings,
            AppWindow::Library,
            AppWindow::Onboarding,
        ];
        for w in all {
            let s = spec(w);
            assert!(s.url.contains(w.label()), "{} -> {}", w.label(), s.url);
            assert!(s.min_size.0 <= s.size.0 && s.min_size.1 <= s.size.1);
            let page = concat!(env!("CARGO_MANIFEST_DIR"), "/../").to_string() + s.url;
            assert!(std::path::Path::new(&page).exists(), "missing page {page}");
        }
    }
}
