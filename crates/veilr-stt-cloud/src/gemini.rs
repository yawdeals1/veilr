//! Gemini transcription through audio input (STT-006), on the shared
//! [utterance path](crate::utterance).
//!
//! Uses `POST {base}/models/{model}:generateContent` with the key in the
//! `x-goog-api-key` header (never the URL), the same API `veilr-llm`'s Gemini adapter
//! uses. The utterance goes inline as `inlineData {mimeType: "audio/wav", data: <base64>}`
//! next to a short instruction; the text is `candidates[0].content.parts[].text`.
//! Inline requests are capped at 20 MB, far above a 15 s utterance. `audio/wav` is a
//! documented Gemini audio type (checked November 2026).

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use serde_json::json;
use url::Url;
use veilr_contract::{SttConfig, SttEngineId};

use crate::keys::{require_key, GEMINI_KEY_ID};
use crate::utterance::Transcriber;
use crate::{check_model, check_rest_url, language_code, KeySource, SttError};

/// Gemini API base (with version).
pub const BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";
/// Header carrying the key.
pub const KEY_HEADER: &str = "x-goog-api-key";
/// Model used when the settings name none.
pub const DEFAULT_MODEL: &str = "gemini-2.5-flash";
/// Whole-request timeout for one utterance.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest response body we read.
const MAX_BODY: usize = 256 * 1024;
/// Gemini answers this when told there's no speech.
const NO_SPEECH: &str = "[no speech]";
/// Longest vocabulary list in the instruction, in characters.
const MAX_VOCABULARY_CHARS: usize = 1000;

/// Gemini audio-input transcriber.
pub struct GeminiTranscriber {
    base_url: Url,
    keys: Arc<dyn KeySource>,
    http: reqwest::Client,
}

impl GeminiTranscriber {
    /// Gemini, keyed by the `gemini` provider's key.
    pub fn new(keys: Arc<dyn KeySource>, http: reqwest::Client) -> Self {
        Self {
            // The built-in constant always parses.
            base_url: Url::parse(BASE_URL).unwrap_or_else(|_| unreachable!("valid constant")),
            keys,
            http,
        }
    }

    /// Points the client at another base URL (tests, gateways).
    pub fn with_base_url(mut self, base: &str) -> Result<Self, SttError> {
        self.base_url = check_rest_url(base)?;
        Ok(self)
    }

    fn model(cfg: &SttConfig) -> Result<&str, SttError> {
        let m = cfg.model.as_deref().unwrap_or(DEFAULT_MODEL);
        check_model(m.strip_prefix("models/").unwrap_or(m))
    }

    /// The instruction sent with the audio.
    fn prompt(cfg: &SttConfig) -> Result<String, SttError> {
        let lang = match language_code(&cfg.language)? {
            Some(l) => format!(" The speech is in language \"{l}\"."),
            None => String::new(),
        };
        let vocab = match crate::vocabulary_list(&cfg.vocabulary, MAX_VOCABULARY_CHARS) {
            Some(list) => format!(
                " These names and terms may come up; when you hear one, spell it exactly \
                 like this: {list}."
            ),
            None => String::new(),
        };
        Ok(format!(
            "Transcribe this audio verbatim.{lang}{vocab} Reply with only the transcript, no \
             commentary, labels or timestamps. If there is no speech, reply {NO_SPEECH}."
        ))
    }
}

#[async_trait]
impl Transcriber for GeminiTranscriber {
    fn engine_id(&self) -> SttEngineId {
        SttEngineId::Gemini
    }

