//! Context builder, prompts, token budgets, personal context and the Assistant for Veilr.
//!
//! **Owner: Track B (Intelligence & Data).** Only Track B (Intelligence & Data) edits this crate (see `AGENTS.md`, ownership rules).
//!
//! - [`assistant`]: [`VeilrAssistant`], the real `Assistant` for every mode
//!   (MOD-001..006, CTX-008, LLM-005, LLM-006, LLM-010, HKY-004).
//! - [`transcript`]: the in-memory transcript of the active session with windowed reads
//!   (TRN-001, TRN-004), and [`LiveTranscript`], the `TranscriptSink` that fills it and
//!   persists every final segment.
//! - [`echo`]: marks "You" finals that echo "Them" speech (STT-011).
//! - [`prompts`]: the embedded prompt templates (CTX-006, CTX-007).
//! - [`builder`]: assembles a request from prompt, personal context, transcript,
//!   screenshots, thread and user text within the tier's token budget (CTX-001..005).
//! - [`personal`]: profile, résumé and reference documents, text extraction, chunking,
//!   and [`SqlitePersonalService`], the real `PersonalService` (PCX-001..008).
//! - [`relevance`]: keywords for picking reference chunks by BM25 (PCX-005).
//! - [`tokens`]: token counting for budgets, and chunking (PCX-004).
//! - [`session`]: [`VeilrSessionService`], the real `SessionService`: lifecycle and
//!   heartbeat, crash recovery, notes, library, export, retention and delete all data
//!   (SES-001..009, F-MM-01..07).
//! - [`summaries`]: rolling summaries of long sessions for Recap and Notes (CTX-004).
//!
//! This crate never depends on `tauri` or any Track A crate.

pub mod assistant;
pub mod builder;
pub mod corrections;
pub mod echo;
pub mod personal;
pub mod prompts;
pub mod relevance;
pub mod session;
pub mod summaries;
pub mod tokens;
pub mod transcript;

pub use assistant::{
    capture_opts, default_tier, say_guard_message, AssistantParts, ChatBackend, ExchangeRecorder,
    VeilrAssistant,
};
pub use builder::{
    budget_tokens, build, default_window, BuiltContext, ContextInput, PersonalContext,
    ReferenceChunk, TrimReport,
};
pub use corrections::Corrections;
pub use echo::{EchoConfig, EchoDetector, EchoVerdict};
pub use personal::{
    personal_context_on, PersonalError, PersonalSource, PersonalTexts, SqlitePersonalService,
};
pub use prompts::{system_prompt, PromptKind, PromptVars};
pub use session::{DataPaths, SessionParts, SessionTiming, VeilrSessionService};
pub use summaries::{RollingSummaries, RollingSummary};
pub use transcript::{
    format_line, LiveTranscript, SegmentPersister, TranscriptConfig, TranscriptLine,
    TranscriptStore, TranscriptWindow, WindowRead,
};
