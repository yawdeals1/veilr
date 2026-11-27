//! AI actions started from global hotkeys (HKY-003, HKY-004), and the response sinks for
//! every AI request (LLM-003).
//!
//! The Core, not the UI, starts Say, Assist, Recap and Code when their hotkey fires, so
//! they work while the panel is hidden or click-through. When the tier the action would
//! use has no provider or model, the panel is shown with the "Add an AI provider" setup
//! prompt (an `error://user` with [`ErrorCode::NotConfigured`]) instead of failing
//! silently.
//!
//! Requests the UI starts stream into their own `ipc::Channel` ([`ChannelSink`]). Requests
//! a hotkey starts stream into the overlay's attached channel ([`PanelChannel`], set by
//! `ai_attach`). Only the newest hotkey request may write there: a replaced request's
//! late events (its `Cancelled`, say) are dropped, so they can never end the new answer.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tauri::ipc::Channel;
use tauri::{AppHandle, Manager};
use veilr_contract::{
    AiRunRequest, CaptureOpts, CoreEvent, EventSink, HotkeyAction, ImageFormat, Mode, RequestId,
    ResponseEvent, ResponseSink, Settings, Tier, UserError,
};

use crate::app_state::AppState;
use crate::events::TauriEventSink;
use crate::wm::{self, overlay::OverlayController};

/// [`ResponseSink`] over a Tauri `ipc::Channel<ResponseEvent>` (LLM-003).
pub struct ChannelSink(Channel<ResponseEvent>);

impl ChannelSink {
    /// Wraps the channel the UI passed to `ai_run`.
    pub fn new(channel: Channel<ResponseEvent>) -> Self {
        Self(channel)
    }
}

impl ResponseSink for ChannelSink {
    fn send(&self, ev: ResponseEvent) {
        // The webview went away (window reloaded or closed): nothing to deliver to.
        if let Err(e) = self.0.send(ev) {
            tracing::debug!(error = %e, "response channel closed");
        }
    }
}

/// The overlay's channel for hotkey-started requests (`ai_attach`).
#[derive(Default)]
pub struct PanelChannel(Mutex<Option<Channel<ResponseEvent>>>);

impl PanelChannel {
    /// Replaces the attached channel.
    pub fn attach(&self, channel: Channel<ResponseEvent>) {
        if let Ok(mut c) = self.0.lock() {
            *c = Some(channel);
        }
    }

    /// Whether the overlay has attached a channel.
    pub fn is_attached(&self) -> bool {
        self.0.lock().is_ok_and(|c| c.is_some())
    }

    fn send(&self, ev: ResponseEvent) {
        let ch = self.0.lock().ok().and_then(|c| c.clone());
        if let Some(ch) = ch {
            if let Err(e) = ch.send(ev) {
                tracing::debug!(error = %e, "panel channel closed");
            }
        }
    }
}

/// The request the last AI hotkey started, so the Cancel hotkey can stop it, and a
/// generation counter so only the newest hotkey request writes into the panel.
#[derive(Default)]
pub struct HotkeyRequests {
    current: Mutex<Option<RequestId>>,
    generation: AtomicU64,
}

impl HotkeyRequests {
    fn set(&self, id: Option<RequestId>) {
        if let Ok(mut cur) = self.current.lock() {
            *cur = id;
        }
    }

    fn take(&self) -> Option<RequestId> {
        self.current.lock().ok().and_then(|mut cur| cur.take())
    }

    /// Clears the slot only if it still holds `id` (a newer request may have replaced it).
    fn finish(&self, id: RequestId) {
        if let Ok(mut cur) = self.current.lock() {
            if *cur == Some(id) {
                *cur = None;
            }
        }
    }

    /// Starts a new generation; sinks of older ones stop forwarding.
    fn next_generation(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn is_current(&self, generation: u64) -> bool {
        self.generation.load(Ordering::SeqCst) == generation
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

/// Capture options for Coding help screenshots: PNG keeps code sharp (SCR-003).
pub fn code_capture_opts() -> CaptureOpts {
    CaptureOpts {
        format: ImageFormat::Png,
        ..CaptureOpts::default()
    }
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
    // From here on, only this request writes into the panel.
    let generation = requests.next_generation();
    // A new AI hotkey replaces the previous answer (LLM-005); the assistant cancels it too.
    if let Some(prev) = requests.take() {
        state.assistant.cancel(prev);
    }
    let sink = Arc::new(HotkeyResponseSink::new(app.clone(), generation));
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

/// Add-screenshot hotkey (SCR-005): captures the screen into the Coding help queue, sent
/// with the next Code request. Problems (queue full, capture failed) go to the panel.
pub fn queue_screenshot(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let Some(state) = app.try_state::<AppState>().map(|s| s.inner().clone()) else {
            return;
        };
        match state.capturer.queue_shot(code_capture_opts()).await {
            Ok(n) => tracing::info!(queued = n, "screenshot queued for coding help"),
            Err(e) => report(&app, e),
        }
    });
}

/// Sends a user-facing error to every window (`error://user`).
pub fn report(app: &AppHandle, e: UserError) {
    TauriEventSink::new(app.clone()).emit(CoreEvent::UserError(e));
}

/// Response sink for a hotkey-started request: streams into the overlay's attached
/// channel while it is the newest hotkey request, clears the Cancel slot when it ends,
/// and, if no panel is attached, turns a failure into an `error://user` so it is never
/// silent. Response text is not logged (it can contain transcript or personal context).
pub struct HotkeyResponseSink {
    app: AppHandle,
    generation: u64,
    /// This request's id, from its `Started` event.
    id: Mutex<Option<RequestId>>,
}

impl HotkeyResponseSink {
    fn new(app: AppHandle, generation: u64) -> Self {
        Self {
            app,
            generation,
            id: Mutex::new(None),
        }
    }
}

impl ResponseSink for HotkeyResponseSink {
    fn send(&self, ev: ResponseEvent) {
        let requests = self.app.try_state::<HotkeyRequests>();
        let current = requests
            .as_ref()
            .is_some_and(|r| r.is_current(self.generation));
        let panel = self.app.try_state::<PanelChannel>();
        let attached = panel.as_ref().is_some_and(|p| p.is_attached());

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
            ResponseEvent::Error { code, message } if current && !attached => {
                report(&self.app, UserError::new(*code, message.clone()));
            }
            _ => {}
        }
        let terminal = ev.is_terminal();
        if current {
            if let Some(p) = &panel {
                p.send(ev);
            }
        }
        if terminal {
            let id = self.id.lock().ok().and_then(|id| *id);
            if let (Some(id), Some(r)) = (id, requests) {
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
            HotkeyAction::QueueShot,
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

    #[test]
    fn only_the_newest_generation_is_current() {
        let r = HotkeyRequests::default();
        let first = r.next_generation();
        assert!(r.is_current(first));
        let second = r.next_generation();
        assert!(
            !r.is_current(first),
            "a replaced request must stop writing to the panel"
        );
        assert!(r.is_current(second));
    }

    #[test]
    fn code_screenshots_are_png() {
        assert_eq!(code_capture_opts().format, ImageFormat::Png);
        assert_eq!(code_capture_opts().max_side_px, 1920);
    }
}
