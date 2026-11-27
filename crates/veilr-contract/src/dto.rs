//! IPC payloads for commands and events (SRS §5.2.1, §5.2.2).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{
    Channel, DocId, ErrorCode, Mode, RequestId, Segment, SegmentId, SessionId, SttEngineId,
    ThreadId, Tier,
};

// ---------------------------------------------------------------------------------------------
// Sessions
// ---------------------------------------------------------------------------------------------

/// Session lifecycle state (SES-002).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SessionStatus {
    /// Running now (or interrupted, if found on launch).
    Active,
    /// Ended normally.
    Ended,
    /// Was interrupted and the user chose what to do with it.
    Recovered,
}

/// One row in the session library and the `state://session` payload.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SessionSummary {
    /// Session id.
    pub id: SessionId,
    /// Title (default `Session dd Mon yyyy HH:mm`, SES-006).
    pub title: String,
    /// Lifecycle state.
    pub status: SessionStatus,
    /// RFC 3339 start time.
    pub started_at: String,
    /// RFC 3339 end time.
    pub ended_at: Option<String>,
    /// Duration so far, in ms.
    #[ts(type = "number")]
    pub duration_ms: u64,
    /// Transcription engine used.
    pub stt_engine: SttEngineId,
    /// First line of the notes summary, if notes exist (SES-005).
    pub summary_line: Option<String>,
    /// Whether personal context is on for this session (PCX-007).
    pub personal_context_on: bool,
}

/// Outcome of one AI request, as stored in a session.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ExchangeStatus {
    /// Completed.
    Done,
    /// Cancelled by the user.
    Cancelled,
    /// Failed.
    Error,
}

/// One AI request and response within a session.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Exchange {
    /// Request id.
    pub id: RequestId,
    /// Thread id.
    pub thread_id: Option<ThreadId>,
    /// Mode.
    pub mode: Mode,
    /// Tier.
    pub tier: Tier,
    /// Provider id.
    pub provider: String,
    /// Model id.
    pub model: String,
    /// Typed question, if any.
    pub user_text: Option<String>,
    /// Response Markdown.
    pub response_text: String,
    /// Outcome.
    pub status: ExchangeStatus,
    /// Error category when `status` is `Error`.
    pub error_code: Option<ErrorCode>,
    /// Prompt tokens.
    pub input_tokens: Option<u32>,
    /// Completion tokens.
    pub output_tokens: Option<u32>,
    /// Latency to first token.
    #[ts(type = "number | null")]
    pub first_token_ms: Option<u64>,
    /// Total latency.
    #[ts(type = "number | null")]
    pub total_ms: Option<u64>,
    /// RFC 3339 creation time.
    pub created_at: String,
}

/// Generated end-of-session notes (SES-004).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SessionNotes {
    /// Title proposed by the notes generator (SES-006).
    pub suggested_title: Option<String>,
    /// Notes Markdown.
    pub markdown: String,
    /// Model that produced them.
    pub model: String,
    /// RFC 3339 creation time.
    pub created_at: String,
}

/// Everything about one session, for the library detail view.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SessionDetail {
    /// Summary row.
    pub summary: SessionSummary,
    /// Full transcript, time-ordered.
    pub segments: Vec<Segment>,
    /// AI exchanges, time-ordered.
    pub exchanges: Vec<Exchange>,
    /// Notes, once generated.
    pub notes: Option<SessionNotes>,
}

/// Answer to the crash-recovery prompt (SES-003).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RecoveryChoice {
    /// Make it the active session again.
    Resume,
    /// End it and generate notes.
    EndAndGenerateNotes,
    /// Mark it recovered and leave it.
    KeepAsIs,
}

/// Export file format (SES-007).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ExportFormat {
    /// Markdown.
    #[default]
    Markdown,
    /// Plain text.
    Text,
}

/// Options for `session_export`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct ExportOpts {
    /// File format.
    pub format: ExportFormat,
    /// Include AI exchanges.
    pub include_exchanges: bool,
    /// Destination; `None` = a file in the user's Documents folder.
    pub path: Option<PathBuf>,
}

// ---------------------------------------------------------------------------------------------
// Listening, overlay, audio
// ---------------------------------------------------------------------------------------------

/// State of one audio channel.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ChannelState {
    /// Disabled by the user.
    #[default]
    Off,
    /// Capturing and transcribing.
    Listening,
    /// Capturing but not sending to STT (AUD-007).
    Paused,
    /// Device lost; waiting for it to come back (REL-002).
    Disconnected,
}

/// `listening_set` result and `state://listening` payload.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ListeningState {
    /// Microphone ("You").
    pub mic: ChannelState,
    /// System audio ("Them").
    pub system: ChannelState,
}

/// Overlay layout.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum OverlayLayout {
    /// Header and response only.
    Compact,
    /// Header, response, transcript and action bar.
    #[default]
    Expanded,
}

/// Result of applying capture exclusion to the overlay (OVL-002).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CaptureExclusion {
    /// Not applied yet.
    #[default]
    Unknown,
    /// `WDA_EXCLUDEFROMCAPTURE` is active: the panel is absent from captures.
    Excluded,
    /// Fell back to `WDA_MONITOR`: the panel shows as a black box in captures.
    MonitorFallback,
    /// Neither call worked: the panel is visible in captures.
    Failed,
}

