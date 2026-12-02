//! Global hotkeys, dispatched in the Core so they work while the panel is hidden or
//! click-through (HKY-001, HKY-003), and rebinding (HKY-002, F-PR-05).
//!
//! Every PRD §7.2 default is registered from `Settings.hotkeys` at startup. AI hotkeys
//! start their request in the Core ([`crate::ai`]); when no provider is configured they
//! show the panel with a setup prompt (HKY-004). Every press is also emitted as
//! `hotkey://action` for UI-side effects such as focusing the Ask input.
//!
//! Rebinding ([`apply`]) validates the new set first ([`validate`]: syntax, a modifier on
//! every shortcut, no two Veilr actions on one shortcut), then swaps the registrations
//! live. If Windows refuses one (another app owns it), the old set is put back and the
//! user is told which shortcut, in plain language.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Emitter, Manager, Runtime};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutEvent, ShortcutState};
use veilr_contract::events::names;
use veilr_contract::{
    ErrorCode, HotkeyAction, HotkeyActionEvent, Hotkeys, SettingsSection, UserAction, UserError,
};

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

impl Binding {
    /// The name the user sees for this binding, as in Settings → Hotkeys.
    pub fn label(&self) -> &'static str {
        match (self.action, self.step_px) {
            (HotkeyAction::ToggleOverlay, _) => "Show/hide panel",
            (HotkeyAction::Say, _) => "What should I say?",
            (HotkeyAction::Assist, _) => "Smart assist",
            (HotkeyAction::Ask, _) => "Ask anything",
            (HotkeyAction::Recap, _) => "Recap",
            (HotkeyAction::Code, _) => "Coding help",
            (HotkeyAction::ToggleTier, _) => "Fast/Smart model",
            (HotkeyAction::ToggleListening, _) => "Pause/resume listening",
            (HotkeyAction::ToggleClickThrough, _) => "Click-through",
            (HotkeyAction::Cancel, _) => "Cancel response",
            (HotkeyAction::QueueShot, _) => "Add screenshot to coding help",
            (_, Some(step)) if step < MOVE_STEP_PX => "Nudge panel",
            _ => "Move panel",
        }
    }
}

/// Registered shortcut id → binding.
#[derive(Default)]
pub struct HotkeyMap(Mutex<HashMap<u32, Binding>>);

/// The hotkeys currently registered, so a rebind knows what to restore on failure.
#[derive(Default)]
pub struct ActiveHotkeys(Mutex<Option<Hotkeys>>);

impl ActiveHotkeys {
    fn get(&self) -> Option<Hotkeys> {
        self.0.lock().ok().and_then(|h| h.clone())
    }

    fn set(&self, h: Hotkeys) {
        if let Ok(mut cur) = self.0.lock() {
            *cur = Some(h);
        }
    }
}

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
    if let Some(accel) = h.queue_shot.as_ref().filter(|a| !a.trim().is_empty()) {
        out.push((accel.clone(), plain(HotkeyAction::QueueShot)));
    }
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

fn hotkeys_error(message: String) -> UserError {
    UserError {
        code: ErrorCode::Internal,
        message,
        action: Some(UserAction::OpenSettings {
            section: Some(SettingsSection::Hotkeys),
        }),
    }
}

