//! LLM provider abstraction, adapters, SSE parsing and OpenCode Go for Veilr.
//!
//! **Owner: Track B (Intelligence & Data).** Only Track B (Intelligence & Data) edits this crate (see `AGENTS.md`, ownership rules).
//!
//! - [`LlmProvider`]: the provider trait (SRS §4.10.1), with [`ChatRequest`],
//!   [`ChatMessage`] and [`ChatDelta`].
//! - [`build_client`]: the shared `reqwest` client (rustls + OS certificate store,
//!   Veilr user agent, `HTTPS_PROXY`).
//! - [`stream_with_policy`]: first-token / idle timeouts and the one retry before the
//!   first token (LLM-007, LLM-009).
//! - [`LlmProviderService`]: the real `ProviderService` (provider configs, keys from
//!   Credential Manager, "Test connection", cached model lists).
//! - [`sse`]: SSE framing and the per-adapter event parser hook (LLM-002).
//! - Adapters: [`openai_compat`] (OpenAI and every compatible endpoint, with presets),
//!   [`anthropic`], [`gemini`], [`azure`] and [`opencode_go`] (both on top of
//!   `openai_compat`).
//! - [`stream_with_fallback`]: one retry on the other tier's provider when OpenCode Go
//!   hits a limit (OCG-008).
//!
//! This crate never depends on `tauri` or any Track A crate.

pub mod anthropic;
pub mod azure;
pub mod error;
pub mod fallback;
pub mod gemini;
pub mod http;
pub mod openai_compat;
pub mod opencode_go;
pub mod policy;
pub mod provider;
pub mod service;
pub mod sse;
pub mod types;
pub mod vision;

pub use anthropic::AnthropicProvider;
pub use error::LlmError;
pub use fallback::{stream_with_fallback, FallbackTarget};
pub use gemini::GeminiProvider;
pub use http::{build_client, HttpOptions, USER_AGENT};
pub use openai_compat::{OpenAiCompatConfig, OpenAiCompatProvider};
pub use opencode_go::OpencodeGoProvider;
pub use policy::{stream_with_policy, StreamPolicy};
pub use provider::{validate_base_url, ApiKey, LlmProvider};
pub use service::{LlmProviderService, UsagePoll};
pub use types::{ChatDelta, ChatMessage, ChatRequest, ContentPart, ProviderId, Role};

use std::sync::Arc;
use veilr_contract::{ProviderConfig, ProviderKind};

/// Builds the adapter for a stored provider config.
pub fn provider_for(
    cfg: &ProviderConfig,
    key: Option<ApiKey>,
    http: reqwest::Client,
) -> Result<Arc<dyn LlmProvider>, LlmError> {
    let need_key = || {
        key.clone()
            .ok_or_else(|| LlmError::Config("no API key is stored".into()))
    };
    Ok(match cfg.kind {
        ProviderKind::OpenAi | ProviderKind::OpenaiCompat => Arc::new(OpenAiCompatProvider::new(
            OpenAiCompatConfig::from_provider_config(cfg, key.clone())?,
            http,
        )),
        ProviderKind::Anthropic => Arc::new(AnthropicProvider::new(cfg, need_key()?, http)?),
        ProviderKind::Gemini => Arc::new(GeminiProvider::new(cfg, need_key()?, http)?),
        ProviderKind::Azure => Arc::new(azure::azure_provider(cfg, need_key()?, http)?),
        ProviderKind::OpencodeGo => Arc::new(OpencodeGoProvider::new(cfg, need_key()?, http)?),
    })
}
