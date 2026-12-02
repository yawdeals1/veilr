//! System tray icon and menu (OVL-011): Show/Hide panel, Start/End session, Settings,
//! Session library, Launch at startup (F-PR-06), Quit. Left-clicking the icon shows or hides the panel.
//!
//! Session items go through [`SessionService`] (the mock until the join). The Start/End
//! label follows `state://session`, whoever started or ended the session.

use tauri::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Listener, Manager, Wry};
use veilr_contract::events::names;
use veilr_contract::{
    AppWindow, CoreEvent, EventSink, SessionService, SessionSummary, SttEngineId, UserError,
};

use crate::app_state::AppState;
use crate::events::TauriEventSink;
use crate::wm;

/// Menu item ids.
pub mod ids {
    /// Show / hide the panel.
    pub const TOGGLE_PANEL: &str = "toggle_panel";
    /// Start or end a session.
    pub const SESSION: &str = "session";
    /// Open Settings.
    pub const SETTINGS: &str = "settings";
    /// Open the session library.
    pub const LIBRARY: &str = "library";
    /// Launch at startup, a check item (F-PR-06).
    pub const AUTOSTART: &str = "autostart";
    /// Quit Veilr.
    pub const QUIT: &str = "quit";
}

/// The tray's session item, kept so its label can follow the session state.
pub struct TrayMenu {
    session: MenuItem<Wry>,
    autostart: CheckMenuItem<Wry>,
}

/// Label of the session item.
pub fn session_label(active: bool) -> &'static str {
    if active {
        "End session"
    } else {
        "Start session"
    }
}

/// Starts a session if none is active, otherwise ends the active one. Returns the new
/// active session (`None` after ending), which is the `state://session` payload.
pub async fn toggle_session(
    sessions: &dyn SessionService,
    stt: SttEngineId,
) -> Result<Option<SessionSummary>, UserError> {
    match sessions.active().await {
        Some(s) => sessions.end(s.id).await.map(|_| None),
        None => sessions.start(None, stt).await.map(Some),
    }
}

/// Builds the tray icon and menu. Call once, from `setup`. `autostart` is the current
/// `launchAtStartup` setting, shown as the tick on its item.
pub fn create(app: &AppHandle, autostart: bool) -> tauri::Result<TrayIcon> {
    let toggle = MenuItem::with_id(
        app,
        ids::TOGGLE_PANEL,
        "Show/Hide panel",
        true,
        None::<&str>,
    )?;
    let session = MenuItem::with_id(app, ids::SESSION, session_label(false), true, None::<&str>)?;
    let settings = MenuItem::with_id(app, ids::SETTINGS, "Settings", true, None::<&str>)?;
    let library = MenuItem::with_id(app, ids::LIBRARY, "Session library", true, None::<&str>)?;
    let autostart = CheckMenuItem::with_id(
        app,
        ids::AUTOSTART,
        "Launch at startup",
        true,
        autostart,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(app, ids::QUIT, "Quit Veilr", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &toggle,
            &session,
            &PredefinedMenuItem::separator(app)?,
            &settings,
            &library,
            &PredefinedMenuItem::separator(app)?,
            &autostart,
            &quit,
        ],
    )?;

    let mut builder = TrayIconBuilder::with_id("veilr")
        .tooltip("Veilr")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(on_menu_event)
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                if let Err(e) = wm::overlay::toggle(tray.app_handle()) {
                    tracing::warn!(error = %e.message, "tray toggle failed");
                }
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    let tray = builder.build(app)?;

    app.manage(TrayMenu { session, autostart });

    // Keep the Start/End label in step with the session, wherever it changed.
    let handle = app.clone();
    app.listen_any(names::STATE_SESSION, move |ev| {
        let active = ev.payload().trim() != "null";
        set_session_label(&handle, active);
    });

    // A session can already be active at launch (recovery resumes one).
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Some(state) = handle.try_state::<AppState>() {
            let active = state.sessions.active().await.is_some();
            set_session_label(&handle, active);
        }
    });

    Ok(tray)
}

