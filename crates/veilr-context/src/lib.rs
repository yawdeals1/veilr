//! Context builder, prompts, token budgets, personal context and the Assistant for Veilr.
//!
//! **Owner: Track B (Intelligence & Data).** Only Track B (Intelligence & Data) edits this crate (see `AGENTS.md`, ownership rules).
//!
//! - [`transcript`]: the in-memory transcript of the active session with windowed reads
//!   (TRN-001, TRN-004), and [`LiveTranscript`], the `TranscriptSink` that fills it and
//!   persists every final segment.
//! - [`echo`]: marks "You" finals that echo "Them" speech (STT-011).
//! - [`prompts`]: the embedded prompt templates (CTX-006, CTX-007).
//! - [`builder`]: assembles a request from prompt, personal context, transcript,
//!   screenshots, thread and user text within the tier's token budget (CTX-001..005).
//! - [`personal`]: profile, résumé and reference documents, text extraction, and
//!   [`SqlitePersonalService`], the real `PersonalService` (PCX-001..003, PCX-008).
//! - [`tokens`]: token counting for budgets.
//!
//! This crate never depends on `tauri` or any Track A crate.

pub mod builder;
pub mod echo;
pub mod personal;
pub mod prompts;
pub mod tokens;
pub mod transcript;

pub use builder::{
    budget_tokens, build, default_window, BuiltContext, ContextInput, PersonalContext,
    ReferenceChunk, TrimReport,
};
pub use echo::{EchoConfig, EchoDetector, EchoVerdict};
pub use personal::{PersonalError, PersonalTexts, SqlitePersonalService};
pub use prompts::{system_prompt, PromptKind, PromptVars};
pub use transcript::{
    format_line, LiveTranscript, SegmentPersister, TranscriptConfig, TranscriptLine,
    TranscriptStore, TranscriptWindow, WindowRead,
};