/// Checks a hotkey set before anything is registered (HKY-002): every shortcut parses, has
/// at least one modifier (a bare key would swallow normal typing in every app), the move
/// and nudge modifiers are modifiers only, and no two Veilr actions share a shortcut.
pub fn validate(h: &Hotkeys) -> Result<(), UserError> {
    for (label, m) in [
        ("Move panel", &h.move_modifier),
        ("Nudge panel", &h.nudge_modifier),
    ] {
        let only_modifiers = !m.trim().is_empty()
            && m.split('+').all(|p| {
                matches!(
                    p.trim().to_ascii_lowercase().as_str(),
                    "ctrl"
                        | "control"
                        | "shift"
                        | "alt"
                        | "option"
                        | "super"
                        | "win"
                        | "cmd"
                        | "command"
                        | "commandorcontrol"
                        | "cmdorctrl"
                        | "commandorctrl"
                        | "cmdorcontrol"
                )
            });
        if !only_modifiers {
            return Err(hotkeys_error(format!(
                "\"{m}\" isn't a valid modifier for {label}. Use modifier keys only, such as \
                 Ctrl or Ctrl+Shift; Veilr adds the arrow keys."
            )));
        }
    }

    let mut seen: HashMap<u32, (String, &'static str)> = HashMap::new();
    for (accel, b) in bindings(h) {
        let label = b.label();
        let s: Shortcut = accel.parse().map_err(|_| {
            hotkeys_error(format!(
                "\"{accel}\" isn't a shortcut Veilr understands, so {label} can't use it. Use \
                 one or more of Ctrl, Alt, Shift or Win plus a key, for example Ctrl+Shift+K."
            ))
        })?;
        if s.mods.is_empty() {
            return Err(hotkeys_error(format!(
                "{label} needs Ctrl, Alt, Shift or Win in its shortcut. \"{accel}\" on its own \
                 would stop that key working in every other app."
            )));
        }
        match seen.get(&s.id()) {
            // Move and nudge arrows come in sets of four; report the set once.
            Some((_, other)) if *other == label => {}
            Some((first, other)) => {
                return Err(hotkeys_error(format!(
                    "{other} and {label} both use {first}. Give each action its own shortcut."
                )));
            }
            None => {
                seen.insert(s.id(), (accel, label));
            }
        }
    }
    Ok(())
}

/// The plain-language error for shortcuts Windows wouldn't register, or `None` if all
/// registered. Usually another app already owns them.
pub fn registration_error(failed: &[(String, Binding)]) -> Option<UserError> {
    let first = failed.first()?;
    let list = |items: &[(String, Binding)]| {
        items
            .iter()
            .map(|(a, b)| format!("{a} ({})", b.label()))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let message = if failed.len() == 1 {
        format!(
            "Veilr couldn't use {} for {}: another app is probably using it already. Pick a \
             different shortcut in Settings → Hotkeys, or close the other app.",
            first.0,
            first.1.label()
        )
    } else {
        format!(
            "Veilr couldn't use these shortcuts: {}. Another app is probably using them \
             already. Pick different shortcuts in Settings → Hotkeys.",
            list(failed)
        )
    };
    Some(hotkeys_error(message))
}

/// Registers every binding, replacing the current map. Returns the ones that couldn't be
/// registered (bad syntax or taken by another app).
pub fn register<R: Runtime>(app: &AppHandle<R>, hotkeys: &Hotkeys) -> Vec<(String, Binding)> {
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
                failed.push((accel, binding));
            }
        }
    }
    if let Some(state) = app.try_state::<HotkeyMap>() {
        if let Ok(mut m) = state.0.lock() {
            *m = map;
        }
    }
    if let Some(active) = app.try_state::<ActiveHotkeys>() {
        active.set(hotkeys.clone());
    }
    failed
}

/// Startup registration: registers what it can and tells the user about the rest.
pub fn register_initial(app: &AppHandle, hotkeys: &Hotkeys) {
    let failed = register(app, hotkeys);
    if let Some(e) = registration_error(&failed) {
        crate::ai::report(app, e);
    }
}

