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

    #[cfg(target_os = "windows")]
    let builder = match driver_browser_args() {
        Some(args) => builder.additional_browser_args(&args),
        None => builder,
    };

    builder.build()
}

/// Env var msedgedriver sets with the WebView2 flags it needs (remote debugging).
pub const WEBVIEW2_ARGS_ENV: &str = "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS";

/// wry's default WebView2 flags, which an explicit argument list replaces.
pub const WRY_DEFAULT_BROWSER_ARGS: &str =
    "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --autoplay-policy=no-user-gesture-required";

/// Browser flags for E2E runs (A5-04). Some WebView2 runtimes let the flags wry passes in
/// code win over [`WEBVIEW2_ARGS_ENV`], which drops msedgedriver's remote-debugging switch
/// and the session never starts. So in debug builds, when the driver sets the variable,
/// pass its flags ourselves on top of wry's defaults. Release builds never do this.
/// Every window gets the same flags, since they share one WebView2 environment.
fn driver_browser_args() -> Option<String> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let extra = std::env::var(WEBVIEW2_ARGS_ENV).ok()?;
    if extra.trim().is_empty() {
        return None;
    }
    Some(merge_browser_args(WRY_DEFAULT_BROWSER_ARGS, &extra))
}

/// Joins two Chromium flag lists. `--disable-features` lists are merged into one switch
/// (Chromium keeps only the last copy of a repeated switch); other flags are kept once,
/// in order.
pub fn merge_browser_args(base: &str, extra: &str) -> String {
    const DISABLE: &str = "--disable-features=";
    let mut features: Vec<&str> = Vec::new();
    let mut others: Vec<&str> = Vec::new();
    for arg in base.split_whitespace().chain(extra.split_whitespace()) {
        if let Some(list) = arg.strip_prefix(DISABLE) {
            for f in list.split(',').filter(|f| !f.is_empty()) {
                if !features.contains(&f) {
                    features.push(f);
                }
            }
        } else if !others.contains(&arg) {
            others.push(arg);
        }
    }
    let mut out = Vec::with_capacity(others.len() + 1);
    let disable = format!("{DISABLE}{}", features.join(","));
    if !features.is_empty() {
        out.push(disable.as_str());
    }
    out.extend(others);
    out.join(" ")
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
    fn driver_args_merge_disable_features_and_keep_debugging_switch() {
        let merged = merge_browser_args(
            WRY_DEFAULT_BROWSER_ARGS,
            "--disable-features=IgnoreDuplicateNavs,msWebOOUI --remote-debugging-port=0 --disable-sync",
        );
        assert_eq!(
            merged,
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,IgnoreDuplicateNavs \
             --autoplay-policy=no-user-gesture-required --remote-debugging-port=0 --disable-sync"
        );
    }

    #[test]
    fn driver_args_without_extra_are_the_defaults() {
        assert_eq!(
            merge_browser_args(WRY_DEFAULT_BROWSER_ARGS, "  "),
            WRY_DEFAULT_BROWSER_ARGS
        );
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
