//! Cloud speech-to-text engines for Veilr: Deepgram, OpenAI, Groq, Gemini.
//!
//! **Owner: Track B (Intelligence & Data).** Only Track B (Intelligence & Data) edits this crate (see `AGENTS.md`, ownership rules).
//!
//! Every engine implements the contract's [`SttEngine`]: one stream per channel, audio
//! in as [`veilr_contract::SttInput`], text out as [`veilr_contract::SttEvent`].
//!
//! - [`DeepgramEngine`]: live WebSocket streaming with interim results (STT-004).
//! - Failures are shown once per failure streak with the "switch to local
//!   transcription" action and retried with 1, 2, 4, 8 ... 30 s [`Backoff`] (STT-009).
//! - `SttConfig::language` is passed to every engine; `""` or `"auto"` lets the
//!   engine detect it (STT-010).
//! - Keys come from a [`KeySource`] at request time (Credential Manager in the app).
//!
//! No audio touches the disk (AUD-009). This crate never depends on `tauri` or any
//! Track A crate.

pub mod audio;
pub mod backoff;
pub mod deepgram;
pub mod error;
pub mod keys;

use std::sync::Arc;

pub use backoff::{Backoff, BACKOFF_MAX, BACKOFF_START};
pub use deepgram::DeepgramEngine;
pub use error::SttError;
pub use keys::{KeySource, MemoryKeys, DEEPGRAM_KEY_ID, GEMINI_KEY_ID, GROQ_KEY_ID, OPENAI_KEY_ID};

use url::{Host, Url};
use veilr_contract::{SttEngine, SttEngineId};

/// Every cloud engine, ready for the STT registry (J-01). `http` should come from
/// [`veilr_llm::build_client`] so proxies and TLS match the LLM adapters.
pub fn cloud_engines(
    keys: Arc<dyn KeySource>,
    http: reqwest::Client,
) -> Result<Vec<Arc<dyn SttEngine>>, SttError> {
    // The REST engines (B3-07, B3-08) use `http`.
    let _ = http;
    Ok(vec![Arc::new(DeepgramEngine::new(keys)?)])
}

/// Credential Manager account holding the key for a cloud engine (`None` for local).
pub fn key_id(engine: SttEngineId) -> Option<&'static str> {
    match engine {
        SttEngineId::WhisperLocal => None,
        SttEngineId::Deepgram => Some(DEEPGRAM_KEY_ID),
        SttEngineId::OpenAi => Some(OPENAI_KEY_ID),
        SttEngineId::Groq => Some(GROQ_KEY_ID),
        SttEngineId::Gemini => Some(GEMINI_KEY_ID),
    }
}

/// The configured language as a code for the engine, or `None` to auto-detect
/// (`""` or `"auto"`). Codes are BCP-47-ish: letters, digits and `-`, at most 16
/// characters (STT-010).
pub fn language_code(raw: &str) -> Result<Option<String>, SttError> {
    let l = raw.trim();
    if l.is_empty() || l.eq_ignore_ascii_case("auto") {
        return Ok(None);
    }
    if l.len() <= 16 && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        Ok(Some(l.to_owned()))
    } else {
        Err(SttError::Config(format!(
            "\"{l}\" is not a valid language code (use something like \"en\")"
        )))
    }
}

/// Checks a model id: letters, digits, `-`, `_`, `.` and `:` only, so it can't change a
/// URL path or query.
pub(crate) fn check_model(model: &str) -> Result<&str, SttError> {
    let m = model.trim();
    if !m.is_empty()
        && m != "."
        && m != ".."
        && m.len() <= 128
        && m.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
    {
        Ok(m)
    } else {
        Err(SttError::Config(format!(
            "\"{model}\" is not a valid transcription model id"
        )))
    }
}

fn is_localhost(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// `secure` always; `plain` only to localhost (SEC-007).
fn check_url(raw: &str, secure: &str, plain: &str) -> Result<Url, SttError> {
    let url = Url::parse(raw.trim())
        .map_err(|_| SttError::Config(format!("\"{raw}\" is not a valid URL")))?;
    if url.scheme() == secure || (url.scheme() == plain && is_localhost(&url)) {
        Ok(url)
    } else {
        Err(SttError::Config(format!(
            "\"{raw}\" must use {secure}:// ({plain}:// only to localhost)"
        )))
    }
}

/// A WebSocket endpoint: `wss://`, or `ws://` to localhost.
pub(crate) fn check_ws_url(raw: &str) -> Result<Url, SttError> {
    check_url(raw, "wss", "ws")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stt_010_language_codes() {
        assert_eq!(language_code("en").unwrap().as_deref(), Some("en"));
        assert_eq!(language_code(" pt-BR ").unwrap().as_deref(), Some("pt-BR"));
        assert_eq!(language_code("").unwrap(), None);
        assert_eq!(language_code("Auto").unwrap(), None);
        assert!(language_code("en&x=1").is_err());
        assert!(language_code(&"a".repeat(17)).is_err());
    }

    #[test]
    fn urls_and_models() {
        assert!(check_ws_url("wss://api.deepgram.com/v1/listen").is_ok());
        assert!(check_ws_url("ws://[::1]:9/").is_ok());
        assert!(check_model("whisper-large-v3-turbo").is_ok());
        assert!(check_model("a/b").is_err());
        assert!(check_model("").is_err());
        assert_eq!(key_id(SttEngineId::Groq), Some("openai_compat:groq"));
        assert_eq!(key_id(SttEngineId::WhisperLocal), None);
    }

    #[test]
    fn cloud_engines_cover_every_cloud_id() {
        let http = veilr_llm::build_client(&veilr_llm::HttpOptions::default()).unwrap();
        let ids: Vec<_> = cloud_engines(Arc::new(MemoryKeys::new()), http)
            .unwrap()
            .iter()
            .map(|e| e.id())
            .collect();
        assert_eq!(ids, [SttEngineId::Deepgram]);
    }
}