/// Rebinds live (HKY-002): validates `new`, swaps the registrations, and on an OS refusal
/// restores the previous set and returns the plain-language error. A no-op when `new` is
/// what is registered already. Any thread.
pub fn apply(app: &AppHandle, new: &Hotkeys) -> Result<(), UserError> {
    let old = app.try_state::<ActiveHotkeys>().and_then(|a| a.get());
    if old.as_ref() == Some(new) {
        return Ok(());
    }
    validate(new)?;
    let gs = app.global_shortcut();
    if let Err(e) = gs.unregister_all() {
        tracing::warn!(error = %e, "could not unregister hotkeys before rebinding");
    }
    let failed = register(app, new);
    let Some(err) = registration_error(&failed) else {
        tracing::info!("hotkeys rebound");
        return Ok(());
    };
    let _ = gs.unregister_all();
    if let Some(old) = old {
        let still_failed = register(app, &old);
        if !still_failed.is_empty() {
            tracing::warn!(
                n = still_failed.len(),
                "could not restore every previous hotkey"
            );
        }
    }
    Err(err)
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
        crate::perf::hotkey(b.action);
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
        HotkeyAction::ToggleListening => {
            crate::audio::toggle_paused(app);
            Ok(())
        }
        HotkeyAction::QueueShot => {
            ai::queue_screenshot(app);
            Ok(())
        }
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
        // 11 actions + 4 arrows x 2 step sizes.
        assert_eq!(b.len(), 19);
        assert!(validate(&Hotkeys::default()).is_ok());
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
            HotkeyAction::QueueShot,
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
        assert_eq!(left.label(), "Move panel");
        let nudge = find("Ctrl+Shift+Down").unwrap();
        assert_eq!(nudge.action, HotkeyAction::MoveDown);
        assert_eq!(nudge.step_px, Some(10.0));
        assert_eq!(nudge.label(), "Nudge panel");
    }

    #[test]
    fn queue_shot_can_be_turned_off() {
        let h = Hotkeys {
            queue_shot: None,
            ..Hotkeys::default()
        };
        assert!(bindings(&h)
            .iter()
            .all(|(_, b)| b.action != HotkeyAction::QueueShot));
        assert!(validate(&h).is_ok());
    }

    fn err(h: Hotkeys) -> String {
        let e = validate(&h).unwrap_err();
        assert_eq!(
            e.action,
            Some(UserAction::OpenSettings {
                section: Some(SettingsSection::Hotkeys)
            })
        );
        e.message
    }

    #[test]
    fn conflicts_between_veilr_hotkeys_are_named() {
        let m = err(Hotkeys {
            recap: "Ctrl+Enter".into(),
            ..Hotkeys::default()
        });
        assert_eq!(
            m,
            "What should I say? and Recap both use Ctrl+Enter. Give each action its own shortcut."
        );
        // Same chord written differently still conflicts.
        let m = err(Hotkeys {
            code: "shift+ctrl+R".into(),
            ..Hotkeys::default()
        });
        assert!(m.starts_with("Recap and Coding help both use"), "{m}");
        // An action on an arrow chord collides with Move panel.
        let m = err(Hotkeys {
            say: "Ctrl+Up".into(),
            ..Hotkeys::default()
        });
        assert!(m.contains("Move panel"), "{m}");
        // Move and nudge on the same modifier.
        let m = err(Hotkeys {
            nudge_modifier: "Ctrl".into(),
            ..Hotkeys::default()
        });
        assert!(m.contains("Move panel and Nudge panel"), "{m}");
    }

    #[test]
    fn bad_syntax_and_bare_keys_are_explained() {
        let m = err(Hotkeys {
            say: "Ctrl+Banana".into(),
            ..Hotkeys::default()
        });
        assert!(m.contains("\"Ctrl+Banana\" isn't a shortcut"), "{m}");
        let m = err(Hotkeys {
            say: "F9".into(),
            ..Hotkeys::default()
        });
        assert!(
            m.starts_with("What should I say? needs Ctrl, Alt, Shift or Win"),
            "{m}"
        );
        let m = err(Hotkeys {
            move_modifier: "Ctrl+K".into(),
            ..Hotkeys::default()
        });
        assert!(m.contains("isn't a valid modifier for Move panel"), "{m}");
    }

    #[test]
    fn os_refusals_are_plain_language() {
        let b = |a| Binding {
            action: a,
            step_px: None,
        };
        assert!(registration_error(&[]).is_none());
        let one = registration_error(&[("Ctrl+Shift+C".into(), b(HotkeyAction::Code))]).unwrap();
        assert!(
            one.message
                .starts_with("Veilr couldn't use Ctrl+Shift+C for Coding help: another app"),
            "{}",
            one.message
        );
        let two = registration_error(&[
            ("Ctrl+Shift+C".into(), b(HotkeyAction::Code)),
            ("Ctrl+Shift+R".into(), b(HotkeyAction::Recap)),
        ])
        .unwrap();
        assert!(two
            .message
            .contains("Ctrl+Shift+C (Coding help), Ctrl+Shift+R (Recap)"));
    }
}
