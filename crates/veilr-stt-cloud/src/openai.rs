//! OpenAI transcription (STT-005) and Groq's OpenAI-compatible Whisper endpoint
//! (STT-006), on the shared [utterance path](crate::utterance).
//!
//! Verified against the OpenAI and Groq speech-to-text references in November 2026:
//! `POST {base}/audio/transcriptions`, `Authorization: Bearer <key>`, multipart fields
//! `file` (a `.wav` filename), `model`, `language` (ISO-639-1) and `response_format=json`;
//! the answer is `{"text": ".."}`. Uploads are capped at 25 MB, far above a 15 s
//! utterance (about 480 KB). OpenAI's `gpt-transcribe` takes the language as
//! `languages[]` instead of `language`.
//!
//! The user's vocabulary goes in the optional `prompt` field, which both services
//! document for spelling names and jargon. Groq caps the prompt at 224 tokens and
//! Whisper reads only its last 224, so the list is kept under [`MAX_PROMPT_CHARS`]
//! (checked December 2026).

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::multipart::{Form, Part};
use url::Url;
use veilr_contract::{SttConfig, SttEngineId};

use crate::keys::{require_key, GROQ_KEY_ID, OPENAI_KEY_ID};
use crate::utterance::Transcriber;
use crate::{check_model, check_rest_url, language_code, KeySource, SttError};

/// OpenAI API base.
pub const OPENAI_BASE_URL: &str = "https://api.openai.com/v1";
/// Groq's OpenAI-compatible API base.
pub const GROQ_BASE_URL: &str = "https://api.groq.com/openai/v1";
/// Path of the transcription endpoint, under the base.
pub const TRANSCRIPTIONS_PATH: &str = "/audio/transcriptions";
/// OpenAI model used when the settings name none (OpenAI's recommended model).
pub const OPENAI_DEFAULT_MODEL: &str = "gpt-transcribe";
/// Groq model used when the settings name none.
pub const GROQ_DEFAULT_MODEL: &str = "whisper-large-v3-turbo";
/// Whole-request timeout for one utterance.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest response body we read.
const MAX_BODY: usize = 256 * 1024;
/// Longest vocabulary prompt, in characters: well under the 224-token prompt cap.
pub const MAX_PROMPT_CHARS: usize = 600;

/// An OpenAI-style `/audio/transcriptions` client.
pub struct OpenAiTranscriber {
    id: SttEngineId,
    name: &'static str,
    key_id: &'static str,
    default_model: &'static str,
    base_url: Url,
    keys: Arc<dyn KeySource>,
    http: reqwest::Client,
}

impl OpenAiTranscriber {
    /// OpenAI, keyed by the `openai` provider's key.
    pub fn openai(keys: Arc<dyn KeySource>, http: reqwest::Client) -> Self {
        Self::build(
            SttEngineId::OpenAi,
            "OpenAI",
            OPENAI_KEY_ID,
            OPENAI_DEFAULT_MODEL,
            OPENAI_BASE_URL,
            keys,
            http,
        )
    }

    /// Groq, keyed by the `openai_compat:groq` provider's key.
    pub fn groq(keys: Arc<dyn KeySource>, http: reqwest::Client) -> Self {
        Self::build(
            SttEngineId::Groq,
            "Groq",
            GROQ_KEY_ID,
            GROQ_DEFAULT_MODEL,
            GROQ_BASE_URL,
            keys,
            http,
        )
    }

    fn build(
        id: SttEngineId,
        name: &'static str,
        key_id: &'static str,
        default_model: &'static str,
        base: &str,
        keys: Arc<dyn KeySource>,
        http: reqwest::Client,
    ) -> Self {
        Self {
            id,
            name,
            key_id,
            default_model,
            // The built-in constants always parse.
            base_url: Url::parse(base).unwrap_or_else(|_| unreachable!("valid constant")),
            keys,
            http,
        }
    }

    /// Points the client at another base URL (tests, gateways).
    pub fn with_base_url(mut self, base: &str) -> Result<Self, SttError> {
        self.base_url = check_rest_url(base)?;
        Ok(self)
    }

