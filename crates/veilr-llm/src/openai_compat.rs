//! OpenAI Chat Completions adapter, used for OpenAI itself and every OpenAI-compatible
//! endpoint (LLM-001). Adding a compatible provider needs only a [`ProviderConfig`] with a
//! base URL, or a new entry in [`PRESETS`]; no new code (MNT-001).
//!
//! Wire format verified against the OpenAI API reference (Chat Completions, streaming
//! events) in November 2026: `stream: true`, `stream_options.include_usage` (one final
//! chunk with empty `choices` and totals before `data: [DONE]`), `max_completion_tokens`
//! (replaces the deprecated `max_tokens`), images as `image_url` parts with data URLs.

use futures_util::stream::{BoxStream, StreamExt};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use veilr_contract::{ModelInfo, ProviderConfig, ProviderKind};

use crate::provider::{
    check_path_segment, join, message_from_value, parse_json, send, temperature_json, u32_at,
    validate_base_url,
};
use crate::sse::{delta_stream, EventParser, SseEvent, Step};
use crate::{ApiKey, ChatDelta, ChatRequest, ContentPart, LlmError, LlmProvider, ProviderId, Role};
use veilr_contract::ErrorCode;

/// Chat path under the base URL.
pub const CHAT_PATH: &str = "/chat/completions";
/// Model list path under the base URL.
pub const MODELS_PATH: &str = "/models";

/// Which field carries the output cap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaxTokensField {
    /// `max_completion_tokens` (OpenAI; required by reasoning models).
    MaxCompletionTokens,
    /// `max_tokens` (the field most compatible servers understand).
    MaxTokens,
}

impl MaxTokensField {
    fn key(self) -> &'static str {
        match self {
            Self::MaxCompletionTokens => "max_completion_tokens",
            Self::MaxTokens => "max_tokens",
        }
    }
}

/// Defaults for a known OpenAI-compatible provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompatPreset {
    /// Short id, used as `openai_compat:<slug>` (or `openai` for OpenAI itself).
    pub slug: &'static str,
    /// Display name.
    pub name: &'static str,
    /// Default base URL (including the `/v1`-style prefix).
    pub base_url: &'static str,
    /// Whether the provider needs a key.
    pub requires_key: bool,
    /// Output cap field.
    pub max_tokens_field: MaxTokensField,
    /// Send `stream_options.include_usage`.
    pub stream_usage: bool,
}

/// Built-in presets (LLM-001). Base URLs are each provider's documented
/// OpenAI-compatible endpoint; verify when a provider changes its docs.
pub const PRESETS: &[CompatPreset] = &[
    CompatPreset {
        slug: "openai",
        name: "OpenAI",
        base_url: "https://api.openai.com/v1",
        requires_key: true,
        max_tokens_field: MaxTokensField::MaxCompletionTokens,
        stream_usage: true,
    },
    CompatPreset {
        slug: "groq",
        name: "Groq",
        base_url: "https://api.groq.com/openai/v1",
        requires_key: true,
        max_tokens_field: MaxTokensField::MaxCompletionTokens,
        stream_usage: true,
    },
    CompatPreset {
        slug: "deepseek",
        name: "DeepSeek",
        base_url: "https://api.deepseek.com/v1",
        requires_key: true,
        max_tokens_field: MaxTokensField::MaxTokens,
        stream_usage: true,
    },
    CompatPreset {
        slug: "cerebras",
        name: "Cerebras",
        base_url: "https://api.cerebras.ai/v1",
        requires_key: true,
        max_tokens_field: MaxTokensField::MaxCompletionTokens,
        stream_usage: true,
    },
    CompatPreset {
        slug: "openrouter",
        name: "OpenRouter",
        base_url: "https://openrouter.ai/api/v1",
        requires_key: true,
        max_tokens_field: MaxTokensField::MaxTokens,
        stream_usage: true,
    },
    CompatPreset {
        slug: "ollama",
        name: "Ollama",
        base_url: "http://localhost:11434/v1",
        requires_key: false,
        max_tokens_field: MaxTokensField::MaxTokens,
        stream_usage: true,
    },
    CompatPreset {
        slug: "lmstudio",
        name: "LM Studio",
        base_url: "http://localhost:1234/v1",
        requires_key: false,
        max_tokens_field: MaxTokensField::MaxTokens,
        stream_usage: false,
    },
];