/// `overlay_set` result and `state://overlay` payload.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OverlayState {
    /// Panel shown.
    pub visible: bool,
    /// Click-through on (OVL-004).
    pub click_through: bool,
    /// Panel opacity, 0.4..=1.0 (OVL-009).
    pub opacity: f32,
    /// Layout.
    pub layout: OverlayLayout,
    /// Active tier (shown in the header).
    pub tier: Tier,
    /// Capture exclusion status.
    pub capture_exclusion: CaptureExclusion,
    /// Panel font size, 12..=20 px (USA-003). Follows `Settings.overlay.fontSizePx`.
    #[serde(default)]
    pub font_size_px: u8,
    /// Panel theme (F-OV-08). Follows `Settings.overlay.theme`.
    #[serde(default)]
    pub theme: crate::Theme,
}

/// Arguments of `overlay_set`. Fields left `None` are unchanged.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct OverlayPatch {
    /// New click-through state.
    pub click_through: Option<bool>,
    /// New opacity.
    pub opacity: Option<f32>,
    /// New layout.
    pub layout: Option<OverlayLayout>,
}

/// One audio endpoint.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AudioDevice {
    /// Stable OS device id.
    pub id: String,
    /// Friendly name.
    pub name: String,
    /// Whether this is the current Windows default for its role.
    pub is_default: bool,
}

/// `devices_list` result.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AudioDevices {
    /// Capture endpoints (microphones).
    pub inputs: Vec<AudioDevice>,
    /// Render endpoints (loopback sources).
    pub outputs: Vec<AudioDevice>,
}

/// `audio://levels` payload, at 10 Hz (AUD-006).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AudioLevels {
    /// Mic RMS, 0.0..=1.0.
    pub mic_rms: f32,
    /// System audio RMS, 0.0..=1.0.
    pub system_rms: f32,
}

// ---------------------------------------------------------------------------------------------
// Providers
// ---------------------------------------------------------------------------------------------

/// Provider adapter kind (LLM-001).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ProviderKind {
    /// OpenAI.
    #[serde(rename = "openai")]
    OpenAi,
    /// Anthropic.
    Anthropic,
    /// Google Gemini.
    Gemini,
    /// Azure AI Foundry.
    Azure,
    /// OpenCode Go.
    OpencodeGo,
    /// Any OpenAI-compatible endpoint (Groq, DeepSeek, Ollama, ...).
    OpenaiCompat,
}

/// A configured provider (stored in settings, never contains the key).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ProviderConfig {
    /// Unique id, also the Credential Manager account name, for example `openai` or
    /// `openai_compat:ollama`.
    pub id: String,
    /// Adapter.
    pub kind: ProviderKind,
    /// Display name.
    pub name: String,
    /// Base URL override (required for `openai_compat` and `azure`).
    #[serde(default)]
    pub base_url: Option<String>,
    /// Whether a key is needed (false for local Ollama / LM Studio).
    #[serde(default = "default_true")]
    pub requires_key: bool,
    /// User confirmed plain HTTP to a non-local host (SEC-007).
    #[serde(default)]
    pub allow_insecure_http: bool,
}

fn default_true() -> bool {
    true
}

/// `providers_list` row: config plus whether a key is stored.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ProviderInfo {
    /// Configuration.
    pub config: ProviderConfig,
    /// Whether a key is stored in Credential Manager (the key itself is never sent).
    pub has_key: bool,
}

/// `provider_test` result (LLM-011).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ProviderTestResult {
    /// Whether the test request succeeded.
    pub ok: bool,
    /// Round-trip latency.
    #[ts(type = "number | null")]
    pub latency_ms: Option<u64>,
    /// Mapped error, when `ok` is false.
    pub error: Option<crate::UserError>,
}

/// A model offered by a provider.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ModelInfo {
    /// Model id sent to the API.
    pub id: String,
    /// Display name, if the provider gives one.
    pub name: Option<String>,
    /// Vision-capable (CTX-008, OCG-009).
    pub vision: bool,
    /// Context window in tokens, if known.
    pub context_tokens: Option<u32>,
    /// Marked as free tier by the provider (OCG-011).
    pub free: bool,
}

/// One OpenCode Go allowance window.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct UsageWindow {
    /// Amount used (units as reported by Go).
    pub used: f64,
    /// Limit for the window.
    pub limit: f64,
    /// RFC 3339 reset time, if reported.
    pub resets_at: Option<String>,
}

/// `opencode_go_usage` result (OCG-006).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GoUsage {
    /// Rolling 5-hour window.
    pub five_hour: UsageWindow,
    /// Weekly window.
    pub weekly: UsageWindow,
    /// Monthly window.
    pub monthly: UsageWindow,
}

/// `opencode_go://usage` payload.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GoUsageEvent {
    /// Current usage.
    #[serde(flatten)]
    pub usage: GoUsage,
    /// True when any window is at or above 90% (OCG-007).
    pub warning: bool,
}