    fn model<'a>(&'a self, cfg: &'a SttConfig) -> Result<&'a str, SttError> {
        check_model(cfg.model.as_deref().unwrap_or(self.default_model))
    }

    fn form(&self, wav: Vec<u8>, cfg: &SttConfig) -> Result<Form, SttError> {
        let model = self.model(cfg)?.to_owned();
        let file = Part::bytes(wav)
            .file_name("utterance.wav")
            .mime_str("audio/wav")
            .map_err(|e| SttError::Config(e.to_string()))?;
        let mut form = Form::new()
            .part("file", file)
            .text("response_format", "json")
            .text("temperature", "0");
        // These endpoints take ISO-639-1: "en-US" -> "en".
        if let Some(lang) = language_code(&cfg.language)? {
            let iso = lang.split('-').next().unwrap_or(&lang).to_ascii_lowercase();
            let field = if model.starts_with("gpt-transcribe") {
                "languages[]"
            } else {
                "language"
            };
            form = form.text(field, iso);
        }
        if let Some(list) = crate::vocabulary_list(&cfg.vocabulary, MAX_PROMPT_CHARS) {
            form = form.text("prompt", format!("Vocabulary: {list}."));
        }
        Ok(form.text("model", model))
    }
}

#[async_trait]
impl Transcriber for OpenAiTranscriber {
    fn engine_id(&self) -> SttEngineId {
        self.id
    }

