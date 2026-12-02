//! Shared service handles. At the join (J-01) the mocks here are swapped for Track B's
//! real services; that swap is the whole join.

use std::sync::Arc;

use async_trait::async_trait;
use veilr_contract::mock::{
    MockAssistant, MockPersonalService, MockProviderService, MockSecretsService,
    MockSessionService, MockSettingsService, RecordingTranscriptSink,
};
use veilr_contract::{
    AiRunRequest, Assistant, CaptureOpts, Mode, PersonalService, ProviderService, RequestId,
    ResponseSink, ScreenSource, SecretsService, SessionService, Settings, SettingsService,
    SttEngineId, TranscriptSink, UserError,
};
use veilr_screen::{OverlayLocator, ScreenCapturer};

use crate::ai::code_capture_opts;
use crate::perf;

/// Every service the shell talks to, behind contract traits.
#[derive(Clone)]
pub struct AppState {
    /// AI requests.
    pub assistant: Arc<dyn Assistant>,
    /// Sessions, library, recovery.
    pub sessions: Arc<dyn SessionService>,
    /// Settings.
    pub settings: Arc<dyn SettingsService>,
    /// API keys.
    pub secrets: Arc<dyn SecretsService>,
    /// Providers and models.
    pub providers: Arc<dyn ProviderService>,
    /// Personal context.
    pub personal: Arc<dyn PersonalService>,
    /// Screenshots, as Track B's Assistant sees them (A4-06). Same capturer as below.
    pub screen: Arc<dyn ScreenSource>,
    /// The concrete capturer, for the Coding help queue and the capture test.
    pub capturer: ScreenCapturer,
    /// Transcript partials and finals from the STT pipeline (A3-05). Track B's sink
    /// (persist, echo check, context window) replaces the recording mock at J.
    pub transcript: Arc<dyn TranscriptSink>,
}

impl AppState {
    /// Real screen capture (`overlay` says where the panel is, SCR-001); every Track B
    /// service mocked until the join.
    pub fn mock(overlay: Arc<dyn OverlayLocator>) -> Self {
        let capturer = ScreenCapturer::new(overlay);
        let screen: Arc<dyn ScreenSource> = Arc::new(capturer.clone());
        Self {
            assistant: Arc::new(ScreenshottingAssistant {
                inner: mock_assistant(),
                screen: screen.clone(),
            }),
            sessions: Arc::new(MockSessionService::new()),
            settings: Arc::new(MockSettingsService::new(initial_mock_settings())),
            secrets: Arc::new(MockSecretsService::default()),
            providers: Arc::new(MockProviderService::default()),
            personal: Arc::new(MockPersonalService::default()),
            screen,
            capturer,
            transcript: RecordingTranscriptSink::new(),
        }
    }
}

/// Env var that seeds the mock settings for the E2E suite (A5-04).
pub const E2E_ENV: &str = "VEILR_E2E";

/// Settings the mock service starts with. Defaults, except in a debug build started with
/// `VEILR_E2E=1`, or a `perf` build started with `VEILR_PERF=1` (A5-05): then both tiers
/// point at a mock provider, so AI hotkeys stream the mock answer instead of showing the
/// setup prompt (HKY-004). Perf mode also picks a cloud STT engine (the pre-join mock),
/// so no whisper model loads (PER-006, PER-007). Shipped builds ignore both variables.
/// Goes away at the join with the mocks.
pub fn initial_mock_settings() -> Settings {
    let mut settings = Settings::default();
    let e2e = cfg!(debug_assertions) && std::env::var(E2E_ENV).is_ok_and(|v| v == "1");
    if e2e || perf::enabled() {
        for tier in [&mut settings.tiers.fast, &mut settings.tiers.smart] {
            tier.provider = Some("mock".into());
            tier.model = "mock-model".into();
        }
        settings.onboarding_complete = true;
    }
    if perf::enabled() && !perf::local_stt() {
        settings.stt.engine = SttEngineId::Deepgram;
    }
    settings
}

/// The contract mock, or in perf mode the long-answer assistant (PER-009).
fn mock_assistant() -> Arc<dyn Assistant> {
    if perf::enabled() {
        Arc::new(perf::LongAnswerAssistant::default())
    } else {
        Arc::new(MockAssistant::default())
    }
}

/// Whether a request carries screenshots: `include_screen` if set, otherwise Assist and
/// Code do (F-AI-02, MOD-005).
pub fn wants_screen(req: &AiRunRequest) -> bool {
    req.include_screen
        .unwrap_or(matches!(req.mode, Mode::Assist | Mode::Code))
}

/// Until the join the mock assistant ignores screenshots. This wrapper takes them the way
/// Track B's Assistant will (B4-07: through the injected [`ScreenSource`]), so the path
/// hotkey → capture → assistant runs end to end with mocks, then drops them (SCR-004).
/// Removed at J-01, when the real Assistant gets [`AppState::screen`].
struct ScreenshottingAssistant {
    inner: Arc<dyn Assistant>,
    screen: Arc<dyn ScreenSource>,
}

#[async_trait]
impl Assistant for ScreenshottingAssistant {
    async fn run(
        &self,
        req: AiRunRequest,
        sink: Arc<dyn ResponseSink>,
    ) -> Result<RequestId, UserError> {
        if wants_screen(&req) {
            let t0 = std::time::Instant::now();
            let shots = if req.mode == Mode::Code {
                self.screen.capture_batch(code_capture_opts()).await?
            } else {
                vec![self.screen.capture(CaptureOpts::default()).await?]
            };
            let bytes: usize = shots.iter().map(|s| s.bytes.len()).sum();
            perf::screenshot(t0.elapsed(), shots.len(), bytes);
            tracing::info!(
                mode = ?req.mode,
                count = shots.len(),
                bytes,
                "screenshots reached the assistant (the mock drops them)"
            );
        }
        self.inner.run(req, sink).await
    }

    fn cancel(&self, id: RequestId) {
        self.inner.cancel(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assist_and_code_take_screenshots_by_default() {
        assert!(wants_screen(&AiRunRequest::new(Mode::Assist)));
        assert!(wants_screen(&AiRunRequest::new(Mode::Code)));
        assert!(!wants_screen(&AiRunRequest::new(Mode::Say)));
        let ask_with_screen = AiRunRequest {
            include_screen: Some(true),
            ..AiRunRequest::new(Mode::Ask)
        };
        assert!(wants_screen(&ask_with_screen));
        let assist_without = AiRunRequest {
            include_screen: Some(false),
            ..AiRunRequest::new(Mode::Assist)
        };
        assert!(!wants_screen(&assist_without));
    }
}