fn set_session_label(app: &AppHandle, active: bool) {
    if let Some(m) = app.try_state::<TrayMenu>() {
        if let Err(e) = m.session.set_text(session_label(active)) {
            tracing::warn!(error = %e, "could not update the tray session label");
        }
    }
}

/// Sets the tick on the "Launch at startup" item.
pub fn set_launch_at_startup(app: &AppHandle, on: bool) {
    if let Some(m) = app.try_state::<TrayMenu>() {
        if let Err(e) = m.autostart.set_checked(on) {
            tracing::warn!(error = %e, "could not update the tray autostart tick");
        }
    }
}

fn on_menu_event(app: &AppHandle, ev: MenuEvent) {
    match ev.id().as_ref() {
        ids::TOGGLE_PANEL => {
            if let Err(e) = wm::overlay::toggle(app) {
                tracing::warn!(error = %e.message, "tray toggle failed");
            }
        }
        ids::SESSION => spawn_session_toggle(app),
        ids::SETTINGS => spawn_open(app, AppWindow::Settings),
        ids::LIBRARY => spawn_open(app, AppWindow::Library),
        ids::AUTOSTART => spawn_autostart_toggle(app),
        // Ending an active session with confirmation on quit (SES-001) arrives with
        // Track B's SessionService at the join.
        ids::QUIT => app.exit(0),
        other => tracing::debug!(id = other, "unknown tray menu item"),
    }
}

/// Window creation must happen off the main thread (see [`wm::open`]).
fn spawn_open(app: &AppHandle, which: AppWindow) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = wm::open(app.clone(), which).await {
            TauriEventSink::new(app).emit(CoreEvent::UserError(e));
        }
    });
}

/// Flips `launchAtStartup` in settings. The settings watcher applies it to Windows and
/// sets the tick, so a change from the Settings window behaves the same way.
fn spawn_autostart_toggle(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let Some(state) = app.try_state::<AppState>().map(|s| s.inner().clone()) else {
            return;
        };
        let mut s = state.settings.get().await;
        s.launch_at_startup = !s.launch_at_startup;
        if let Err(e) = state.settings.set(s).await {
            TauriEventSink::new(app.clone()).emit(CoreEvent::UserError(e));
        }
        // Clicking a check item flips its tick by itself; put it back to the stored value.
        let stored = state.settings.get().await.launch_at_startup;
        set_launch_at_startup(&app, stored);
    });
}

fn spawn_session_toggle(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let Some(state) = app.try_state::<AppState>().map(|s| s.inner().clone()) else {
            return;
        };
        let stt = state.settings.get().await.stt.engine;
        let sink = TauriEventSink::new(app.clone());
        match toggle_session(state.sessions.as_ref(), stt).await {
            Ok(active) => {
                set_session_label(&app, active.is_some());
                sink.emit(CoreEvent::Session(active));
            }
            Err(e) => sink.emit(CoreEvent::UserError(e)),
        }
    });
}

#[cfg(test)]
mod tests {
    use veilr_contract::mock::MockSessionService;
    use veilr_contract::SessionStatus;

    use super::*;

    #[test]
    fn labels() {
        assert_eq!(session_label(false), "Start session");
        assert_eq!(session_label(true), "End session");
    }

    #[tokio::test]
    async fn toggle_starts_then_ends() {
        let svc = MockSessionService::new();
        let started = toggle_session(&svc, SttEngineId::WhisperLocal)
            .await
            .unwrap()
            .expect("first toggle starts a session");
        assert_eq!(started.status, SessionStatus::Active);
        assert!(svc.active().await.is_some());

        let after = toggle_session(&svc, SttEngineId::WhisperLocal)
            .await
            .unwrap();
        assert!(after.is_none(), "second toggle ends it");
        assert!(svc.active().await.is_none());

        let list = svc.list(None, 10, 0).await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].status, SessionStatus::Ended);
    }
}
