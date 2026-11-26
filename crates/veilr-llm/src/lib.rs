//! LLM provider abstraction, adapters, SSE parsing and OpenCode Go for Veilr.
//!
//! **Owner: Track B (Intelligence & Data).** Only Track B (Intelligence & Data) edits this crate (see `AGENTS.md`, ownership rules).
//!
//! - [`LlmProvider`]: the provider trait (SRS §4.10.1), with [`ChatRequest`],
//!   [`ChatMessage`] and [`ChatDelta`].
//! - [`build_client`]: the shared `reqwest` client (rustls + OS certificate store,
//!   Veilr user agent, `HTTPS_PROXY`).
//! - [`sse`]: SSE framing and the per-adapter event parser hook (LLM-002).
//! - Adapters: [`openai_compat`] (OpenAI and every compatible endpoint, with presets),
//!   [`anthropic`], [`gemini`].
//!
//! This crate never depends on `tauri` or any Track A crate.

pub mod error;
pub mod http;
pub mod provider;
pub mod sse;
pub mod types;

pub use error::LlmError;
pub use http::{build_client, HttpOptions, USER_AGENT};
pub use provider::{validate_base_url, ApiKey, LlmProvider};
pub use types::{ChatDelta, ChatMessage, ChatRequest, ContentPart, ProviderId, Role};
