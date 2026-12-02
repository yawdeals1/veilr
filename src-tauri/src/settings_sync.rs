//! Follows settings changes live, wherever they come from (the Settings window, the
//! onboarding wizard, the panel saving its placement):
//!
//! - hotkeys are re-registered without a restart (HKY-002); a refusal is reported as
//!   `error://user`;
//! - the panel's opacity, layout, font size and theme follow `overlay.*` (OVL-009,
//!   USA-003, F-OV-08);
//! - launch at startup follows `launchAtStartup` (F-PR-06), and the tray item's tick with it.

use std::sync::Arc;

use tauri::{AppHandle, Manager};

use crate::app_state::AppState;
use crate::wm::overlay::{self, OverlayController};

/// Starts the watcher. Call once, from `setup`, after the overlay exists.
pub fn spawn(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let mut rx = state.settings.subscribe();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut prev = rx.borrow_and_update().clone();
        while rx.changed().await.is_ok() {
            let next = rx.borrow_and_update().clone();
            if next.overlay != prev.overlay {
                if let Some(ctl) = app.try_state::<Arc<OverlayController>>() {
                    overlay::apply_settings(&ctl, &prev.overlay, &next.overlay);
                }
            }
            if next.hotkeys != prev.hotkeys {
                // `settings_set` already registered these; this catches every other writer.
                let (app2, hk) = (app.clone(), next.hotkeys.clone());
                let res =
                    tauri::async_runtime::spawn_blocking(move || crate::hotkeys::apply(&app2, &hk))
                        .await;
                if let Ok(Err(e)) = res {
                    crate::ai::report(&app, e);
                }
            }
            if next.launch_at_startup != prev.launch_at_startup {
                let (app2, on) = (app.clone(), next.launch_at_startup);
                crate::tray::set_launch_at_startup(&app, on);
                let res = tauri::async_runtime::spawn_blocking(move || {
                    crate::autostart::apply(&app2, on)
                })
                .await;
                if let Ok(Err(e)) = res {
                    crate::ai::report(&app, e);
                }
            }
            prev = next;
        }
    });
}
