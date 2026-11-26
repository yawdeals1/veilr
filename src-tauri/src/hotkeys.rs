//! Global hotkeys, dispatched in the Core so they work while the panel is hidden or
//! click-through (HKY-001, HKY-003).
//!
//! Every PRD §7.2 default is registered from `Settings.hotkeys` at startup. AI hotkeys
//! start their request in the Core ([`crate::ai`]); when no provider is configured they
//! show the panel with a setup prompt (HKY-004). Every press is also emitted as
//! `hotkey://action` for UI-side effects such as focusing the Ask input.
//!
//! Pause/resume listening only emits `hotkey://action` until the audio pipeline exists
//! (A2/A3). Live re-registration on settings change is A4-10.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Emitter, Manager, Runtime};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutEvent, ShortcutState};
use veilr_contract::events::names;
use veilr_contract::{HotkeyAction, HotkeyActionEvent, Hotkeys};

use crate::ai;
use crate::wm::movement::{Direction, MOVE_STEP_PX, NUDGE_STEP_PX};
use crate::wm::overlay::{self, OverlayController};

/// What a registered shortcut does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Binding {
    /// The action.
    pub action: HotkeyAction,
    /// Move step in logical px, for move actions.
    pub step_px: Option<f64>,
}

/// Registered shortcut id → binding.
#[derive(Default)]
pub struct HotkeyMap(Mutex<HashMap<u32, Binding>>);

/// The accelerators this build registers, from the user's settings.
pub fn bindings(h: &Hotkeys) -> Vec<(String, Binding)> {
    let plain = |action| Binding {
        action,
        step_px: None,
    };
    let mut out: Vec<(String, Binding)> = [
        (&h.toggle_overlay, HotkeyAction::ToggleOverlay),
        (&h.say, HotkeyAction::Say),
        (&h.assist, HotkeyAction::Assist),
        (&h.ask, HotkeyAction::Ask),
        (&h.recap, HotkeyAction::Recap),
        (&h.code, HotkeyAction::Code),
        (&h.toggle_tier, HotkeyAction::ToggleTier),
        (&h.toggle_listening, HotkeyAction::ToggleListening),
        (&h.toggle_click_through, HotkeyAction::ToggleClickThrough),
        (&h.cancel, HotkeyAction::Cancel),
    ]
    .into_iter()
    .map(|(accel, action)| (accel.clone(), plain(action)))
    .collect();
    let arrows = [
        ("Left", HotkeyAction::MoveLeft),
        ("Right", HotkeyAction::MoveRight),
        ("Up", HotkeyAction::MoveUp),
        ("Down", HotkeyAction::MoveDown),
    ];
    for (modifier, step) in [
        (&h.move_modifier, MOVE_STEP_PX),
        (&h.nudge_modifier, NUDGE_STEP_PX),
    ] {
        for (key, action) in arrows {
            out.push((
                format!("{modifier}+{key}"),
                Binding {
                    action,
                    step_px: Some(step),
                },
            ));
        }
    }
    out
}

/// Registers every binding. Returns the accelerators that couldn't be registered (bad
/// syntax or taken by another app); A4-10 turns those into plain-language messages.
pub fn register<R: Runtime>(app: &AppHandle<R>, hotkeys: &Hotkeys) -> Vec<String> {
    let mut failed = Vec::new();
    let mut map = HashMap::new();
    let gs = app.global_shortcut();
    for (accel, binding) in bindings(hotkeys) {
        let result = accel
            .parse::<Shortcut>()
            .map_err(|e| e.to_string())
            .and_then(|s| gs.register(s).map(|()| s).map_err(|e| e.to_string()));
        match result {
            Ok(s) => {
                map.insert(s.id(), binding);
            }
            Err(e) => {
                tracing::warn!(%accel, error = %e, "hotkey registration failed");
                failed.push(accel);
            }
        }
    }
    if let Some(state) = app.try_state::<HotkeyMap>() {
        if let Ok(mut m) = state.0.lock() {
            *m = map;
        }
    }
    failed
}

