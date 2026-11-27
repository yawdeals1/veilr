//! Service traits that cross the track boundary (plan.md §4.2).
//!
//! Track A holds an `Arc<dyn Trait>` for each service in `src-tauri/src/app_state.rs`.
//! Until the join these are the [`crate::mock`] implementations; at J they become
//! Track B's real ones.

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::watch;

use crate::{
    AiRunRequest, CaptureOpts, CapturedImage, Channel, CoreEvent, DocId, ExportOpts, GoUsage,
    ModelInfo, PersonalDoc, PersonalDocKind, ProviderConfig, ProviderInfo, ProviderTestResult,
    RecoveryChoice, RequestId, ResponseEvent, SessionDetail, SessionId, SessionSummary, Settings,
    SttConfig, SttEngineId, SttStream, TranscriptEvent, UserError,
};

/// A speech-to-text engine. Track A implements whisper; Track B implements cloud engines.
#[async_trait]
pub trait SttEngine: Send + Sync {
    /// Engine id, used as the registry key.
    fn id(&self) -> SttEngineId;
    /// Start a streaming session for one channel.
    async fn start(&self, channel: Channel, cfg: SttConfig) -> Result<SttStream, UserError>;
}

/// Takes screenshots. Track A implements, Track B consumes (Assist, Code).
#[async_trait]
pub trait ScreenSource: Send + Sync {
    /// Capture, downscale and encode one screenshot, in memory only (SCR-004).
    async fn capture(&self, opts: CaptureOpts) -> Result<CapturedImage, UserError>;

    /// Every screenshot for one request (Coding help, SCR-005): the shots the user queued
    /// with the add-screenshot hotkey, oldest first, then a fresh one, at most
    /// [`crate::MAX_SHOTS_PER_REQUEST`] in all. Taking them empties the queue.
    ///
    /// The default takes one fresh screenshot, for sources without a queue.
    async fn capture_batch(&self, opts: CaptureOpts) -> Result<Vec<CapturedImage>, UserError> {
        Ok(vec![self.capture(opts).await?])
    }
}

/// Receives the events of one AI request. Track A wraps a Tauri `ipc::Channel`.
pub trait ResponseSink: Send + Sync {
    /// Deliver one event, in order.
    fn send(&self, ev: ResponseEvent);
}

/// Broadcasts Core events to the UI. Track A wraps `app.emit`.
pub trait EventSink: Send + Sync {
    /// Emit one event.
    fn emit(&self, ev: CoreEvent);
}

/// Receives transcript partials and finals from the audio pipeline. Track B implements
/// (persist, echo check, in-memory window).
pub trait TranscriptSink: Send + Sync {
    /// Push one event. Must not block.
    fn push(&self, ev: TranscriptEvent);
}

/// Runs AI requests (all modes). Track B implements.
#[async_trait]
pub trait Assistant: Send + Sync {
    /// Start a request; events go to `sink`. Returns once the request is accepted.
    async fn run(
        &self,
        req: AiRunRequest,
        sink: Arc<dyn ResponseSink>,
    ) -> Result<RequestId, UserError>;
    /// Cancel a running request; the sink then receives `Cancelled` (LLM-004).
    fn cancel(&self, id: RequestId);
}