/// Looks up a preset by slug.
pub fn preset(slug: &str) -> Option<&'static CompatPreset> {
    PRESETS.iter().find(|p| p.slug.eq_ignore_ascii_case(slug))
}

/// Defaults for a custom base URL: the widest-supported options.
const CUSTOM: CompatPreset = CompatPreset {
    slug: "custom",
    name: "Custom",
    base_url: "",
    requires_key: false,
    max_tokens_field: MaxTokensField::MaxTokens,
    stream_usage: false,
};

/// Resolved settings for one OpenAI-compatible provider.
#[derive(Clone, Debug)]
pub struct OpenAiCompatConfig {
    /// Provider id.
    pub id: ProviderId,
    /// Display name (for error messages).
    pub name: String,
    /// Validated base URL.
    pub base_url: url::Url,
    /// Bearer key; `None` sends no `Authorization` header.
    pub api_key: Option<ApiKey>,
    /// Output cap field.
    pub max_tokens_field: MaxTokensField,
    /// Send `stream_options.include_usage`.
    pub stream_usage: bool,
    /// Extra headers on every request (used by OpenCode Go for `x-opencode-session`).
    pub extra_headers: Vec<(String, String)>,
    /// How the key is sent.
    pub auth: AuthStyle,
    /// How the chat URL is built.
    pub routing: Routing,
}

/// How the API key is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthStyle {
    /// `Authorization: Bearer <key>` (OpenAI and nearly every compatible server).
    Bearer,
    /// The key as the value of a named header (Azure: `api-key`).
    Header(&'static str),
}

/// How request URLs are built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Routing {
    /// `{base}/chat/completions` and `{base}/models`; the model goes in the body.
    Standard,
    /// Azure deployment URLs: `{base}/openai/deployments/{model}/chat/completions?api-version=`.
    /// The model id is the deployment name. There is no key-authenticated deployment
    /// list, so model listing is unsupported (manual entry, F-PR-04).
    AzureDeployment {
        /// `api-version` query value.
        api_version: &'static str,
    },
}

impl OpenAiCompatConfig {
    /// Resolves a stored [`ProviderConfig`]. The preset comes from the id
    /// (`openai`, `openai_compat:<slug>`); `base_url` overrides the preset's URL and is
    /// required when there is no preset. Checks SEC-007.
    pub fn from_provider_config(
        cfg: &ProviderConfig,
        api_key: Option<ApiKey>,
    ) -> Result<Self, LlmError> {
        let preset = match cfg.kind {
            ProviderKind::OpenAi => preset("openai"),
            ProviderKind::OpenaiCompat => cfg
                .id
                .strip_prefix("openai_compat:")
                .and_then(preset)
                .filter(|p| p.slug != "openai"),
            _ => {
                return Err(LlmError::Config(
                    "this provider kind doesn't use the OpenAI-compatible adapter".into(),
                ))
            }
        }
        .copied()
        .unwrap_or(CUSTOM);
        let raw = cfg
            .base_url
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(preset.base_url);
        if raw.is_empty() {
            return Err(LlmError::Config("a base URL is required".into()));
        }
        let base_url = validate_base_url(raw, cfg.allow_insecure_http)?;
        let api_key = api_key.filter(|k| !k.expose().is_empty());
        if cfg.requires_key && api_key.is_none() {
            return Err(LlmError::Config("no API key is stored".into()));
        }
        Ok(Self {
            id: ProviderId::new(cfg.id.clone()),
            name: cfg.name.clone(),
            base_url,
            api_key,
            max_tokens_field: preset.max_tokens_field,
            stream_usage: preset.stream_usage,
            extra_headers: Vec::new(),
            auth: AuthStyle::Bearer,
            routing: Routing::Standard,
        })
    }
}

