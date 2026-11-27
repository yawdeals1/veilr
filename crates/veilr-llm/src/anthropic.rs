//! Anthropic Messages API adapter (LLM-001, SRS §5.4).
//!
//! Verified against the Anthropic API docs in November 2026: `POST /v1/messages` with
//! `x-api-key` and `anthropic-version`; SSE events `message_start`, `content_block_*`,
//! `message_delta` (cumulative `usage`, `stop_reason`), `message_stop`, `ping`, `error`;
//! images as `{"type":"image","source":{"type":"base64","media_type","data"}}`.
//!
//! We pin `anthropic-version: 2023-06-01`, which accepts `temperature`. The docs list a
//! newer version (`2026-10-21`) that removes `temperature`; moving to it is a one-line
//! change here plus dropping the field from the body.

use futures_util::stream::{BoxStream, StreamExt};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use veilr_contract::{ErrorCode, ModelInfo, ProviderConfig};

use crate::provider::{
    join, message_from_value, parse_json, send, temperature_json, u32_at, validate_base_url,
};
use crate::sse::{delta_stream, EventParser, SseEvent, Step};
use crate::{ApiKey, ChatDelta, ChatRequest, ContentPart, LlmError, LlmProvider, ProviderId, Role};

/// Default API base.
pub const BASE_URL: &str = "https://api.anthropic.com";
/// Messages path.
pub const MESSAGES_PATH: &str = "/v1/messages";
/// Models path.
pub const MODELS_PATH: &str = "/v1/models";
/// API version header value.
pub const API_VERSION: &str = "2023-06-01";
/// Header carrying the key.
pub const KEY_HEADER: &str = "x-api-key";
/// Header carrying the version.
pub const VERSION_HEADER: &str = "anthropic-version";

/// The Anthropic adapter.
#[derive(Clone, Debug)]
pub struct AnthropicProvider {
    id: ProviderId,
    base_url: url::Url,
    key: ApiKey,
    http: reqwest::Client,
}

impl AnthropicProvider {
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
            .header(VERSION_HEADER, API_VERSION)
    }

    /// Builds the JSON body for `req`.
    pub fn request_body(req: &ChatRequest) -> Value {
        let messages: Vec<Value> = req
            .messages
            .iter()
            .map(|m| {
                let role = match m.role {
                    Role::User => "user",
                    Role::Assistant => "assistant",
                };
                let content: Vec<Value> = m
                    .parts
                    .iter()
                    .map(|p| match p {
                        ContentPart::Text(t) => json!({"type": "text", "text": t}),
                        ContentPart::Image { .. } => {
                            let (mime, data) = p.image_base64().unwrap_or_default();
                            json!({
                                "type": "image",
                                "source": {"type": "base64", "media_type": mime, "data": data}
                            })
                        }
                    })
                    .collect();
                json!({"role": role, "content": content})
            })
            .collect();
        let mut body = json!({
            "model": req.model,
            "max_tokens": req.max_output_tokens,
            "messages": messages,
            "stream": true,
        });
        if !req.system.is_empty() {
            body["system"] = json!(req.system);
        }
        if let Some(t) = req.temperature {
            body["temperature"] = temperature_json(t);
        }
        body
    }
}

/// Maps an Anthropic `error.type` to a category.
fn code_for_error_type(t: &str) -> ErrorCode {
    match t {
        "authentication_error" | "permission_error" => ErrorCode::InvalidKey,
        "not_found_error" => ErrorCode::ModelNotFound,
        "rate_limit_error" => ErrorCode::RateLimited,
        "overloaded_error" | "api_error" => ErrorCode::Server,
        "timeout_error" => ErrorCode::Timeout,
        _ => ErrorCode::Internal,
    }
}

/// Parses Messages API stream events.
#[derive(Debug, Default)]
pub struct AnthropicEventParser {
    input_tokens: u32,
    output_tokens: u32,
}

impl AnthropicEventParser {
    fn take_usage(&mut self, u: &Value) {
        // `message_delta` usage is cumulative; a missing field keeps the previous value.
        if u.get("input_tokens").is_some() {
            self.input_tokens = u32_at(u, "input_tokens");
        }
        if u.get("output_tokens").is_some() {
            self.output_tokens = u32_at(u, "output_tokens");
        }
    }

    fn usage(&self) -> ChatDelta {
        ChatDelta::Usage {
            input_tokens: self.input_tokens,
            output_tokens: self.output_tokens,
        }
    }
}

