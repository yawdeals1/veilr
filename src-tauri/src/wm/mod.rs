//! Window manager: creates Veilr's four windows and owns overlay behaviour
//! (OVL-001 to OVL-007, SRS §5.1).
//!
//! - [`spec`]: size, URL and chrome for each window, and building them.
//! - [`capture`]: capture exclusion with `WDA_EXCLUDEFROMCAPTURE` and fallback.
//! - [`overlay`]: overlay state, show/hide, click-through, focus for Ask.
//! - [`movement`]: move-by-hotkey maths, clamped to the monitor work area.
//! - [`placement`]: per-monitor placement to save and restore (OVL-008).
//! - [`links`]: keeps every window on its bundled pages; links open in the browser (SEC-002).

pub mod capture;
pub mod links;
pub mod movement;
pub mod overlay;
pub mod placement;
pub mod spec;

use tauri::{AppHandle, Manager};
use veilr_contract::{AppWindow, ErrorCode, UserError};

/// Opens (or shows and focuses) a window. The overlay is shown without taking focus.
///
/// Must be called off the main thread (from an async command): on Windows, building a
/// webview window from the main thread inside a command deadlocks in WebView2. The native
/// steps (capture exclusion, show, focus) are then run on the main thread.
pub async fn open(app: AppHandle, which: AppWindow) -> Result<(), UserError> {
    if which == AppWindow::Overlay {
        return on_main_thread(&app, overlay::show).await;
    }

    // OVL-003: Settings, Library and Onboarding are excluded unless the user turned it off.
    let exclude = match app.try_state::<crate::app_state::AppState>() {
        Some(s) => s.settings.get().await.overlay.exclude_settings_from_capture,
        None => true,
    };

    let (window, created) = match app.get_webview_window(which.label()) {
        Some(w) => (w, false),
        None => (spec::build(&app, which).map_err(window_error)?, true),
    };

    on_main_thread(&app, move |_| {
        if created && exclude {
            let status = capture::exclude_window(&window);
            tracing::info!(window = which.label(), ?status, "capture exclusion applied");
        }
        window.show().map_err(window_error)?;
        let _ = window.unminimize();
        window.set_focus().map_err(window_error)
    })
    .await
}

/// Runs `f` on the main (event-loop) thread and waits for its result.
pub async fn on_main_thread<T, F>(app: &AppHandle, f: F) -> Result<T, UserError>
where
    T: Send + 'static,
    F: FnOnce(&AppHandle) -> Result<T, UserError> + Send + 'static,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let _ = tx.send(f(&handle));
    })
    .map_err(window_error)?;
    rx.await
        .map_err(|_| UserError::internal("Veilr is shutting down."))?
}

/// Converts a Tauri window error into a plain-English [`UserError`] (USA-002).
pub fn window_error(e: tauri::Error) -> UserError {
    tracing::warn!(error = %e, "window operation failed");
    UserError::new(
        ErrorCode::Internal,
        "Veilr couldn't open or change that window. Try again, or restart Veilr if it keeps happening.",
    )
}