    fn name(&self) -> &'static str {
        self.name
    }

    fn check(&self, cfg: &SttConfig) -> Result<(), SttError> {
        self.model(cfg)?;
        language_code(&cfg.language)?;
        Ok(())
    }

    async fn transcribe(&self, wav: Vec<u8>, cfg: &SttConfig) -> Result<String, SttError> {
        let key = require_key(&self.keys, self.key_id).await?;
        let url = format!(
            "{}{TRANSCRIPTIONS_PATH}",
            self.base_url.as_str().trim_end_matches('/')
        );
        let resp = self
            .http
            .post(url)
            .bearer_auth(key.trim())
            .timeout(REQUEST_TIMEOUT)
            .multipart(self.form(wav, cfg)?)
            .send()
            .await
            .map_err(|e| SttError::from_reqwest(&e))?;
        let v = crate::read_json(resp, MAX_BODY).await?;
        v.get("text")
            .and_then(|t| t.as_str())
            .map(|t| t.trim().to_owned())
            .ok_or_else(|| SttError::Decode("the response has no \"text\" field".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MemoryKeys;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, Request, ResponseTemplate};

    fn http() -> reqwest::Client {
        veilr_llm::build_client(&veilr_llm::HttpOptions::default()).unwrap()
    }

    fn body_text(r: &Request) -> String {
        String::from_utf8_lossy(&r.body).into_owned()
    }

    #[tokio::test]
    async fn openai_fixture() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/audio/transcriptions"))
            .and(header("authorization", "Bearer sk-test-000"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_string(include_str!("../tests/fixtures/openai_transcription.json")),
            )
            .expect(1)
            .mount(&server)
            .await;
        let keys = Arc::new(MemoryKeys::new().with(OPENAI_KEY_ID, "sk-test-000"));
        let t = OpenAiTranscriber::openai(keys, http())
            .with_base_url(&format!("{}/v1", server.uri()))
            .unwrap();
        let cfg = SttConfig {
            language: "en-US".into(),
            ..Default::default()
        };
        let text = t
            .transcribe(crate::audio::wav_16k_mono(&[0.0; 1600]), &cfg)
            .await
            .unwrap();
        assert_eq!(text, "Can you walk me through a project you're proud of?");

        let req = &server.received_requests().await.unwrap()[0];
        let ct = req.headers.get("content-type").unwrap().to_str().unwrap();
        assert!(ct.starts_with("multipart/form-data"), "{ct}");
        let body = body_text(req);
        assert!(
            body.contains("name=\"model\"\r\n\r\ngpt-transcribe"),
            "{body}"
        );
        assert!(
            body.contains("name=\"languages[]\"\r\n\r\nen\r\n"),
            "{body}"
        );
        assert!(body.contains("filename=\"utterance.wav\""), "{body}");
        assert!(body.contains("Content-Type: audio/wav"), "{body}");
        assert!(body.contains("RIFF"), "WAV bytes are uploaded");
        assert!(
            !body.contains("name=\"prompt\""),
            "no vocabulary, no prompt"
        );
    }

    #[tokio::test]
    async fn vocabulary_goes_in_the_prompt_field() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/audio/transcriptions"))
            .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"text":"ok"}"#))
            .mount(&server)
            .await;
        let keys = Arc::new(MemoryKeys::new().with(OPENAI_KEY_ID, "sk-test-000"));
        let t = OpenAiTranscriber::openai(keys, http())
            .with_base_url(&format!("{}/v1", server.uri()))
            .unwrap();
        let cfg = SttConfig {
            language: "en".into(),
            vocabulary: vec!["Veilr".into(), "Kubernetes".into()],
            ..Default::default()
        };
        t.transcribe(crate::audio::wav_16k_mono(&[0.0; 1600]), &cfg)
            .await
            .unwrap();
        let body = body_text(&server.received_requests().await.unwrap()[0]);
        assert!(
            body.contains("name=\"prompt\"\r\n\r\nVocabulary: Veilr, Kubernetes.\r\n"),
            "{body}"
        );
    }

    #[tokio::test]
    async fn groq_fixture_uses_language_field() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/openai/v1/audio/transcriptions"))
            .and(header("authorization", "Bearer gsk-test-000"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_string(include_str!("../tests/fixtures/groq_transcription.json")),
            )
            .mount(&server)
            .await;
        let keys = Arc::new(MemoryKeys::new().with(GROQ_KEY_ID, "gsk-test-000"));
        let t = OpenAiTranscriber::groq(keys, http())
            .with_base_url(&format!("{}/openai/v1", server.uri()))
            .unwrap();
        let cfg = SttConfig {
            language: "de".into(),
            ..Default::default()
        };
        let text = t
            .transcribe(crate::audio::wav_16k_mono(&[0.0; 1600]), &cfg)
            .await
            .unwrap();
        assert_eq!(text, "Welcome, let's get started.");
        let body = body_text(&server.received_requests().await.unwrap()[0]);
        assert!(body.contains("whisper-large-v3-turbo"), "{body}");
        assert!(body.contains("name=\"language\"\r\n\r\nde\r\n"), "{body}");
    }

    #[tokio::test]
    async fn errors_map_and_never_leak_the_key() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(401).set_body_string(
                r#"{"error":{"message":"Incorrect API key provided: sk-test-0000000000000000000000"}}"#,
            ))
            .mount(&server)
            .await;
        let keys =
            Arc::new(MemoryKeys::new().with(OPENAI_KEY_ID, "sk-test-0000000000000000000000"));
        let t = OpenAiTranscriber::openai(keys, http())
            .with_base_url(&server.uri())
            .unwrap();
        let e = t
            .transcribe(Vec::new(), &SttConfig::default())
            .await
            .unwrap_err();
        assert_eq!(e.code(), veilr_contract::ErrorCode::InvalidKey);
        assert!(!format!("{e:?}").contains("sk-test-0000000000000000000000"));

        let none = OpenAiTranscriber::openai(Arc::new(MemoryKeys::new()), http());
        assert_eq!(
            none.transcribe(Vec::new(), &SttConfig::default()).await,
            Err(SttError::NoKey)
        );
    }

    #[test]
    fn check_rejects_bad_settings() {
        let t = OpenAiTranscriber::openai(Arc::new(MemoryKeys::new()), http());
        assert!(t.check(&SttConfig::default()).is_ok());
        let bad_lang = SttConfig {
            language: "en; drop".into(),
            ..Default::default()
        };
        assert!(t.check(&bad_lang).is_err());
        let bad_model = SttConfig {
            model: Some("../x".into()),
            ..Default::default()
        };
        assert!(t.check(&bad_model).is_err());
        assert!(
            OpenAiTranscriber::openai(Arc::new(MemoryKeys::new()), http())
                .with_base_url("http://example.com/v1")
                .is_err()
        );
    }
}
