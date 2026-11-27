//! Google Gemini adapter: `models/{model}:streamGenerateContent?alt=sse` (LLM-001,
//! SRS §5.4).
//!
//! Verified against the Gemini API reference in November 2026: body fields `contents`,
//! `systemInstruction`, `generationConfig.maxOutputTokens/temperature`, images as
//! `inlineData {mimeType, data}`; each SSE event is a `GenerateContentResponse` with
//! `candidates[].content.parts[].text`, `finishReason`, `usageMetadata` and
//! `promptFeedback.blockReason`. The key goes in the `x-goog-api-key` header, never the
//! URL, so it can't leak through logged URLs.

use futures_util::stream::{BoxStream, StreamExt};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use veilr_contract::{ErrorCode, ModelInfo, ProviderConfig};

use crate::provider::{
    join, message_from_value, parse_json, send, temperature_json, u32_at, validate_base_url,
};
use crate::sse::{delta_stream, EventParser, SseEvent, Step};
use crate::{ApiKey, ChatDelta, ChatRequest, ContentPart, LlmError, LlmProvider, ProviderId, Role};

/// Default API base (with version).
pub const BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";
/// Header carrying the key.
pub const KEY_HEADER: &str = "x-goog-api-key";
/// Most model pages we follow when listing.
const MAX_MODEL_PAGES: usize = 10;

/// `finishReason`s that mean the answer was blocked.
const BLOCKED_FINISH: &[&str] = &[
    "SAFETY",
    "RECITATION",
    "BLOCKLIST",
    "PROHIBITED_CONTENT",
    "SPII",
    "IMAGE_SAFETY",
];

/// The Gemini adapter.
#[derive(Clone, Debug)]
pub struct GeminiProvider {
    id: ProviderId,
    base_url: url::Url,
    key: ApiKey,
    http: reqwest::Client,
}

/// Model ids go into the URL path, so only allow the characters Google uses.
fn model_path(model: &str) -> Result<&str, LlmError> {
    let m = model.strip_prefix("models/").unwrap_or(model);
    if !m.is_empty()
        && m.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
    {
        Ok(m)
    } else {
        Err(LlmError::Config(format!(
            "\"{model}\" is not a valid Gemini model id"
        )))
    }
}

impl GeminiProvider {
    /// Creates the adapter. `cfg.base_url` overrides [`BASE_URL`] (tests, gateways).
    pub fn new(cfg: &ProviderConfig, key: ApiKey, http: reqwest::Client) -> Result<Self, LlmError> {
        if key.expose().is_empty() {
            return Err(LlmError::Config("no API key is stored".into()));
        }
        let raw = cfg
            .base_url
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(BASE_URL);
        Ok(Self {
            id: ProviderId::new(cfg.id.clone()),
            base_url: validate_base_url(raw, cfg.allow_insecure_http)?,
            key,
            http,
        })
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, join(&self.base_url, path))
            .header(KEY_HEADER, self.key.expose())
    }

    /// Builds the JSON body for `req`.
    pub fn request_body(req: &ChatRequest) -> Value {
        let contents: Vec<Value> = req
            .messages
            .iter()
            .map(|m| {
                let role = match m.role {
                    Role::User => "user",
                    Role::Assistant => "model",
                };
                let parts: Vec<Value> = m
                    .parts
                    .iter()
                    .map(|p| match p {
                        ContentPart::Text(t) => json!({"text": t}),
                        ContentPart::Image { .. } => {
                            let (mime, data) = p.image_base64().unwrap_or_default();
                            json!({"inlineData": {"mimeType": mime, "data": data}})
                        }
                    })
                    .collect();
                json!({"role": role, "parts": parts})
            })
            .collect();
        let mut gen = json!({"maxOutputTokens": req.max_output_tokens});
        if let Some(t) = req.temperature {
            gen["temperature"] = temperature_json(t);
        }
        let mut body = json!({"contents": contents, "generationConfig": gen});
        if !req.system.is_empty() {
            body["systemInstruction"] = json!({"parts": [{"text": req.system}]});
        }
        body
    }
}

/// Maps a Google RPC `status` to a category.
fn code_for_status_name(s: &str) -> ErrorCode {
    match s {
        "UNAUTHENTICATED" | "PERMISSION_DENIED" => ErrorCode::InvalidKey,
        "NOT_FOUND" => ErrorCode::ModelNotFound,
        "RESOURCE_EXHAUSTED" => ErrorCode::RateLimited,
        "UNAVAILABLE" | "INTERNAL" => ErrorCode::Server,
        "DEADLINE_EXCEEDED" => ErrorCode::Timeout,
        _ => ErrorCode::Internal,
    }
}

/// Parses `GenerateContentResponse` events.
#[derive(Debug, Default)]
pub struct GeminiEventParser {
    usage: Option<(u32, u32)>,
}