impl EventParser for AnthropicEventParser {
    fn on_event(&mut self, ev: &SseEvent) -> Result<Step, LlmError> {
        match ev.event.as_str() {
            "ping" => Ok(Step::Continue(Vec::new())),
            "message_start" => {
                let v = parse_json(&ev.data)?;
                if let Some(u) = v.pointer("/message/usage") {
                    self.take_usage(u);
                }
                Ok(Step::Continue(Vec::new()))
            }
            "content_block_delta" => {
                let v = parse_json(&ev.data)?;
                let text = v
                    .get("delta")
                    .filter(|d| d.get("type").and_then(Value::as_str) == Some("text_delta"))
                    .and_then(|d| d.get("text"))
                    .and_then(Value::as_str)
                    .filter(|t| !t.is_empty());
                Ok(Step::Continue(
                    text.map(|t| vec![ChatDelta::Text(t.to_owned())])
                        .unwrap_or_default(),
                ))
            }
            "message_delta" => {
                let v = parse_json(&ev.data)?;
                if let Some(u) = v.get("usage") {
                    self.take_usage(u);
                }
                if v.pointer("/delta/stop_reason").and_then(Value::as_str) == Some("refusal") {
                    return Err(LlmError::Refused("the model declined to answer".into()));
                }
                Ok(Step::Continue(Vec::new()))
            }
            "message_stop" => Ok(Step::Finish(vec![self.usage()])),
            "error" => {
                let v = parse_json(&ev.data)?;
                let t = v
                    .pointer("/error/type")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let msg = message_from_value(&v).unwrap_or_else(|| t.to_owned());
                Err(LlmError::Stream {
                    code: code_for_error_type(t),
                    message: crate::error::clean_message(&msg),
                })
            }
            // content_block_start / content_block_stop and future event types.
            _ => Ok(Step::Continue(Vec::new())),
        }
    }

    fn on_eof(&mut self) -> Result<Vec<ChatDelta>, LlmError> {
        Ok(vec![self.usage()])
    }
}

#[async_trait::async_trait]
impl LlmProvider for AnthropicProvider {
    fn id(&self) -> ProviderId {
        self.id.clone()
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        let resp = send(
            self.request(reqwest::Method::GET, MODELS_PATH)
                .query(&[("limit", "1000")]),
            &CancellationToken::new(),
        )
        .await?;
        let v: Value = resp.json().await.map_err(|e| LlmError::from_reqwest(&e))?;
        Ok(v.get("data")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|m| {
                        Some(ModelInfo {
                            id: m.get("id")?.as_str()?.to_owned(),
                            name: m
                                .get("display_name")
                                .and_then(Value::as_str)
                                .map(str::to_owned),
                            // Every model the list returns takes image input.
                            vision: true,
                            context_tokens: m
                                .get("max_input_tokens")
                                .and_then(Value::as_u64)
                                .and_then(|n| u32::try_from(n).ok()),
                            free: false,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    async fn test(&self) -> Result<(), LlmError> {
        self.list_models().await.map(|_| ())
    }

    async fn stream(
        &self,
        req: ChatRequest,
        cancel: CancellationToken,
    ) -> Result<BoxStream<'static, Result<ChatDelta, LlmError>>, LlmError> {
        let rb = self
            .request(reqwest::Method::POST, MESSAGES_PATH)
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .json(&Self::request_body(&req));
        let resp = send(rb, &cancel).await?;
        Ok(delta_stream(resp.bytes_stream(), AnthropicEventParser::default(), cancel).boxed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ChatMessage;

    #[test]
    fn body_shape_with_image() {
        let req = ChatRequest {
            model: "claude-test".into(),
            system: "sys".into(),
            messages: vec![ChatMessage::user("what is this")
                .with_part(ContentPart::image("image/jpeg", vec![255u8, 216, 255]))],
            max_output_tokens: 64,
            temperature: Some(0.4),
            conversation_id: None,
        };
        assert_eq!(
            AnthropicProvider::request_body(&req),
            json!({
                "model": "claude-test",
                "max_tokens": 64,
                "system": "sys",
                "temperature": 0.4,
                "stream": true,
                "messages": [{"role": "user", "content": [
                    {"type": "text", "text": "what is this"},
                    {"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": "/9j/"}}
                ]}]
            })
        );
    }

    #[test]
    fn error_types_map() {
        assert_eq!(code_for_error_type("overloaded_error"), ErrorCode::Server);
        assert_eq!(
            code_for_error_type("authentication_error"),
            ErrorCode::InvalidKey
        );
        assert_eq!(
            code_for_error_type("rate_limit_error"),
            ErrorCode::RateLimited
        );
    }
}
