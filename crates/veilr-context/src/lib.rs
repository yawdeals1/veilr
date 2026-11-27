//! Context builder, prompts, token budgets, personal context and the Assistant for Veilr.
//!
//! **Owner: Track B (Intelligence & Data).** Only Track B (Intelligence & Data) edits this crate (see `AGENTS.md`, ownership rules).
//!
//! - [`transcript`]: the in-memory transcript of the active session with windowed reads
//!   (TRN-001, TRN-004), and [`LiveTranscript`], the `TranscriptSink` that fills it and
//!   persists every final segment.
//! - [`tokens`]: token counting for budgets.
//!
//! This crate never depends on `tauri` or any Track A crate.

pub mod tokens;
pub mod transcript;

pub use transcript::{
    format_line, LiveTranscript, SegmentPersister, TranscriptConfig, TranscriptStore,
    TranscriptWindow, WindowRead,
};