    fn name(&self) -> &'static str {
        "Gemini"
    }

    fn check(&self, cfg: &SttConfig) -> Result<(), SttError> {
        Self::model(cfg)?;
        Self::prompt(cfg)?;
        Ok(())
    }

    async fn transcribe(&self, wav: Vec<u8>, cfg: &SttConfig) -> Result<String, SttError> {
        let key = require_key(&self.keys, GEMINI_KEY_ID).await?;
        let url = format!(
            "{}/models/{}:generateContent",
            self.base_url.as_str().trim_end_matches('/'),
            Self::model(cfg)?
        );
        let body = json!({
            "contents": [{
                "role": "user",
                "parts": [
                    { "text": Self::prompt(cfg)? },
                    { "inlineData": {
                        "mimeType": "audio/wav",
                        "data": base64::engine::general_purpose::STANDARD.encode(&wav),
                    } }
                ]
            }],
            "generationConfig": { "temperature": 0 }
        });
        drop(wav);
        let resp = self
            .http
            .post(url)
            .header(KEY_HEADER, key.trim())
            .timeout(REQUEST_TIMEOUT)
            .json(&body)
            .send()
            .await
            .map_err(|e| SttError::from_reqwest(&e))?;
        let v = crate::read_json(resp, MAX_BODY).await?;
        let Some(parts) = v
            .pointer("/candidates/0/content/parts")
            .and_then(|p| p.as_array())
        else {
            if let Some(reason) = v
                .pointer("/promptFeedback/blockReason")
                .and_then(|r| r.as_str())
            {
                return Err(SttError::Decode(format!(
                    "Gemini blocked the audio ({reason})"
                )));
            }
            // No candidate content (for example finishReason without parts): no text.
            return Ok(String::new());
        };
        let text: String = parts
            .iter()
            .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
            .collect();
        let text = text.trim();
        Ok(if text.eq_ignore_ascii_case(NO_SPEECH) {
            String::new()
        } else {
            text.to_owned()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MemoryKeys;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn http() -> reqwest::Client {
        veilr_llm::build_client(&veilr_llm::HttpOptions::default()).unwrap()
    }

    async fn run(body: &str, cfg: &SttConfig) -> (Result<String, SttError>, serde_json::Value) {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1beta/models/gemini-2.5-flash:generateContent"))
            .and(header("x-goog-api-key", "test-gemini-000"))
            .respond_with(ResponseTemplate::new(200).set_body_string(body))
            .mount(&server)
            .await;
        let keys = Arc::new(MemoryKeys::new().with(GEMINI_KEY_ID, "test-gemini-000"));
        let t = GeminiTranscriber::new(keys, http())
            .with_base_url(&format!("{}/v1beta", server.uri()))
            .unwrap();
        let r = t
            .transcribe(crate::audio::wav_16k_mono(&[0.0; 160]), cfg)
            .await;
        let sent = server
            .received_requests()
            .await
            .unwrap()
            .first()
            .map(|r| serde_json::from_slice(&r.body).unwrap())
            .unwrap_or_default();
        (r, sent)
    }

    #[tokio::test]
    async fn gemini_fixture() {
        let with_vocab = SttConfig {
            language: "en".into(),
            vocabulary: vec!["Veilr".into()],
            ..Default::default()
        };
        let p = GeminiTranscriber::prompt(&with_vocab).unwrap();
        assert!(p.contains("spell it exactly like this: Veilr."), "{p}");
        let cfg = SttConfig {
            language: "en".into(),
            ..Default::default()
        };
        assert!(!GeminiTranscriber::prompt(&cfg).unwrap().contains("spell"));
        let (r, sent) = run(
            include_str!("../tests/fixtures/gemini_transcription.json"),
            &cfg,
        )
        .await;
        assert_eq!(r.unwrap(), "How would you handle a production outage?");
        let parts = &sent["contents"][0]["parts"];
        assert!(parts[0]["text"].as_str().unwrap().contains("\"en\""));
        assert_eq!(parts[1]["inlineData"]["mimeType"], "audio/wav");
        let data = parts[1]["inlineData"]["data"].as_str().unwrap();
        let wav = base64::engine::general_purpose::STANDARD
            .decode(data)
            .unwrap();
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(wav.len(), 44 + 320);
    }

    #[tokio::test]
    async fn no_speech_and_empty_candidates_are_empty_text() {
        let cfg = SttConfig::default();
        let (r, _) = run(
            r#"{"candidates":[{"content":{"parts":[{"text":"[No speech]\n"}]}}]}"#,
            &cfg,
        )
        .await;
        assert_eq!(r.unwrap(), "");
        let (r, _) = run(r#"{"candidates":[{"finishReason":"STOP"}]}"#, &cfg).await;
        assert_eq!(r.unwrap(), "");
        let (r, _) = run(r#"{"promptFeedback":{"blockReason":"OTHER"}}"#, &cfg).await;
        assert!(matches!(r, Err(SttError::Decode(_))));
    }

    #[tokio::test]
    async fn bad_key_maps_to_invalid_key() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(400).set_body_string(
                r#"{"error":{"code":400,"message":"API key not valid. Please pass a valid API key.","status":"INVALID_ARGUMENT","details":[{"reason":"API_KEY_INVALID"}]}}"#,
            ))
            .mount(&server)
            .await;
        let keys = Arc::new(MemoryKeys::new().with(GEMINI_KEY_ID, "test-gemini-000"));
        let t = GeminiTranscriber::new(keys, http())
            .with_base_url(&server.uri())
            .unwrap();
        let e = t
            .transcribe(Vec::new(), &SttConfig::default())
            .await
            .unwrap_err();
        assert_eq!(e.code(), veilr_contract::ErrorCode::InvalidKey);
    }
}