impl EventParser for GeminiEventParser {
    fn on_event(&mut self, ev: &SseEvent) -> Result<Step, LlmError> {
        if ev.data.trim().is_empty() {
            return Ok(Step::Continue(Vec::new()));
        }
        let v = parse_json(&ev.data)?;
        if let Some(err) = v.get("error") {
            let status = err
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let msg = message_from_value(&v).unwrap_or_else(|| status.to_owned());
            return Err(LlmError::Stream {
                code: code_for_status_name(status),
                message: crate::error::clean_message(&msg),
            });
        }
        if let Some(reason) = v
            .pointer("/promptFeedback/blockReason")
            .and_then(Value::as_str)
        {
            return Err(LlmError::Refused(format!("prompt blocked ({reason})")));
        }
        if let Some(u) = v.get("usageMetadata") {
            // Thinking tokens are billed as output.
            let out =
                u32_at(u, "candidatesTokenCount").saturating_add(u32_at(u, "thoughtsTokenCount"));
            self.usage = Some((u32_at(u, "promptTokenCount"), out));
        }
        let mut out = Vec::new();
        if let Some(c) = v.get("candidates").and_then(|c| c.get(0)) {
            if let Some(parts) = c.pointer("/content/parts").and_then(Value::as_array) {
                for p in parts {
                    // Skip thought summaries; only the answer is shown.
                    if p.get("thought").and_then(Value::as_bool) == Some(true) {
                        continue;
                    }
                    if let Some(t) = p
                        .get("text")
                        .and_then(Value::as_str)
                        .filter(|t| !t.is_empty())
                    {
                        out.push(ChatDelta::Text(t.to_owned()));
                    }
                }
            }
            if let Some(reason) = c.get("finishReason").and_then(Value::as_str) {
                if BLOCKED_FINISH.contains(&reason) {
                    return Err(LlmError::Refused(format!("answer blocked ({reason})")));
                }
            }
        }
        Ok(Step::Continue(out))
    }

    fn on_eof(&mut self) -> Result<Vec<ChatDelta>, LlmError> {
        Ok(self
            .usage
            .map(|(input_tokens, output_tokens)| ChatDelta::Usage {
                input_tokens,
                output_tokens,
            })
            .into_iter()
            .collect())
    }
}

#[async_trait::async_trait]
impl LlmProvider for GeminiProvider {
    fn id(&self) -> ProviderId {
        self.id.clone()
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        let mut out = Vec::new();
        let mut page: Option<String> = None;
        for _ in 0..MAX_MODEL_PAGES {
            let mut rb = self
                .request(reqwest::Method::GET, "/models")
                .query(&[("pageSize", "1000")]);
            if let Some(p) = &page {
                rb = rb.query(&[("pageToken", p.as_str())]);
            }
            let resp = send(rb, &CancellationToken::new()).await?;
            let v: Value = resp.json().await.map_err(|e| LlmError::from_reqwest(&e))?;
            for m in v
                .get("models")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let chat = m
                    .get("supportedGenerationMethods")
                    .and_then(Value::as_array)
                    .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("generateContent")));
                let Some(name) = m.get("name").and_then(Value::as_str) else {
                    continue;
                };
                if !chat {
                    continue;
                }
                let id = name.strip_prefix("models/").unwrap_or(name).to_owned();
                out.push(ModelInfo {
                    // Gemini chat models are multimodal; Gemma models are text-only here.
                    vision: id.starts_with("gemini"),
                    id,
                    name: m
                        .get("displayName")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    context_tokens: m
                        .get("inputTokenLimit")
                        .and_then(Value::as_u64)
                        .and_then(|n| u32::try_from(n).ok()),
                    free: false,
                });
            }
            page = v
                .get("nextPageToken")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            if page.is_none() {
                break;
            }
        }
        Ok(out)
    }

    async fn test(&self) -> Result<(), LlmError> {
        self.list_models().await.map(|_| ())
    }

    async fn stream(
        &self,
        req: ChatRequest,
        cancel: CancellationToken,
    ) -> Result<BoxStream<'static, Result<ChatDelta, LlmError>>, LlmError> {
        let path = format!("/models/{}:streamGenerateContent", model_path(&req.model)?);
        let rb = self
            .request(reqwest::Method::POST, &path)
            .query(&[("alt", "sse")])
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .json(&Self::request_body(&req));
        let resp = send(rb, &cancel).await?;
        Ok(delta_stream(resp.bytes_stream(), GeminiEventParser::default(), cancel).boxed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ChatMessage;

    #[test]
    fn body_shape_with_image() {
        let req = ChatRequest {
            model: "gemini-test".into(),
            system: "sys".into(),
            messages: vec![
                ChatMessage::user("hi"),
                ChatMessage::assistant("hello"),
                ChatMessage::user("see")
                    .with_part(ContentPart::image("image/png", vec![1u8, 2, 3])),
            ],
            max_output_tokens: 50,
            temperature: None,
            conversation_id: None,
        };
        assert_eq!(
            GeminiProvider::request_body(&req),
            json!({
                "systemInstruction": {"parts": [{"text": "sys"}]},
                "generationConfig": {"maxOutputTokens": 50},
                "contents": [
                    {"role": "user", "parts": [{"text": "hi"}]},
                    {"role": "model", "parts": [{"text": "hello"}]},
                    {"role": "user", "parts": [
                        {"text": "see"},
                        {"inlineData": {"mimeType": "image/png", "data": "AQID"}}
                    ]}
                ]
            })
        );
    }

    #[test]
    fn model_ids_are_checked() {
        assert_eq!(
            model_path("models/gemini-2.5-flash").ok(),
            Some("gemini-2.5-flash")
        );
        assert!(model_path("../../evil?x=").is_err());
        assert!(model_path("").is_err());
    }
}