// ---------------------------------------------------------------------------------------------
// Personal context
// ---------------------------------------------------------------------------------------------

/// Kind of personal-context document.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum PersonalDocKind {
    /// "About me" text (PCX-001).
    Profile,
    /// Résumé (PCX-002).
    Resume,
    /// Reference document (PCX-003).
    Reference,
}

/// A stored personal-context document (text only, PCX-002).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PersonalDoc {
    /// Document id.
    pub id: DocId,
    /// Kind.
    pub kind: PersonalDocKind,
    /// File name or "About me".
    pub name: String,
    /// Extracted text length.
    pub char_count: u32,
    /// RFC 3339 creation time.
    pub created_at: String,
}

// ---------------------------------------------------------------------------------------------
// Local models, capture test
// ---------------------------------------------------------------------------------------------

/// A whisper model in the manifest (STT-002, LIC-003).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SttModelInfo {
    /// Model id, for example `base.en-q5`.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Download size.
    #[ts(type = "number")]
    pub size_bytes: u64,
    /// Supports languages other than English.
    pub multilingual: bool,
    /// License page for the model.
    pub license_url: String,
    /// Present on disk and verified.
    pub downloaded: bool,
}

/// Download state.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum DownloadStatus {
    /// Bytes are arriving.
    Downloading,
    /// Checking SHA-256.
    Verifying,
    /// Ready to use.
    Done,
    /// Failed; can be resumed.
    Failed,
    /// Cancelled by the user.
    Cancelled,
}

/// `model://download` payload.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DownloadProgress {
    /// Model id.
    pub model_id: String,
    /// Bytes downloaded so far.
    #[ts(type = "number")]
    pub bytes_done: u64,
    /// Total bytes.
    #[ts(type = "number")]
    pub bytes_total: u64,
    /// State.
    pub status: DownloadStatus,
}

/// `capture_test` result (OVL-010).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CaptureTestResult {
    /// No overlay pixels were found in the capture.
    pub passed: bool,
    /// Base64 JPEG thumbnail of the capture.
    pub thumbnail_b64: String,
}

// ---------------------------------------------------------------------------------------------
// Event payloads
// ---------------------------------------------------------------------------------------------

/// `transcript://segment` payload (TRN-003).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TranscriptSegmentEvent {
    /// Session.
    pub session_id: SessionId,
    /// Segment id; partials for the same utterance share an id until the final arrives.
    pub segment_id: SegmentId,
    /// Speaker side.
    pub channel: Channel,
    /// Text.
    pub text: String,
    /// Final or partial.
    pub is_final: bool,
    /// Start, in ms since the session started.
    #[ts(type = "number")]
    pub t_start_ms: u64,
    /// End, for finals.
    #[ts(type = "number | null")]
    pub t_end_ms: Option<u64>,
    /// Probable echo (STT-011), for finals.
    #[serde(default)]
    pub is_echo: bool,
}

/// Everything a global hotkey can trigger (PRD §7.2).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum HotkeyAction {
    /// Show / hide panel.
    ToggleOverlay,
    /// What should I say?
    Say,
    /// Smart assist.
    Assist,
    /// Ask anything (focus input).
    Ask,
    /// Recap.
    Recap,
    /// Coding help (screenshot).
    Code,
    /// Toggle fast / smart model.
    ToggleTier,
    /// Pause / resume listening.
    ToggleListening,
    /// Toggle click-through.
    ToggleClickThrough,
    /// Cancel response.
    Cancel,
    /// Move panel left.
    MoveLeft,
    /// Move panel right.
    MoveRight,
    /// Move panel up.
    MoveUp,
    /// Move panel down.
    MoveDown,
    /// Add a screenshot to the Coding help queue, sent with the next Code request (SCR-005).
    QueueShot,
}

/// `hotkey://action` payload.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct HotkeyActionEvent {
    /// The action that fired.
    pub action: HotkeyAction,
}

/// STT engine health.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SttStatus {
    /// Starting up / loading a model.
    Starting,
    /// Running.
    Running,
    /// Failed; retrying with backoff (STT-009).
    Retrying,
    /// Stopped.
    Stopped,
    /// Failed and not retrying.
    Failed,
}

/// `stt://status` payload.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SttStatusEvent {
    /// Engine.
    pub engine: SttEngineId,
    /// Channel the status applies to, or `None` for both.
    pub channel: Option<Channel>,
    /// Health.
    pub status: SttStatus,
    /// Plain-English detail.
    pub message: Option<String>,
}

/// `notes://ready` payload.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NotesReadyEvent {
    /// Session whose notes are ready.
    pub session_id: SessionId,
}

/// Windows that `window_open` can show.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AppWindow {
    /// The overlay panel.
    Overlay,
    /// Settings.
    Settings,
    /// Session library.
    Library,
    /// Onboarding wizard.
    Onboarding,
}

impl AppWindow {
    /// The Tauri window label.
    pub fn label(self) -> &'static str {
        match self {
            AppWindow::Overlay => "overlay",
            AppWindow::Settings => "settings",
            AppWindow::Library => "library",
            AppWindow::Onboarding => "onboarding",
        }
    }
}
