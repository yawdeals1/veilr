//! Overlay behaviour: state, show/hide (OVL-006), no-activate show (OVL-005),
//! click-through (OVL-004) and move by hotkey (OVL-007).
//!
//! Every function here must run on the main (event-loop) thread: Tauri's sync commands,
//! `setup` and global-shortcut handlers all do.

use std::sync::{Arc, Mutex, MutexGuard};

use tauri::{AppHandle, Manager, PhysicalPosition, WebviewWindow, WindowEvent};
use veilr_contract::{
    AppWindow, CaptureExclusion, CoreEvent, EventSink, OverlayPatch, OverlayState, UserError,
};

use super::movement::{self, Direction, Rect};
use super::{capture, spec, window_error};

/// Opacity range (OVL-009).
pub const OPACITY_RANGE: (f32, f32) = (0.4, 1.0);

/// Owns the overlay's [`OverlayState`] and tells the UI when it changes.
pub struct OverlayController {
    state: Mutex<OverlayState>,
    events: Arc<dyn EventSink>,
}

impl OverlayController {
    /// A controller starting from `initial`, emitting `state://overlay` through `events`.
    pub fn new(initial: OverlayState, events: Arc<dyn EventSink>) -> Self {
        Self {
            state: Mutex::new(initial),
            events,
        }
    }

    /// Current state.
    pub fn get(&self) -> OverlayState {
        *self.lock()
    }

    /// Applies `f` and emits `state://overlay` if anything changed. Returns the new state.
    pub fn update(&self, f: impl FnOnce(&mut OverlayState)) -> OverlayState {
        let (before, after) = {
            let mut s = self.lock();
            let before = *s;
            f(&mut s);
            (before, *s)
        };
        if before != after {
            self.events.emit(CoreEvent::Overlay(after));
        }
        after
    }

    /// Emits a user-facing error.
    pub fn report(&self, error: UserError) {
        self.events.emit(CoreEvent::UserError(error));
    }

    fn lock(&self) -> MutexGuard<'_, OverlayState> {
        // The state is plain data; a panic mid-update can't leave it inconsistent.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Applies an `overlay_set` patch to the state (click-through is applied to the window
/// separately by [`apply_patch`]).
pub fn patched(mut s: OverlayState, patch: &OverlayPatch) -> OverlayState {
    if let Some(on) = patch.click_through {
        s.click_through = on;
    }
    if let Some(o) = patch.opacity {
        s.opacity = o.clamp(OPACITY_RANGE.0, OPACITY_RANGE.1);
    }
    if let Some(layout) = patch.layout {
        s.layout = layout;
    }
    s
}

/// Creates the overlay hidden, applies capture exclusion, places it at the top right of
/// the primary monitor's work area, wires hide-on-close and then shows it without focus.
pub fn create(app: &AppHandle, ctl: &OverlayController) -> tauri::Result<WebviewWindow> {
    let window = spec::build(app, AppWindow::Overlay)?;

    let status = capture::exclude_window(&window);
    tracing::info!(?status, "overlay capture exclusion");
    ctl.update(|s| s.capture_exclusion = status);
    if let Some(w) = capture::warning(status) {
        ctl.report(w);
    }

    place_top_right(&window);

    let handle = app.clone();
    window.on_window_event(move |ev| on_event(&handle, ev));

    window.show()?;
    hide_from_taskbar(&window);
    ctl.update(|s| s.visible = true);
    Ok(window)
}

/// OVL-001: no taskbar entry. tao removes the taskbar tab once, at creation, while the
/// window is still hidden; Windows adds it back when the window is shown, so we remove it
/// again after every show.
fn hide_from_taskbar(window: &WebviewWindow) {
    if let Err(e) = window.set_skip_taskbar(true) {
        tracing::warn!(error = %e, "could not remove the overlay's taskbar button");
    }
}

fn on_event(app: &AppHandle, ev: &WindowEvent) {
    match ev {
        // OVL-006: closing hides; the window (and its state and scroll) is kept.
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            if let Err(e) = hide(app) {
                tracing::warn!(error = %e.message, "hide on close failed");
            }
        }
        // OVL-005: once the user leaves the Ask input, go back to never taking focus.
        WindowEvent::Focused(false) => {
            if let Some(w) = window(app) {
                let _ = w.set_focusable(false);
            }
        }
        _ => {}
    }
}

/// First-launch position. Per-monitor persistence replaces this in A4-11.
fn place_top_right(window: &WebviewWindow) {
    let Ok(Some(monitor)) = window.primary_monitor() else {
        return;
    };
    let Ok(size) = window.outer_size() else {
        return;
    };
    let area = monitor.work_area();
    let margin = movement::physical_step(spec::OVERLAY_EDGE_MARGIN, monitor.scale_factor());
    let x = area.position.x + area.size.width as i32 - size.width as i32 - margin;
    let y = area.position.y + margin;
    let _ = window.set_position(PhysicalPosition::new(x.max(area.position.x), y));
}

fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(AppWindow::Overlay.label())
}

fn controller(app: &AppHandle) -> Option<tauri::State<'_, Arc<OverlayController>>> {
    app.try_state::<Arc<OverlayController>>()
}

fn require_window(app: &AppHandle) -> Result<WebviewWindow, UserError> {
    window(app).ok_or_else(|| {
        UserError::internal("The Veilr panel isn't running. Restart Veilr to bring it back.")
    })
}