/// The OpenAI-compatible adapter.
#[derive(Clone, Debug)]
pub struct OpenAiCompatProvider {
    cfg: OpenAiCompatConfig,
    http: reqwest::Client,
}

impl OpenAiCompatProvider {
    /// Creates the adapter over a shared client (see [`crate::build_client`]).
    pub fn new(cfg: OpenAiCompatConfig, http: reqwest::Client) -> Self {
        Self { cfg, http }
    }

    /// The resolved configuration.
    pub fn config(&self) -> &OpenAiCompatConfig {
        &self.cfg
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        let mut rb = self.http.request(method, join(&self.cfg.base_url, path));
        if let Some(k) = &self.cfg.api_key {
            rb = match self.cfg.auth {
                AuthStyle::Bearer => rb.bearer_auth(k.expose()),
                AuthStyle::Header(name) => rb.header(name, k.expose()),
            };
        }
        for (k, v) in &self.cfg.extra_headers {
            rb = rb.header(k, v);
        }
        rb
    }

    /// Builds the JSON body for `req` (public for snapshot tests and the dev CLI).
    pub fn request_body(&self, req: &ChatRequest) -> Value {
        build_body(req, self.cfg.max_tokens_field, self.cfg.stream_usage)
    }
}

fn content_json(parts: &[ContentPart]) -> Value {
    // A lone text part goes as a plain string: every compatible server accepts that.
    if let [ContentPart::Text(t)] = parts {
        return Value::String(t.clone());
    }
    Value::Array(
        parts
            .iter()
            .map(|p| match p {
                ContentPart::Text(t) => json!({"type": "text", "text": t}),
                ContentPart::Image { .. } => {
                    let (mime, b64) = p.image_base64().unwrap_or_default();
                    json!({
                        "type": "image_url",
                        "image_url": {"url": format!("data:{mime};base64,{b64}")}
                    })
                }
            })
            .collect(),
    )
}

fn build_body(req: &ChatRequest, field: MaxTokensField, stream_usage: bool) -> Value {
    let mut messages = Vec::with_capacity(req.messages.len() + 1);
    if !req.system.is_empty() {
        messages.push(json!({"role": "system", "content": req.system}));
    }
    for m in &req.messages {
        let role = match m.role {
            Role::User => "user",
            Role::Assistant => "assistant",
        };
        messages.push(json!({"role": role, "content": content_json(&m.parts)}));
    }
    let mut body = json!({
        "model": req.model,
        "messages": messages,
        "stream": true,
    });
    body[field.key()] = json!(req.max_output_tokens);
    if let Some(t) = req.temperature {
        body["temperature"] = temperature_json(t);
    }
    if stream_usage {
        body["stream_options"] = json!({"include_usage": true});
    }
    body
}

/// Parses `chat.completion.chunk` events.
#[derive(Debug, Default)]
pub struct OpenAiEventParser;

impl EventParser for OpenAiEventParser {
    fn on_event(&mut self, ev: &SseEvent) -> Result<Step, LlmError> {
        let data = ev.data.trim();
        if data == "[DONE]" {
            return Ok(Step::Finish(Vec::new()));
        }
        if data.is_empty() {
            return Ok(Step::Continue(Vec::new()));
        }
        let v = parse_json(data)?;
        if v.get("error").is_some() {
            let msg = message_from_value(&v).unwrap_or_else(|| "unknown error".into());
            return Err(LlmError::Stream {
                code: ErrorCode::Server,
                message: crate::error::clean_message(&msg),
            });
        }
        let mut out = Vec::new();
        if let Some(choice) = v.get("choices").and_then(|c| c.get(0)) {
            if let Some(t) = choice
                .pointer("/delta/content")
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
            {
                out.push(ChatDelta::Text(t.to_owned()));
            }
            if choice.get("finish_reason").and_then(Value::as_str) == Some("content_filter") {
                return Err(LlmError::Refused("blocked by the content filter".into()));
            }
        }
        if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
            out.push(ChatDelta::Usage {
                input_tokens: u32_at(u, "prompt_tokens"),
                output_tokens: u32_at(u, "completion_tokens"),
            });
        }
        Ok(Step::Continue(out))
    }
}

