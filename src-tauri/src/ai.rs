//! AI actions started from global hotkeys (HKY-003, HKY-004).
//!
//! The Core, not the UI, starts Say, Assist, Recap and Code when their hotkey fires, so
//! they work while the panel is hidden or click-through. When the tier the action would
//! use has no provider or model, the panel is shown with the "Add an AI provider" setup
//! prompt (an `error://user` with [`ErrorCode::NotConfigured`]) instead of failing
//! silently.
//!
//! Until A4-08 there is no per-request `ipc::Channel` for a request the Core started, so
//! [`HotkeyResponseSink`] only tracks the request (for the Cancel hotkey) and surfaces
//! errors. Routing the streamed text into the panel is part of A4-08.

use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Manager};
use veilr_contract::{
    AiRunRequest, CoreEvent, EventSink, HotkeyAction, Mode, RequestId, ResponseEvent, ResponseSink,
    Settings, Tier, UserError,
};

use crate::app_state::AppState;
use crate::events::TauriEventSink;
use crate::wm::{self, overlay::OverlayController};

/// The request the last AI hotkey started, so the Cancel hotkey can stop it.
#[derive(Default)]
pub struct HotkeyRequests(Mutex<Option<RequestId>>);

impl HotkeyRequests {
    fn set(&self, id: Option<RequestId>) {
        if let Ok(mut cur) = self.0.lock() {
            *cur = id;
        }
    }

    fn take(&self) -> Option<RequestId> {
        self.0.lock().ok().and_then(|mut cur| cur.take())
    }

    /// Clears the slot only if it still holds `id` (a newer request may have replaced it).
    fn finish(&self, id: RequestId) {
        if let Ok(mut cur) = self.0.lock() {
            if *cur == Some(id) {
                *cur = None;
            }
        }
    }
}

/// The mode an AI hotkey runs, or `None` for hotkeys that don't call the assistant.
/// Ask isn't here: its hotkey only focuses the input, and the request starts on submit.
pub fn mode_for(action: HotkeyAction) -> Option<Mode> {
    match action {
        HotkeyAction::Say => Some(Mode::Say),
        HotkeyAction::Assist => Some(Mode::Assist),
        HotkeyAction::Recap => Some(Mode::Recap),
        HotkeyAction::Code => Some(Mode::Code),
        _ => None,
    }
}

/// The tier a hotkey-started request uses: Code uses the coding tier (MOD-005), every
/// other mode the tier shown in the panel header (toggled with Ctrl+Shift+M).
pub fn tier_for(mode: Mode, panel_tier: Tier, settings: &Settings) -> Tier {
    match mode {
        Mode::Code => settings.coding.tier,
        _ => panel_tier,
    }
}

/// Builds the request for an AI hotkey, or the setup-prompt error when the tier it needs
/// isn't configured (HKY-004).
pub fn request_for(
    mode: Mode,
    panel_tier: Tier,
    settings: &Settings,
) -> Result<AiRunRequest, UserError> {
    let tier = tier_for(mode, panel_tier, settings);
    if !settings.tier(tier).is_configured() {
        return Err(UserError::not_configured());
    }
    Ok(AiRunRequest {
        tier: Some(tier),
        ..AiRunRequest::new(mode)
    })
}

/// Starts the AI action for `mode` in the background. Must be called from the main
/// thread (a shortcut handler); the work itself runs on the async runtime.
pub fn start_from_hotkey(app: &AppHandle, mode: Mode) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = run(&app, mode).await {
            report(&app, e);
        }
    });
}

async fn run(app: &AppHandle, mode: Mode) -> Result<(), UserError> {
    let state = app
        .try_state::<AppState>()
        .ok_or_else(|| UserError::internal("Veilr is still starting up."))?
        .inner()
        .clone();
    let panel_tier = app
        .try_state::<Arc<OverlayController>>()
        .map(|c| c.get().tier)
        .unwrap_or_default();
    let settings = state.settings.get().await;

    let req = match request_for(mode, panel_tier, &settings) {
        Ok(req) => req,
        Err(setup_prompt) => {
            // HKY-004: bring the panel up (without focus) so the prompt is seen.
            wm::on_main_thread(app, wm::overlay::show).await?;
            report(app, setup_prompt);
            return Ok(());
        }
    };

    let requests = app.state::<HotkeyRequests>();
    // A new AI hotkey replaces the previous answer (LLM-005); the assistant cancels it too.
    if let Some(prev) = requests.take() {
        state.assistant.cancel(prev);
    }
    let sink = Arc::new(HotkeyResponseSink::new(app.clone()));
    let id = state.assistant.run(req, sink).await?;
    requests.set(Some(id));
    Ok(())
}