/// Shows the overlay without taking keyboard focus (OVL-005). Re-applies capture
/// exclusion first, which also covers a native window that was recreated (SRS A.1).
pub fn show(app: &AppHandle) -> Result<(), UserError> {
    let w = require_window(app)?;
    reapply_capture_exclusion(app, &w);
    // Keep WS_EX_NOACTIVATE set so showing never activates the panel.
    w.set_focusable(false).map_err(window_error)?;
    w.show().map_err(window_error)?;
    hide_from_taskbar(&w);
    if let Some(c) = controller(app) {
        c.update(|s| s.visible = true);
    }
    Ok(())
}

/// Hides the overlay without destroying it (OVL-006).
pub fn hide(app: &AppHandle) -> Result<(), UserError> {
    let w = require_window(app)?;
    w.hide().map_err(window_error)?;
    if let Some(c) = controller(app) {
        c.update(|s| s.visible = false);
    }
    Ok(())
}

/// Shows or hides the overlay.
pub fn toggle(app: &AppHandle) -> Result<(), UserError> {
    let visible = window(app)
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);
    if visible {
        hide(app)
    } else {
        show(app)
    }
}

/// Shows the overlay and gives it keyboard focus, for Ask anything (OVL-005). Focus is
/// dropped again on blur (see `on_event`). Click-through is turned off, since the user
/// needs to type into the panel.
pub fn focus_for_input(app: &AppHandle) -> Result<(), UserError> {
    let w = require_window(app)?;
    if controller(app).is_some_and(|c| c.get().click_through) {
        set_click_through(app, false)?;
    }
    show(app)?;
    w.set_focusable(true).map_err(window_error)?;
    w.set_focus().map_err(window_error)?;
    Ok(())
}

/// Turns click-through on or off (OVL-004) and emits `state://overlay`.
pub fn set_click_through(app: &AppHandle, on: bool) -> Result<OverlayState, UserError> {
    require_window(app)?
        .set_ignore_cursor_events(on)
        .map_err(window_error)?;
    Ok(controller(app)
        .map(|c| c.update(|s| s.click_through = on))
        .unwrap_or_default())
}

/// Flips click-through.
pub fn toggle_click_through(app: &AppHandle) -> Result<OverlayState, UserError> {
    let on = controller(app).is_some_and(|c| c.get().click_through);
    set_click_through(app, !on)
}

/// Applies an `overlay_set` patch.
pub fn apply_patch(app: &AppHandle, patch: OverlayPatch) -> Result<OverlayState, UserError> {
    if let Some(on) = patch.click_through {
        set_click_through(app, on)?;
    }
    let c = controller(app).ok_or_else(|| UserError::internal("Veilr is still starting up."))?;
    Ok(c.update(|s| *s = patched(*s, &patch)))
}

/// Moves the overlay one step, clamped to its monitor's work area (OVL-007).
pub fn step(app: &AppHandle, dir: Direction, logical_px: f64) -> Result<(), UserError> {
    let w = require_window(app)?;
    let pos = w.outer_position().map_err(window_error)?;
    let size = w.outer_size().map_err(window_error)?;
    let Some(monitor) = w
        .current_monitor()
        .map_err(window_error)?
        .or_else(|| w.primary_monitor().ok().flatten())
    else {
        return Ok(());
    };
    let area = monitor.work_area();
    let (x, y) = movement::moved(
        Rect {
            x: pos.x,
            y: pos.y,
            width: size.width,
            height: size.height,
        },
        dir,
        movement::physical_step(logical_px, monitor.scale_factor()),
        Rect {
            x: area.position.x,
            y: area.position.y,
            width: area.size.width,
            height: area.size.height,
        },
    );
    if (x, y) != (pos.x, pos.y) {
        w.set_position(PhysicalPosition::new(x, y))
            .map_err(window_error)?;
    }
    Ok(())
}

fn reapply_capture_exclusion(app: &AppHandle, w: &WebviewWindow) {
    let status = capture::exclude_window(w);
    if let Some(c) = controller(app) {
        let before = c.get().capture_exclusion;
        c.update(|s| s.capture_exclusion = status);
        // Warn once per change, not on every show.
        if before != status && before != CaptureExclusion::Unknown {
            if let Some(warn) = capture::warning(status) {
                c.report(warn);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use veilr_contract::mock::RecordingEventSink;
    use veilr_contract::OverlayLayout;

    use super::*;

    #[test]
    fn patch_changes_only_given_fields_and_clamps_opacity() {
        let s = OverlayState {
            opacity: 0.9,
            ..Default::default()
        };
        let p = patched(
            s,
            &OverlayPatch {
                opacity: Some(0.1),
                ..Default::default()
            },
        );
        assert_eq!(p.opacity, 0.4);
        assert!(!p.click_through);
        assert_eq!(p.layout, s.layout);

        let p = patched(
            s,
            &OverlayPatch {
                click_through: Some(true),
                opacity: Some(3.0),
                layout: Some(OverlayLayout::Compact),
            },
        );
        assert!(p.click_through);
        assert_eq!(p.opacity, 1.0);
        assert_eq!(p.layout, OverlayLayout::Compact);
    }

    #[test]
    fn update_emits_state_overlay_only_on_change() {
        let sink = Arc::new(RecordingEventSink::default());
        let c = OverlayController::new(OverlayState::default(), sink.clone());

        c.update(|s| s.click_through = true);
        c.update(|s| s.click_through = true);
        let events = sink.events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].name(), "state://overlay");
        assert_eq!(events[0].payload()["clickThrough"], true);
    }
}
