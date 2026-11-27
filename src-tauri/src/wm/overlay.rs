//! Overlay behaviour: state, show/hide (OVL-006), no-activate show (OVL-005),
//! click-through (OVL-004), move by hotkey (OVL-007), per-monitor placement (OVL-008) and
//! opacity, font size and theme (OVL-009, USA-003, F-OV-08).
//!
//! Window functions here must run on the main (event-loop) thread: Tauri's sync commands,
//! `setup` and global-shortcut handlers all do. [`save_placement`] and
//! [`apply_settings`] are the exceptions; they only touch state and settings.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tauri::{AppHandle, LogicalSize, Manager, PhysicalPosition, WebviewWindow, WindowEvent};
use veilr_contract::{
    AppWindow, CaptureExclusion, CoreEvent, EventSink, MonitorPlacement, OverlayPatch,
    OverlaySettings, OverlayState, UserError,
};
use veilr_screen::{OverlayLocator, PixelRect};

use super::movement::{self, Direction, Rect};
use super::placement::{self, Display};
use super::{capture, spec, window_error};

/// Opacity range (OVL-009).
pub const OPACITY_RANGE: (f32, f32) = (0.4, 1.0);

/// How long the panel must stay put before its placement is saved.
const SAVE_DEBOUNCE: Duration = Duration::from_millis(700);

/// Where the overlay is on the desktop, kept up to date from window events. The screen
/// capturer reads it to find the overlay's monitor (SCR-001).
#[derive(Debug, Default)]
pub struct OverlayGeometry(Mutex<Option<Rect>>);

impl OverlayGeometry {
    /// The overlay's outer rectangle, physical px.
    pub fn get(&self) -> Option<Rect> {
        self.0.lock().ok().and_then(|r| *r)
    }

    fn set(&self, r: Rect) {
        if let Ok(mut cur) = self.0.lock() {
            *cur = Some(r);
        }
    }

    /// Reads the window's current outer rectangle.
    pub fn refresh(&self, w: &WebviewWindow) {
        if let (Ok(p), Ok(s)) = (w.outer_position(), w.outer_size()) {
            self.set(Rect {
                x: p.x,
                y: p.y,
                width: s.width,
                height: s.height,
            });
        }
    }
}

impl OverlayLocator for OverlayGeometry {
    fn overlay_rect(&self) -> Option<PixelRect> {
        self.get().map(|r| PixelRect {
            x: r.x,
            y: r.y,
            width: r.width,
            height: r.height,
        })
    }
}

/// Debounces placement saves: every move or resize bumps the counter, and only the save
/// scheduled by the last one runs.
#[derive(Default)]
pub struct PlacementSaver(AtomicU64);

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

/// The overlay state at launch, from settings: font size and theme, plus opacity and
/// layout (the restored monitor's own values replace these in [`create`]).
pub fn initial_state(overlay: &OverlaySettings) -> OverlayState {
    let (opacity, layout) = placement::initial_look(overlay, None);
    OverlayState {
        opacity,
        layout,
        font_size_px: placement::font_size(overlay.font_size_px),
        theme: overlay.theme,
        ..Default::default()
    }
}

/// Follows a settings change (from the Settings window or anywhere else): opacity,
/// layout, font size and theme that changed in settings are applied to the panel.
/// Fields that didn't change are left alone, so a per-monitor opacity isn't overwritten.
pub fn apply_settings(ctl: &OverlayController, prev: &OverlaySettings, new: &OverlaySettings) {
    ctl.update(|s| {
        if prev.opacity != new.opacity {
            s.opacity = new.opacity.clamp(OPACITY_RANGE.0, OPACITY_RANGE.1);
        }
        if prev.layout != new.layout {
            s.layout = new.layout;
        }
        if prev.font_size_px != new.font_size_px {
            s.font_size_px = placement::font_size(new.font_size_px);
        }
        if prev.theme != new.theme {
            s.theme = new.theme;
        }
    });
}

/// Creates the overlay hidden, applies capture exclusion, restores its saved placement
/// for an attached monitor (or puts it at the top right of the primary monitor, OVL-008),
/// wires window events and then shows it without focus.
pub fn create(
    app: &AppHandle,
    ctl: &OverlayController,
    overlay: &OverlaySettings,
) -> tauri::Result<WebviewWindow> {
    let window = spec::build(app, AppWindow::Overlay)?;

    let status = capture::exclude_window(&window);
    tracing::info!(?status, "overlay capture exclusion");
    ctl.update(|s| s.capture_exclusion = status);
    if let Some(w) = capture::warning(status) {
        ctl.report(w);
    }

    let restored = place(&window, &overlay.placements);
    let (opacity, layout) = placement::initial_look(overlay, restored.as_ref());
    ctl.update(|s| {
        s.opacity = opacity;
        s.layout = layout;
    });
    if let Some(g) = app.try_state::<Arc<OverlayGeometry>>() {
        g.refresh(&window);
    }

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
        // SCR-001 needs to know where the panel is; OVL-008 saves where it was left.
        WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
            if let (Some(w), Some(g)) = (window(app), app.try_state::<Arc<OverlayGeometry>>()) {
                g.refresh(&w);
            }
            schedule_save(app);
        }
        _ => {}
    }
}

