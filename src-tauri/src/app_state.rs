//! Shared service handles (J-01).
//!
//! [`AppState::real`] builds Track B's services over the database in the app data folder:
//! settings, keys, providers, the assistant, sessions, personal context and the live
//! transcript, plus the cloud STT engines. [`AppState::mock`] keeps the contract mocks for
//! development (`--mock` in debug builds), the E2E suite (`VEILR_E2E=1`) and the perf
//! harness (`VEILR_PERF=1`); see [`use_mocks`].

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use veilr_context::{
    AssistantParts, DataPaths, LiveTranscript, SessionParts, SessionTiming, SqlitePersonalService,
    TranscriptStore, VeilrAssistant, VeilrSessionService,
};
use veilr_contract::mock::{
    MockAssistant, MockPersonalService, MockProviderService, MockSecretsService,
    MockSessionService, MockSettingsService, RecordingTranscriptSink,
};
use veilr_contract::{
    AiRunRequest, Assistant, CaptureOpts, Mode, PersonalService, ProviderService, RequestId,
    ResponseSink, ScreenSource, SecretsService, SessionService, Settings, SettingsService,
    SttEngineId, TranscriptSink, UserError,
};
use veilr_contract::{EventSink, SttEngine};
use veilr_llm::{build_client, HttpOptions, LlmProviderService};
use veilr_screen::{OverlayLocator, ScreenCapturer};
use veilr_store::{KeyringSecretsService, SqliteSettingsService, Store};
use veilr_stt_cloud::KeySource;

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
    /// Transcript partials and finals from the STT pipeline (A3-05): persisted, echo
    /// checked and kept for the context window.
    pub transcript: Arc<dyn TranscriptSink>,
    /// Cloud STT engines for the pipeline's registry; empty with mocks (the registry then
    /// uses the contract's scripted engines).
    pub cloud_stt: Vec<Arc<dyn SttEngine>>,
    /// Whether these are the contract mocks.
    pub mocked: bool,
}

/// Folders the real services use.
#[derive(Clone, Debug)]
pub struct Dirs {
    /// App data (`%APPDATA%\com.veilr.app`): the database lives here.
    pub data: PathBuf,
    /// Default export folder (Documents).
    pub export: PathBuf,
    /// Log folder, emptied by "delete all data".
    pub logs: PathBuf,
    /// Whisper models, emptied by "delete all data" when asked.
    pub models: PathBuf,
}

/// How long the panic hook waits for the database writer (REL-004).
const PANIC_FLUSH_TIMEOUT: Duration = Duration::from_millis(1500);

/// Dev flag that starts with the mocks instead of the real services (debug builds).
pub const MOCK_ARG: &str = "--mock";
/// Env var with the same effect as [`MOCK_ARG`] (`VEILR_MOCK=1`), handy with `pnpm tauri dev`.
pub const MOCK_ENV: &str = "VEILR_MOCK";

/// Whether to start with the mocks: in a `perf` run, or in a debug build started with
/// `--mock`, `VEILR_MOCK=1` or `VEILR_E2E=1`. Shipped builds always use the real services.
pub fn use_mocks() -> bool {
    perf::enabled()
        || (cfg!(debug_assertions)
            && (e2e_env()
                || std::env::var(MOCK_ENV).is_ok_and(|v| v == "1")
                || std::env::args().skip(1).any(|a| a == MOCK_ARG)))
}

fn e2e_env() -> bool {
    std::env::var(E2E_ENV).is_ok_and(|v| v == "1")
}