/// Session lifecycle, library and recovery. Track B implements.
#[async_trait]
pub trait SessionService: Send + Sync {
    /// Start a session (SES-001).
    async fn start(
        &self,
        title: Option<String>,
        stt: SttEngineId,
    ) -> Result<SessionSummary, UserError>;
    /// End a session and kick off notes (SES-004).
    async fn end(&self, id: SessionId) -> Result<SessionSummary, UserError>;
    /// The active session, if any.
    async fn active(&self) -> Option<SessionSummary>;
    /// Sessions found `active` at launch (SES-003).
    async fn pending_recovery(&self) -> Vec<SessionSummary>;
    /// Apply the user's recovery choice.
    async fn resolve_recovery(
        &self,
        id: SessionId,
        choice: RecoveryChoice,
    ) -> Result<(), UserError>;
    /// List sessions, newest first, with optional full-text query.
    async fn list(
        &self,
        query: Option<String>,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<SessionSummary>, UserError>;
    /// Everything about one session.
    async fn get(&self, id: SessionId) -> Result<SessionDetail, UserError>;
    /// Rename.
    async fn rename(&self, id: SessionId, title: String) -> Result<(), UserError>;
    /// Delete.
    async fn delete(&self, id: SessionId) -> Result<(), UserError>;
    /// Export to a file; returns its path (SES-007).
    async fn export(&self, id: SessionId, opts: ExportOpts) -> Result<PathBuf, UserError>;
    /// Delete all data (SES-009).
    async fn wipe_all(&self, include_models: bool) -> Result<(), UserError>;
    /// Generate an ended session's notes again, in the background, for example after
    /// they failed (SES-004). `notes://ready` follows when they are stored.
    ///
    /// The default says regenerating isn't available, for services that can't.
    async fn regenerate_notes(&self, id: SessionId) -> Result<(), UserError> {
        let _ = id;
        Err(UserError::new(
            crate::ErrorCode::Internal,
            "Regenerating notes isn't available in this build of Veilr.",
        ))
    }
}

/// Settings storage. Track B implements.
#[async_trait]
pub trait SettingsService: Send + Sync {
    /// Current settings.
    async fn get(&self) -> Settings;
    /// Validate and store; returns the stored value.
    async fn set(&self, s: Settings) -> Result<Settings, UserError>;
    /// Watch for changes (hotkeys, overlay, audio react to this).
    fn subscribe(&self) -> watch::Receiver<Settings>;
}

/// API key storage. Track B implements over Credential Manager. Reading a key is
/// crate-private to Track B and deliberately not part of this trait (SET-002).
#[async_trait]
pub trait SecretsService: Send + Sync {
    /// Store a key for a provider.
    async fn set(&self, provider_id: &str, value: &str) -> Result<(), UserError>;
    /// Remove a provider's key.
    async fn delete(&self, provider_id: &str) -> Result<(), UserError>;
    /// Whether a key is stored.
    async fn has(&self, provider_id: &str) -> Result<bool, UserError>;
}

/// Provider configuration, tests and model lists. Track B implements.
#[async_trait]
pub trait ProviderService: Send + Sync {
    /// Configured providers.
    async fn list(&self) -> Result<Vec<ProviderInfo>, UserError>;
    /// Add or update a provider.
    async fn save(&self, config: ProviderConfig) -> Result<ProviderInfo, UserError>;
    /// Test a provider (LLM-011).
    async fn test(&self, provider_id: &str) -> Result<ProviderTestResult, UserError>;
    /// Models a provider offers; `refresh` bypasses the cache.
    async fn models(&self, provider_id: &str, refresh: bool) -> Result<Vec<ModelInfo>, UserError>;
    /// OpenCode Go allowance (OCG-006).
    async fn go_usage(&self) -> Result<GoUsage, UserError>;
}

/// Personal context documents. Track B implements.
#[async_trait]
pub trait PersonalService: Send + Sync {
    /// Set the "About me" text (PCX-001). Returns all docs.
    async fn set_profile(&self, text: String) -> Result<Vec<PersonalDoc>, UserError>;
    /// Extract and store a file's text (PCX-002, PCX-003). Returns all docs.
    async fn upload(
        &self,
        path: PathBuf,
        kind: PersonalDocKind,
    ) -> Result<Vec<PersonalDoc>, UserError>;
    /// All docs.
    async fn list(&self) -> Result<Vec<PersonalDoc>, UserError>;
    /// Delete one doc. Returns all remaining docs.
    async fn delete(&self, id: DocId) -> Result<Vec<PersonalDoc>, UserError>;
}
