//! Cloud speech-to-text engines for Veilr: Deepgram, OpenAI, Groq, Gemini.
//!
//! **Owner: Track B (Intelligence & Data).** Only Track B (Intelligence & Data) edits this crate (see `AGENTS.md`, ownership rules).
//!
//! Every engine implements the contract's [`SttEngine`]: one stream per channel, audio
//! in as [`veilr_contract::SttInput`], text out as [`veilr_contract::SttEvent`].
//!
//! - [`DeepgramEngine`]: live WebSocket streaming with interim results (STT-004).
//! - [`UtteranceEngine`] over a [`Transcriber`]: buffers each VAD utterance, sends it as
//!   an in-memory WAV and emits the final text. Transcribers: [`OpenAiTranscriber`]
//!   (OpenAI, STT-005, and Groq, STT-006) and [`GeminiTranscriber`] (STT-006).
//! - Failures are shown once per failure streak with the "switch to local
//!   transcription" action and retried with 1, 2, 4, 8 ... 30 s [`Backoff`] (STT-009).
//! - [`SttConfig::language`] is passed to every engine; `""` or `"auto"` lets the
//!   engine detect it (STT-010).
//! - Keys come from a [`KeySource`] at request time (Credential Manager in the app).
//!
//! No audio touches the disk (AUD-009). This crate never depends on `tauri` or any
//! Track A crate.

pub mod audio;
pub mod backoff;
pub mod deepgram;
pub mod error;
pub mod gemini;
pub mod keys;
pub mod openai;
pub mod utterance;

use std::sync::Arc;

pub use backoff::{Backoff, BACKOFF_MAX, BACKOFF_START};
pub use deepgram::DeepgramEngine;
pub use error::SttError;
pub use gemini::GeminiTranscriber;
pub use keys::{KeySource, MemoryKeys, DEEPGRAM_KEY_ID, GEMINI_KEY_ID, GROQ_KEY_ID, OPENAI_KEY_ID};
pub use openai::OpenAiTranscriber;
pub use utterance::{Transcriber, UtteranceEngine, UtteranceOptions};

use url::{Host, Url};
use veilr_contract::{SttConfig, SttEngine, SttEngineId};

/// Every cloud engine, ready for the STT registry (J-01). `http` should come from
/// [`veilr_llm::build_client`] so proxies and TLS match the LLM adapters.
pub fn cloud_engines(
    keys: Arc<dyn KeySource>,
    http: reqwest::Client,
) -> Result<Vec<Arc<dyn SttEngine>>, SttError> {
    Ok(vec![
        Arc::new(DeepgramEngine::new(Arc::clone(&keys))?),
        Arc::new(UtteranceEngine::new(OpenAiTranscriber::openai(
            Arc::clone(&keys),
            http.clone(),
        ))),
        Arc::new(UtteranceEngine::new(OpenAiTranscriber::groq(
            Arc::clone(&keys),
            http.clone(),
        ))),
        Arc::new(UtteranceEngine::new(GeminiTranscriber::new(keys, http))),
    ])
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

/// A REST base URL: `https://`, or `http://` to localhost.
pub(crate) fn check_rest_url(raw: &str) -> Result<Url, SttError> {
    check_url(raw, "https", "http")
}

/// Reads a JSON body (at most `max` bytes); non-2xx becomes [`SttError::Http`].
pub(crate) async fn read_json(
    resp: reqwest::Response,
    max: usize,
) -> Result<serde_json::Value, SttError> {
    let status = resp.status();
    let bytes = resp.bytes().await.map_err(|e| SttError::from_reqwest(&e))?;
    let body = &bytes[..bytes.len().min(max)];
    if !status.is_success() {
        return Err(SttError::http(
            status.as_u16(),
            &String::from_utf8_lossy(body),
        ));
    }
    serde_json::from_slice(body)
        .map_err(|e| SttError::Decode(format!("the response is not valid JSON: {e}")))
}

/// Engine settings from the user's transcription settings (STT-010).
pub fn stt_config(s: &veilr_contract::SttSettings) -> SttConfig {
    SttConfig {
        language: s.language.clone(),
        model: s.cloud_model.clone().filter(|m| !m.trim().is_empty()),
        threads: s.threads,
        vocabulary: s.vocabulary(),
    }
}

/// The vocabulary as a comma-separated list that stays under `max_chars`, adding terms
/// in order until the next one would not fit. `None` when no term fits.
pub fn vocabulary_list(vocabulary: &[String], max_chars: usize) -> Option<String> {
    let mut out = String::new();
    for term in vocabulary
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
    {
        let extra = if out.is_empty() { 0 } else { 2 } + term.chars().count();
        if out.chars().count() + extra > max_chars {
            break;
        }
        if !out.is_empty() {
            out.push_str(", ");
        }
        out.push_str(term);
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vocabulary_list_stops_before_the_cap() {
        let v: Vec<String> = ["Veilr", " ", "Kubernetes", "Tauri"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(
            vocabulary_list(&v, 100).as_deref(),
            Some("Veilr, Kubernetes, Tauri")
        );
        assert_eq!(
            vocabulary_list(&v, 17).as_deref(),
            Some("Veilr, Kubernetes")
        );
        assert_eq!(vocabulary_list(&v, 3), None);
        assert_eq!(vocabulary_list(&[], 100), None);
    }

    #[test]
    fn stt_010_language_codes() {
        assert_eq!(language_code("en").unwrap().as_deref(), Some("en"));
        assert_eq!(language_code(" pt-BR ").unwrap().as_deref(), Some("pt-BR"));
        assert_eq!(language_code("").unwrap(), None);
        assert_eq!(language_code("Auto").unwrap(), None);
        assert!(language_code("en&x=1").is_err());
        assert!(language_code(&"a".repeat(17)).is_err());
        let s = veilr_contract::SttSettings::default();
        assert_eq!(stt_config(&s).language, "en");
        assert_eq!(stt_config(&s).model, None);
        assert!(stt_config(&s).vocabulary.is_empty());
    }

    #[test]
    fn urls_and_models() {
        assert!(check_rest_url("https://api.openai.com/v1").is_ok());
        assert!(check_rest_url("http://127.0.0.1:8080").is_ok());
        assert!(check_rest_url("http://10.0.0.1/").is_err());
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
        assert_eq!(
            ids,
            [
                SttEngineId::Deepgram,
                SttEngineId::OpenAi,
                SttEngineId::Groq,
                SttEngineId::Gemini
            ]
        );
    }
}