impl AppState {
    /// Track B's real services over the database in `dirs.data`, with Track A's screen
    /// capture (`overlay` says where the panel is, SCR-001). `events` receives every
    /// `CoreEvent` the services send. Also registers the database flush with the panic
    /// hook (REL-004).
    pub async fn real(
        overlay: Arc<dyn OverlayLocator>,
        events: Arc<dyn EventSink>,
        dirs: Dirs,
    ) -> Result<Self, UserError> {
        let capturer = ScreenCapturer::new(overlay);
        let screen: Arc<dyn ScreenSource> = Arc::new(capturer.clone());

        let store = Store::open(&dirs.data, events.clone()).map_err(|e| {
            tracing::error!(dir = %dirs.data.display(), error = %e, "could not open the database");
            UserError::internal(
                "Veilr couldn't open its database, so nothing would be saved. Check that the folder %APPDATA%\\com.veilr.app is writable, then restart Veilr.",
            )
        })?;
        let writer = store.writer().clone();
        crate::panic::register_flush("database", move || {
            let _ = writer.flush(PANIC_FLUSH_TIMEOUT);
        });

        let settings: Arc<SqliteSettingsService> = Arc::new(
            SqliteSettingsService::load(store.writer().clone())
                .await
                .map_err(|e| {
                    tracing::error!(error = %e, "could not load settings");
                    UserError::internal(
                        "Veilr couldn't read its settings. Restart Veilr; if this keeps happening, use Settings → Privacy → Delete all data.",
                    )
                })?,
        );
        let settings_dyn: Arc<dyn SettingsService> = settings.clone();
        let secrets = Arc::new(KeyringSecretsService::default());
        let llm = Arc::new(
            LlmProviderService::new(settings_dyn.clone(), secrets.clone())
                .await?
                .with_event_sink(events.clone()),
        );

        let transcript_store = Arc::new(TranscriptStore::new());
        let sessions = Arc::new(
            VeilrSessionService::open(SessionParts {
                store: store.clone(),
                settings: settings_dyn.clone(),
                secrets: secrets.clone(),
                backend: llm.clone(),
                events: events.clone(),
                transcript: transcript_store.clone(),
                paths: DataPaths {
                    export_dir: dirs.export.clone(),
                    logs_dir: Some(dirs.logs.clone()),
                    models_dir: Some(dirs.models.clone()),
                },
                timing: SessionTiming::default(),
            })
            .await?,
        );
        let personal = Arc::new(SqlitePersonalService::new(store.clone()));
        let assistant = Arc::new(VeilrAssistant::new(AssistantParts {
            settings: settings_dyn.clone(),
            backend: llm.clone(),
            screen: screen.clone(),
            transcript: transcript_store.clone(),
            personal: Some(personal.clone()),
            recorder: Some(Arc::new(store.writer().clone())),
            summaries: Some(sessions.summaries()),
        }));
        let transcript = Arc::new(LiveTranscript::new(
            transcript_store,
            Some(Arc::new(store.writer().clone())),
        ));

        let timeouts = settings_dyn.get().await.timeouts;
        let cloud_stt = build_client(&HttpOptions::from_env().with_timeouts(&timeouts))
            .map_err(|e| e.to_string())
            .and_then(|http| {
                let keys: Arc<dyn KeySource> = secrets.clone();
                veilr_stt_cloud::cloud_engines(keys, http).map_err(|e| e.to_string())
            })
            .unwrap_or_else(|e| {
                // Local transcription still works; cloud engines report "not available".
                tracing::warn!(error = %e, "cloud transcription engines unavailable");
                Vec::new()
            });

        Ok(Self {
            assistant,
            sessions,
            settings: settings_dyn,
            secrets,
            providers: llm,
            personal,
            screen,
            capturer,
            transcript,
            cloud_stt,
            mocked: false,
        })
    }

    /// Real screen capture (`overlay` says where the panel is, SCR-001) with every Track B
    /// service mocked. For development, the E2E suite and the perf harness ([`use_mocks`]).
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
            cloud_stt: Vec::new(),
            mocked: true,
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
pub fn initial_mock_settings() -> Settings {
    let mut settings = Settings::default();
    let e2e = cfg!(debug_assertions) && e2e_env();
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

/// The mock assistant ignores screenshots. With mocks, this wrapper takes them the way the
/// real Assistant does (through the injected [`ScreenSource`]), so the path hotkey →
/// capture → assistant runs end to end, then drops them (SCR-004).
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