#[async_trait::async_trait]
impl LlmProvider for OpenAiCompatProvider {
    fn id(&self) -> ProviderId {
        self.cfg.id.clone()
    }

    fn lists_models(&self) -> bool {
        self.cfg.routing == Routing::Standard
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        if !self.lists_models() {
            return Ok(Vec::new());
        }
        let resp = send(
            self.request(reqwest::Method::GET, MODELS_PATH),
            &CancellationToken::new(),
        )
        .await?;
        let v: Value = resp.json().await.map_err(|e| LlmError::from_reqwest(&e))?;
        let models = v
            .get("data")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|m| {
                        Some(ModelInfo {
                            id: m.get("id")?.as_str()?.to_owned(),
                            name: m.get("name").and_then(Value::as_str).map(str::to_owned),
                            vision: false,
                            // OpenRouter reports `context_length`.
                            context_tokens: m
                                .get("context_length")
                                .and_then(Value::as_u64)
                                .and_then(|n| u32::try_from(n).ok()),
                            free: false,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(models)
    }

    async fn test(&self) -> Result<(), LlmError> {
        if !self.lists_models() {
            return Err(LlmError::Config(
                "this provider can't list models; test it with a model id".into(),
            ));
        }
        self.list_models().await.map(|_| ())
    }

    async fn stream(
        &self,
        req: ChatRequest,
        cancel: CancellationToken,
    ) -> Result<BoxStream<'static, Result<ChatDelta, LlmError>>, LlmError> {
        self.stream_with_headers(req, cancel, &[]).await
    }
}

impl OpenAiCompatProvider {
    /// [`LlmProvider::stream`] with extra headers for this request only (OpenCode Go's
    /// per-conversation `x-opencode-session`, OCG-005).
    pub async fn stream_with_headers(
        &self,
        req: ChatRequest,
        cancel: CancellationToken,
        headers: &[(&str, String)],
    ) -> Result<BoxStream<'static, Result<ChatDelta, LlmError>>, LlmError> {
        let rb = match self.cfg.routing {
            Routing::Standard => self.request(reqwest::Method::POST, CHAT_PATH),
            Routing::AzureDeployment { api_version } => self
                .request(
                    reqwest::Method::POST,
                    &format!(
                        "/openai/deployments/{}{CHAT_PATH}",
                        check_path_segment(&req.model, "deployment name")?
                    ),
                )
                .query(&[("api-version", api_version)]),
        };
        let mut rb = rb
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .json(&self.request_body(&req));
        for (k, v) in headers {
            rb = rb.header(*k, v);
        }
        let resp = send(rb, &cancel).await?;
        Ok(delta_stream(resp.bytes_stream(), OpenAiEventParser, cancel).boxed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ChatMessage;

    fn cfg(id: &str, kind: ProviderKind, base: Option<&str>, requires_key: bool) -> ProviderConfig {
        ProviderConfig {
            id: id.into(),
            kind,
            name: id.into(),
            base_url: base.map(str::to_owned),
            requires_key,
            allow_insecure_http: false,
        }
    }

    #[test]
    fn presets_resolve_from_id() {
        let c = OpenAiCompatConfig::from_provider_config(
            &cfg("openai_compat:groq", ProviderKind::OpenaiCompat, None, true),
            Some(ApiKey::new("gsk-test-000")),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(c.base_url.as_str(), "https://api.groq.com/openai/v1");

        let o = OpenAiCompatConfig::from_provider_config(
            &cfg(
                "openai_compat:ollama",
                ProviderKind::OpenaiCompat,
                None,
                false,
            ),
            None,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(o.base_url.as_str(), "http://localhost:11434/v1");
        assert!(o.api_key.is_none());

        let openai = OpenAiCompatConfig::from_provider_config(
            &cfg("openai", ProviderKind::OpenAi, None, true),
            Some(ApiKey::new("sk-test-000")),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(openai.max_tokens_field, MaxTokensField::MaxCompletionTokens);
    }

    #[test]
    fn every_preset_url_is_valid() {
        for p in PRESETS {
            assert!(validate_base_url(p.base_url, false).is_ok(), "{}", p.slug);
        }
    }

    #[test]
    fn custom_needs_base_url_and_is_config_only() {
        let missing = OpenAiCompatConfig::from_provider_config(
            &cfg(
                "openai_compat:myproxy",
                ProviderKind::OpenaiCompat,
                None,
                false,
            ),
            None,
        );
        assert!(matches!(missing, Err(LlmError::Config(_))));
        let ok = OpenAiCompatConfig::from_provider_config(
            &cfg(
                "openai_compat:myproxy",
                ProviderKind::OpenaiCompat,
                Some("https://llm.example.com/v1/"),
                false,
            ),
            None,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(ok.max_tokens_field, MaxTokensField::MaxTokens);
    }

    #[test]
    fn non_local_http_refused_without_confirmation() {
        let mut c = cfg(
            "openai_compat:lan",
            ProviderKind::OpenaiCompat,
            Some("http://192.168.1.20:11434/v1"),
            false,
        );
        assert!(matches!(
            OpenAiCompatConfig::from_provider_config(&c, None),
            Err(LlmError::InsecureUrl(h)) if h == "192.168.1.20"
        ));
        c.allow_insecure_http = true;
        assert!(OpenAiCompatConfig::from_provider_config(&c, None).is_ok());
    }

    #[test]
    fn missing_key_is_config_error() {
        let r = OpenAiCompatConfig::from_provider_config(
            &cfg("openai", ProviderKind::OpenAi, None, true),
            Some(ApiKey::new("")),
        );
        assert!(matches!(r, Err(LlmError::Config(_))));
    }

    #[test]
    fn body_shape() {
        let req = ChatRequest {
            model: "gpt-test".into(),
            system: "sys".into(),
            messages: vec![
                ChatMessage::user("hi"),
                ChatMessage::assistant("hello"),
                ChatMessage::user("look")
                    .with_part(ContentPart::image("image/png", vec![1u8, 2, 3])),
            ],
            max_output_tokens: 100,
            temperature: Some(0.5),
            conversation_id: None,
        };
        let b = build_body(&req, MaxTokensField::MaxCompletionTokens, true);
        assert_eq!(
            b,
            json!({
                "model": "gpt-test",
                "messages": [
                    {"role": "system", "content": "sys"},
                    {"role": "user", "content": "hi"},
                    {"role": "assistant", "content": "hello"},
                    {"role": "user", "content": [
                        {"type": "text", "text": "look"},
                        {"type": "image_url", "image_url": {"url": "data:image/png;base64,AQID"}}
                    ]}
                ],
                "stream": true,
                "max_completion_tokens": 100,
                "temperature": 0.5,
                "stream_options": {"include_usage": true}
            })
        );
        let b2 = build_body(
            &ChatRequest {
                temperature: None,
                system: String::new(),
                ..req
            },
            MaxTokensField::MaxTokens,
            false,
        );
        assert_eq!(b2["max_tokens"], 100);
        assert!(b2.get("temperature").is_none());
        assert!(b2.get("stream_options").is_none());
        assert_eq!(b2["messages"][0]["role"], "user");
    }
}
