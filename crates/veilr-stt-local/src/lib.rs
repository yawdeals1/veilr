//! Local speech-to-text for Veilr: whisper-rs engine and model manager.
//!
//! **Owner: Track A (Native & Shell).** Only Track A (Native & Shell) edits this crate (see `AGENTS.md`, ownership rules).
//!
//! - [`manifest`]: the whisper models Veilr can download, with sizes, SHA-256 and
//!   license links (STT-002, LIC-003).
//! - [`models`]: [`ModelManager`] downloads with resume and progress, verifies and
//!   deletes models (STT-003, SEC-006).
//! - [`whisper`] (feature `whisper`, on by default): [`WhisperEngine`], the
//!   [`veilr_contract::SttEngine`] over whisper.cpp (STT-001, BLD-002).
//!
//! # Building
//!
//! `whisper-rs` builds whisper.cpp from source, so the `whisper` feature needs CMake,
//! the MSVC C++ tools and LLVM (`libclang`, for bindgen) on the build machine. See
//! `docs/decisions/whisper.md`. Release builds pin the CPU baseline to AVX2.
//!
//! # Features
//!
//! - `whisper` (default): the whisper engine.
//! - `whisper-fixture-tests`: transcription tests against real model files (A3-06).

pub mod manifest;
pub mod models;
#[cfg(feature = "whisper")]
pub mod whisper;

pub use manifest::{builtin_manifest, ModelEntry, DEFAULT_MODEL_ID};
pub use models::{ModelError, ModelManager};
#[cfg(feature = "whisper")]
pub use whisper::{default_threads, WhisperEngine, WhisperOptions};