/// Global-shortcut plugin callback.
pub fn on_shortcut(app: &AppHandle, shortcut: &Shortcut, event: ShortcutEvent) {
    if event.state() != ShortcutState::Pressed {
        return;
    }
    let binding = app
        .try_state::<HotkeyMap>()
        .and_then(|m| m.0.lock().ok().and_then(|m| m.get(&shortcut.id()).copied()));
    if let Some(b) = binding {
        dispatch(app, b);
    }
}

/// Runs a hotkey action and tells the UI it fired (`hotkey://action`).
pub fn dispatch(app: &AppHandle, b: Binding) {
    let result = match b.action {
        HotkeyAction::ToggleOverlay => overlay::toggle(app),
        HotkeyAction::Ask => overlay::focus_for_input(app),
        HotkeyAction::ToggleClickThrough => overlay::toggle_click_through(app).map(|_| ()),
        HotkeyAction::ToggleTier => {
            if let Some(c) = app.try_state::<Arc<OverlayController>>() {
                c.update(|s| s.tier = s.tier.toggled());
            }
            Ok(())
        }
        HotkeyAction::Cancel => {
            ai::cancel_current(app);
            Ok(())
        }
        // No audio pipeline yet (A2/A3): the press is only emitted below.
        HotkeyAction::ToggleListening => Ok(()),
        a => match (ai::mode_for(a), Direction::from_action(a)) {
            (Some(mode), _) => {
                ai::start_from_hotkey(app, mode);
                Ok(())
            }
            (None, Some(dir)) => overlay::step(app, dir, b.step_px.unwrap_or(MOVE_STEP_PX)),
            (None, None) => Ok(()),
        },
    };
    if let Err(e) = result {
        tracing::warn!(action = ?b.action, error = %e.message, "hotkey action failed");
    }
    let _ = app.emit(names::HOTKEY_ACTION, HotkeyActionEvent { action: b.action });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_bindings_parse_and_are_unique() {
        let b = bindings(&Hotkeys::default());
        let mut ids = std::collections::HashSet::new();
        for (accel, _) in &b {
            let s: Shortcut = accel.parse().unwrap_or_else(|e| panic!("{accel}: {e}"));
            assert!(ids.insert(s.id()), "duplicate shortcut {accel}");
        }
        // 10 actions + 4 arrows x 2 step sizes.
        assert_eq!(b.len(), 18);
    }

    /// HKY-001: every PRD §7.2 action has a binding.
    #[test]
    fn every_action_is_bound() {
        let b = bindings(&Hotkeys::default());
        let bound: std::collections::HashSet<_> = b.iter().map(|(_, b)| b.action).collect();
        for a in [
            HotkeyAction::ToggleOverlay,
            HotkeyAction::Say,
            HotkeyAction::Assist,
            HotkeyAction::Ask,
            HotkeyAction::Recap,
            HotkeyAction::Code,
            HotkeyAction::ToggleTier,
            HotkeyAction::ToggleListening,
            HotkeyAction::ToggleClickThrough,
            HotkeyAction::Cancel,
            HotkeyAction::MoveLeft,
            HotkeyAction::MoveRight,
            HotkeyAction::MoveUp,
            HotkeyAction::MoveDown,
        ] {
            assert!(bound.contains(&a), "{a:?} has no binding");
        }
        let find = |accel: &str| b.iter().find(|(a, _)| a == accel).map(|(_, b)| b.action);
        assert_eq!(find("Ctrl+Enter"), Some(HotkeyAction::Say));
        assert_eq!(find("Ctrl+Shift+X"), Some(HotkeyAction::Cancel));
    }

    #[test]
    fn move_and_nudge_steps() {
        let b = bindings(&Hotkeys::default());
        let find = |accel: &str| b.iter().find(|(a, _)| a == accel).map(|(_, b)| *b);
        let left = find("Ctrl+Left").unwrap();
        assert_eq!(left.action, HotkeyAction::MoveLeft);
        assert_eq!(left.step_px, Some(40.0));
        let nudge = find("Ctrl+Shift+Down").unwrap();
        assert_eq!(nudge.action, HotkeyAction::MoveDown);
        assert_eq!(nudge.step_px, Some(10.0));
    }
}