/// Cancels the request the last AI hotkey started, if it is still running (LLM-004).
pub fn cancel_current(app: &AppHandle) {
    let Some(id) = app.try_state::<HotkeyRequests>().and_then(|r| r.take()) else {
        return;
    };
    if let Some(state) = app.try_state::<AppState>() {
        state.assistant.cancel(id);
    }
}

fn report(app: &AppHandle, e: UserError) {
    TauriEventSink::new(app.clone()).emit(CoreEvent::UserError(e));
}

/// Response sink for a hotkey-started request: clears the Cancel slot when the request
/// ends and turns a failure into an `error://user`, so it is never silent. Response text
/// is not logged (it can contain transcript or personal context).
pub struct HotkeyResponseSink {
    app: AppHandle,
    /// This request's id, from its `Started` event.
    id: Mutex<Option<RequestId>>,
}

impl HotkeyResponseSink {
    fn new(app: AppHandle) -> Self {
        Self {
            app,
            id: Mutex::new(None),
        }
    }
}

impl ResponseSink for HotkeyResponseSink {
    fn send(&self, ev: ResponseEvent) {
        match &ev {
            ResponseEvent::Started {
                request_id,
                mode,
                tier,
                ..
            } => {
                tracing::debug!(%request_id, ?mode, ?tier, "hotkey request started");
                if let Ok(mut id) = self.id.lock() {
                    *id = Some(*request_id);
                }
            }
            ResponseEvent::Error { code, message } => {
                report(&self.app, UserError::new(*code, message.clone()));
            }
            _ => {}
        }
        if ev.is_terminal() {
            let id = self.id.lock().ok().and_then(|id| *id);
            if let (Some(id), Some(r)) = (id, self.app.try_state::<HotkeyRequests>()) {
                r.finish(id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use veilr_contract::{ErrorCode, TierConfig};

    use super::*;

    fn configured() -> TierConfig {
        TierConfig {
            provider: Some("opencode_go".into()),
            model: "mock-model".into(),
            ..TierConfig::default()
        }
    }

    #[test]
    fn only_say_assist_recap_code_call_the_assistant() {
        assert_eq!(mode_for(HotkeyAction::Say), Some(Mode::Say));
        assert_eq!(mode_for(HotkeyAction::Assist), Some(Mode::Assist));
        assert_eq!(mode_for(HotkeyAction::Recap), Some(Mode::Recap));
        assert_eq!(mode_for(HotkeyAction::Code), Some(Mode::Code));
        for a in [
            HotkeyAction::Ask,
            HotkeyAction::ToggleOverlay,
            HotkeyAction::ToggleTier,
            HotkeyAction::Cancel,
            HotkeyAction::MoveLeft,
        ] {
            assert_eq!(mode_for(a), None, "{a:?}");
        }
    }

    #[test]
    fn unconfigured_tier_gives_the_setup_prompt() {
        let e = request_for(Mode::Say, Tier::Fast, &Settings::default()).unwrap_err();
        assert_eq!(e.code, ErrorCode::NotConfigured);
        assert!(e.action.is_some(), "setup prompt must offer Open settings");
    }

    #[test]
    fn uses_panel_tier_and_coding_tier_for_code() {
        let mut s = Settings::default();
        s.tiers.smart = configured();
        // Fast isn't configured, so Say on Fast still prompts...
        assert!(request_for(Mode::Say, Tier::Fast, &s).is_err());
        // ...but Say on Smart and Code (Smart by default) run.
        let r = request_for(Mode::Say, Tier::Smart, &s).unwrap();
        assert_eq!((r.mode, r.tier), (Mode::Say, Some(Tier::Smart)));
        let r = request_for(Mode::Code, Tier::Fast, &s).unwrap();
        assert_eq!((r.mode, r.tier), (Mode::Code, Some(Tier::Smart)));
    }

    #[test]
    fn finish_only_clears_the_matching_request() {
        let r = HotkeyRequests::default();
        let (a, b) = (RequestId::new(), RequestId::new());
        r.set(Some(b));
        r.finish(a);
        assert_eq!(r.take(), Some(b));
        r.set(Some(a));
        r.finish(a);
        assert_eq!(r.take(), None);
    }
}