fn displays(window: &WebviewWindow) -> Vec<Display> {
    let rect = |pos: PhysicalPosition<i32>, size: tauri::PhysicalSize<u32>| Rect {
        x: pos.x,
        y: pos.y,
        width: size.width,
        height: size.height,
    };
    window
        .available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| Display {
            name: m.name().cloned().unwrap_or_default(),
            rect: rect(*m.position(), *m.size()),
            work_area: rect(m.work_area().position, m.work_area().size),
            scale: m.scale_factor(),
        })
        .collect()
}

/// Restores the most recent saved placement on an attached monitor and returns it, or
/// puts the panel at the top right of the primary monitor and returns `None` (OVL-008).
fn place(window: &WebviewWindow, saved: &[MonitorPlacement]) -> Option<MonitorPlacement> {
    let all = displays(window);
    if let Some((p, d)) = placement::restore(saved, &all) {
        let (min_w, min_h) = spec::OVERLAY_MIN_SIZE;
        let size = LogicalSize::new(
            f64::from(p.width).max(min_w),
            f64::from(p.height).max(min_h),
        );
        let _ = window.set_size(size);
        let physical: tauri::PhysicalSize<u32> = size.to_physical(d.scale);
        let (x, y) =
            placement::clamp_position(p.x, p.y, (physical.width, physical.height), d.work_area);
        let _ = window.set_position(PhysicalPosition::new(x, y));
        tracing::info!(monitor = %p.monitor_key, "restored the panel's placement");
        return Some(p.clone());
    }
    place_top_right(window);
    None
}

/// Default position: the top right of the primary monitor's work area.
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

/// Saves the placement once the panel has stayed put for [`SAVE_DEBOUNCE`].
pub fn schedule_save(app: &AppHandle) {
    let Some(saver) = app.try_state::<PlacementSaver>() else {
        return;
    };
    let ticket = saver.0.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(SAVE_DEBOUNCE).await;
        let latest = app
            .try_state::<PlacementSaver>()
            .is_some_and(|s| s.0.load(Ordering::SeqCst) == ticket);
        if latest {
            if let Err(e) = save_placement(&app).await {
                tracing::warn!(error = %e.message, "could not save the panel's placement");
            }
        }
    });
}

/// The placement to save for the panel as it is now: its monitor, position, size, layout
/// and opacity. Reads the window from any thread.
fn current_placement(app: &AppHandle) -> Option<MonitorPlacement> {
    let w = window(app)?;
    let pos = w.outer_position().ok()?;
    let monitor = w.current_monitor().ok().flatten()?;
    let size = w
        .inner_size()
        .ok()?
        .to_logical::<f64>(monitor.scale_factor());
    let state = controller(app)?.get();
    let name = monitor.name().cloned().unwrap_or_default();
    Some(MonitorPlacement {
        monitor_key: placement::monitor_key(&name, monitor.size().width, monitor.size().height),
        x: pos.x,
        y: pos.y,
        width: size.width.round() as u32,
        height: size.height.round() as u32,
        layout: Some(state.layout),
        opacity_pct: Some(placement::opacity_pct(state.opacity)),
    })
}

/// Writes the current placement (and the current opacity and layout, as the new global
/// values) to settings (OVL-008). Async; any thread.
pub async fn save_placement(app: &AppHandle) -> Result<(), UserError> {
    let Some(p) = current_placement(app) else {
        return Ok(());
    };
    let Some(state) = app.try_state::<crate::app_state::AppState>() else {
        return Ok(());
    };
    let settings = state.settings.clone();
    let mut s = settings.get().await;
    let before = s.overlay.clone();
    s.overlay.opacity = placement::opacity_from_pct(p.opacity_pct.unwrap_or(92));
    s.overlay.layout = p.layout.unwrap_or(s.overlay.layout);
    s.overlay.placements = placement::upsert(&s.overlay.placements, p);
    if s.overlay != before {
        settings.set(s).await?;
    }
    Ok(())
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
    let state = c.update(|s| *s = patched(*s, &patch));
    // OVL-008: opacity and layout are remembered for this monitor.
    if patch.opacity.is_some() || patch.layout.is_some() {
        schedule_save(app);
    }
    Ok(state)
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

    #[test]
    fn initial_state_comes_from_settings_clamped() {
        let s = initial_state(&OverlaySettings {
            opacity: 0.2,
            font_size_px: 30,
            theme: veilr_contract::Theme::Light,
            ..OverlaySettings::default()
        });
        assert_eq!(s.opacity, 0.4);
        assert_eq!(s.font_size_px, 20);
        assert_eq!(s.theme, veilr_contract::Theme::Light);
    }

    #[test]
    fn settings_changes_apply_only_what_changed() {
        let sink = Arc::new(RecordingEventSink::default());
        let c = OverlayController::new(
            OverlayState {
                opacity: 0.6, // restored per-monitor value
                ..initial_state(&OverlaySettings::default())
            },
            sink.clone(),
        );
        let prev = OverlaySettings::default();
        let new = OverlaySettings {
            font_size_px: 18,
            theme: veilr_contract::Theme::System,
            ..prev.clone()
        };
        apply_settings(&c, &prev, &new);
        let s = c.get();
        assert_eq!(
            (s.font_size_px, s.theme),
            (18, veilr_contract::Theme::System)
        );
        assert_eq!(
            s.opacity, 0.6,
            "unchanged global opacity must not overwrite it"
        );
        assert_eq!(sink.events().len(), 1);
        assert_eq!(sink.events()[0].payload()["fontSizePx"], 18);

        apply_settings(
            &c,
            &new,
            &OverlaySettings {
                opacity: 1.5,
                ..new.clone()
            },
        );
        assert_eq!(c.get().opacity, 1.0);
    }
}
