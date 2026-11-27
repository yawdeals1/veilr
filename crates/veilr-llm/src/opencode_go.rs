//! OpenCode Go adapter (OCG-001 to OCG-012, F-PR-08).
//!
//! Go serves every text model through the OpenAI Chat Completions path, so chat requests
//! reuse [`OpenAiCompatProvider`] (same body, same streaming parser, OCG-002). This module
//! adds what is specific to Go:
//!
//! - fixed endpoints ([`BASE_URL`], [`CHAT_PREFIX`], [`MODELS_PATH`], [`USAGE_PATH`]),
//!   kept here so a change at OpenCode is a one-line fix (OCG-012);
//! - a Veilr `User-Agent` and `x-opencode-session` on every request (OCG-004, OCG-005);
//! - the model list, with OpenCode-only free models hidden (OCG-003, OCG-011);
//! - the allowance from `/v1/usage` (OCG-006) and the 90% warning (OCG-007);
//! - Go-specific error mapping: limit errors are "quota/rate limit" (OCG-008), a 403 on a
//!   free model or a key without a Go subscription gets a clear message (OCG-011).
//!
//! Checked against opencode.ai/docs/go and /docs/console/harnesses in November 2026.
//! The docs give the usage shape (`usage.rolling|weekly|monthly` with `status`, `percent`,
//! `resetsAt`) but no model-list example with a free flag and no status code for a
//! limit-blocked chat request; the parsers below are lenient for that reason (SRS-B6).
//! Re-record the fixtures with a live key when one is available.

use std::sync::OnceLock;

use futures_util::stream::{BoxStream, StreamExt};
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use veilr_contract::{
    ErrorCode, GoUsage, ModelInfo, ProviderConfig, SessionId, ThreadId, UsageWindow,
};

use crate::openai_compat::{AuthStyle, MaxTokensField, OpenAiCompatConfig, Routing};
use crate::provider::{join, send, validate_base_url};
use crate::{
    ApiKey, ChatDelta, ChatRequest, LlmError, LlmProvider, OpenAiCompatProvider, ProviderId,
    USER_AGENT,
};

/// Provider id and settings key of the built-in Go provider (OCG-001).
pub const PROVIDER_ID: &str = "opencode_go";
/// Display name.
pub const DISPLAY_NAME: &str = "OpenCode Go";
/// Go base URL. Every path below is appended to it.
pub const BASE_URL: &str = "https://opencode.ai/inference/go";
/// Prefix of the OpenAI-compatible API; chat goes to `{BASE_URL}/openai/v1/chat/completions`.
pub const CHAT_PREFIX: &str = "/openai/v1";
/// Model list (OpenAI list shape).
pub const MODELS_PATH: &str = "/v1/models";
/// Allowance for the 5-hour, weekly and monthly windows.
pub const USAGE_PATH: &str = "/v1/usage";
/// Per-conversation session header.
pub const SESSION_HEADER: &str = "x-opencode-session";
/// Usage share at which the panel shows a warning badge (OCG-007).
pub const WARNING_THRESHOLD: f64 = 0.9;

/// Session id for requests made outside a conversation ("Test connection", model list,
/// usage): one random id per launch (OCG-005).
pub fn launch_session_id() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| format!("veilr_{}", uuid::Uuid::new_v4().simple()))
}

/// The value for [`ChatRequest::conversation_id`]: the thread id when this is a follow-up,
/// otherwise the session id, otherwise `None` (the adapter then uses
/// [`launch_session_id`]).
pub fn conversation_id(
    follow_up_thread: Option<ThreadId>,
    session: Option<SessionId>,
) -> Option<String> {
    follow_up_thread
        .map(|t| t.to_string())
        .or_else(|| session.map(|s| s.to_string()))
}

/// The OpenCode Go adapter.
#[derive(Clone, Debug)]
pub struct OpencodeGoProvider {
    id: ProviderId,
    base: url::Url,
    key: ApiKey,
    chat: OpenAiCompatProvider,
    http: reqwest::Client,
}

impl OpencodeGoProvider {
    /// Builds the adapter. `cfg.base_url` overrides [`BASE_URL`] (tests only; Settings
    /// never asks for one).
    pub fn new(cfg: &ProviderConfig, key: ApiKey, http: reqwest::Client) -> Result<Self, LlmError> {
        if key.expose().is_empty() {
            return Err(LlmError::Config("no API key is stored".into()));
        }
        let raw = cfg
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(BASE_URL);
        let base = validate_base_url(raw, cfg.allow_insecure_http)?;
        let chat_base = validate_base_url(&join(&base, CHAT_PREFIX), cfg.allow_insecure_http)?;
        let chat = OpenAiCompatProvider::new(
            OpenAiCompatConfig {
                id: ProviderId::new(cfg.id.clone()),
                name: DISPLAY_NAME.into(),
                base_url: chat_base,
                api_key: Some(key.clone()),
                // The gateway translates to each model's native API; `max_tokens` is the
                // field every backend understands.
                max_tokens_field: MaxTokensField::MaxTokens,
                stream_usage: true,
                extra_headers: vec![("user-agent".into(), USER_AGENT.into())],
                auth: AuthStyle::Bearer,
                routing: Routing::Standard,
            },
            http.clone(),
        );
        Ok(Self {
            id: ProviderId::new(cfg.id.clone()),
            base,
            key,
            chat,
            http,
        })
    }

    /// A GET to a Go path with auth, user agent and the launch session id.
    fn get(&self, path: &str) -> reqwest::RequestBuilder {
        self.http
            .get(join(&self.base, path))
            .bearer_auth(self.key.expose())
            .header(reqwest::header::USER_AGENT, USER_AGENT)
            .header(SESSION_HEADER, launch_session_id())
    }

    async fn get_json(&self, path: &str) -> Result<Value, LlmError> {
        let resp = send(self.get(path), &CancellationToken::new())
            .await
            .map_err(|e| map_go_error(e, false))?;
        resp.json().await.map_err(|e| LlmError::from_reqwest(&e))
    }

    /// Reads the allowance (OCG-006).
    pub async fn usage(&self) -> Result<GoUsage, LlmError> {
        parse_usage(&self.get_json(USAGE_PATH).await?)
    }
}

#[async_trait::async_trait]
impl LlmProvider for OpencodeGoProvider {
    fn id(&self) -> ProviderId {
        self.id.clone()
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        Ok(parse_models(&self.get_json(MODELS_PATH).await?))
    }

    /// Uses the usage endpoint: unlike the model list it needs a valid key with a Go
    /// subscription, so it checks what "Test connection" should check.
    async fn test(&self) -> Result<(), LlmError> {
        self.usage().await.map(|_| ())
    }

    async fn stream(
        &self,
        req: ChatRequest,
        cancel: CancellationToken,
    ) -> Result<BoxStream<'static, Result<ChatDelta, LlmError>>, LlmError> {
        let session = req
            .conversation_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| launch_session_id())
            .to_owned();
        let s = self
            .chat
            .stream_with_headers(req, cancel, &[(SESSION_HEADER, session)])
            .await
            .map_err(|e| map_go_error(e, true))?;
        Ok(s.map(|r| r.map_err(|e| map_go_error(e, true))).boxed())
    }
}

/// Whether a provider message describes a Go usage limit.
fn is_limit_message(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    m.contains("limit") || m.contains("quota") || m.contains("allowance")
}

/// Applies Go-specific meaning to an adapter error. `chat` is true for chat requests,
/// where a 403 most likely means an OpenCode-only free model (OCG-011).
pub(crate) fn map_go_error(e: LlmError, chat: bool) -> LlmError {
    match e {
        LlmError::Http {
            status,
            message,
            retry_after,
            ..
        } if status == 429 || (matches!(status, 402 | 403) && is_limit_message(&message)) => {
            LlmError::Http {
                status,
                code: ErrorCode::RateLimited,
                message,
                retry_after,
            }
        }
        LlmError::Http {
            status: 403,
            ref message,
            ..
        } if message.to_ascii_lowercase().contains("subscription") => LlmError::Restricted {
            code: ErrorCode::InvalidKey,
            message: "This key doesn't include an OpenCode Go subscription. Check your plan \
                      at opencode.ai, or paste a Go key in Settings."
                .into(),
        },
        LlmError::Http { status: 403, .. } if chat => LlmError::Restricted {
            code: ErrorCode::ModelNotFound,
            message: "OpenCode only serves this model inside its own app (free models are \
                      OpenCode-only). Pick a paid Go model in Settings."
                .into(),
        },
        LlmError::Stream { message, .. } if is_limit_message(&message) => LlmError::Stream {
            code: ErrorCode::RateLimited,
            message,
        },
        other => other,
    }
}

fn number_at(v: &Value, pointer: &str) -> Option<f64> {
    v.pointer(pointer).and_then(Value::as_f64)
}

/// Whether a model-list entry is a free model. The docs mark free models only by a cost of
/// 0 and by a "Free" name suffix, so both are checked (OCG-011).
fn is_free(m: &Value) -> bool {
    if m.get("free").and_then(Value::as_bool) == Some(true) {
        return true;
    }
    let named_free = |key: &str| {
        m.get(key).and_then(Value::as_str).is_some_and(|s| {
            let s = s.trim().to_ascii_lowercase();
            s.ends_with(" free") || s.ends_with("-free") || s.ends_with(":free")
        })
    };
    if named_free("name") || named_free("id") {
        return true;
    }
    let prices: Vec<f64> = [
        "/cost/text/input/price",
        "/cost/text/output/price",
        "/cost/input",
        "/cost/output",
    ]
    .iter()
    .filter_map(|p| number_at(m, p))
    .collect();
    !prices.is_empty() && prices.iter().all(|p| *p == 0.0)
}

/// Parses `/v1/models`. Free models are dropped: Go answers them with 403 outside the
/// OpenCode app (OCG-011). Every model starts with `vision: false` (OCG-009).
pub fn parse_models(v: &Value) -> Vec<ModelInfo> {
    v.get("data")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|m| !is_free(m))
                .filter(|m| {
                    !m.get("type")
                        .and_then(Value::as_str)
                        .is_some_and(|t| t.to_ascii_lowercase().contains("embed"))
                })
                .filter_map(|m| {
                    Some(ModelInfo {
                        id: m.get("id")?.as_str()?.to_owned(),
                        name: m.get("name").and_then(Value::as_str).map(str::to_owned),
                        vision: false,
                        context_tokens: m
                            .pointer("/limit/context")
                            .and_then(Value::as_u64)
                            .and_then(|n| u32::try_from(n).ok()),
                        free: false,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_window(v: Option<&Value>) -> UsageWindow {
    let Some(v) = v else {
        return UsageWindow::default();
    };
    let mut percent = number_at(v, "/percent").unwrap_or(0.0).clamp(0.0, 100.0);
    if v.get("status").and_then(Value::as_str) == Some("rate-limited") {
        percent = 100.0;
    }
    UsageWindow {
        used: percent,
        limit: 100.0,
        resets_at: v
            .get("resetsAt")
            .or_else(|| v.get("resets_at"))
            .and_then(Value::as_str)
            .map(str::to_owned),
    }
}

/// Parses `/v1/usage`. Go reports a percentage per window, so each [`UsageWindow`] has
/// `used` = percent and `limit` = 100. A window with status `rate-limited` counts as full.
pub fn parse_usage(v: &Value) -> Result<GoUsage, LlmError> {
    let u = v.get("usage").unwrap_or(v);
    if !u.is_object()
        || ["rolling", "weekly", "monthly"]
            .iter()
            .all(|k| u.get(k).is_none())
    {
        return Err(LlmError::Decode(
            "OpenCode Go sent usage in an unexpected format".into(),
        ));
    }
    Ok(GoUsage {
        five_hour: parse_window(u.get("rolling").or_else(|| u.get("fiveHour"))),
        weekly: parse_window(u.get("weekly")),
        monthly: parse_window(u.get("monthly")),
    })
}

/// True when any window is at or above [`WARNING_THRESHOLD`] of its limit (OCG-007).
pub fn usage_warning(u: &GoUsage) -> bool {
    [&u.five_hour, &u.weekly, &u.monthly]
        .iter()
        .any(|w| w.limit > 0.0 && w.used / w.limit >= WARNING_THRESHOLD)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use veilr_contract::ProviderKind;

    fn cfg(base: Option<&str>) -> ProviderConfig {
        ProviderConfig {
            id: PROVIDER_ID.into(),
            kind: ProviderKind::OpencodeGo,
            name: DISPLAY_NAME.into(),
            base_url: base.map(str::to_owned),
            requires_key: true,
            allow_insecure_http: false,
        }
    }

    #[test]
    fn default_endpoints_are_the_documented_ones() {
        let p = OpencodeGoProvider::new(
            &cfg(None),
            ApiKey::new("go-test-000"),
            reqwest::Client::new(),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(p.base.as_str(), "https://opencode.ai/inference/go");
        assert_eq!(
            p.chat.config().base_url.as_str(),
            "https://opencode.ai/inference/go/openai/v1"
        );
        assert_eq!(
            join(&p.base, USAGE_PATH),
            "https://opencode.ai/inference/go/v1/usage"
        );
        assert!(
            OpencodeGoProvider::new(&cfg(None), ApiKey::new(""), reqwest::Client::new()).is_err()
        );
    }

    #[test]
    fn session_id_prefers_thread_then_session() {
        let t = ThreadId::new();
        let s = SessionId::new();
        assert_eq!(conversation_id(Some(t), Some(s)), Some(t.to_string()));
        assert_eq!(conversation_id(None, Some(s)), Some(s.to_string()));
        assert_eq!(conversation_id(None, None), None);
        assert_eq!(launch_session_id(), launch_session_id());
        assert!(launch_session_id().starts_with("veilr_"));
    }

    #[test]
    fn free_models_are_hidden() {
        let v = json!({"object": "list", "data": [
            {"id": "paid", "name": "Paid", "limit": {"context": 200000},
             "cost": {"text": {"input": {"price": 1.2}, "output": {"price": 4.0}}}},
            {"id": "zero", "cost": {"text": {"input": {"price": 0}, "output": {"price": 0}}}},
            {"id": "beam", "name": "Beam Free"},
            {"id": "flagged", "free": true},
            {"id": "embed", "type": "embedding"},
            {"id": "nocost"}
        ]});
        let ids: Vec<_> = parse_models(&v).into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["paid", "nocost"]);
        let m = &parse_models(&v)[0];
        assert_eq!(m.context_tokens, Some(200_000));
        assert!(!m.vision);
    }

    #[test]
    fn usage_and_warning() {
        let v = json!({"usage": {
            "rolling": {"status": "ok", "percent": 30, "resetsAt": "2026-11-27T15:00:00.000Z"},
            "weekly": {"status": "ok", "percent": 89},
            "monthly": {"status": "ok", "percent": 50}
        }});
        let u = parse_usage(&v).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(u.five_hour.used, 30.0);
        assert_eq!(u.five_hour.limit, 100.0);
        assert_eq!(
            u.five_hour.resets_at.as_deref(),
            Some("2026-11-27T15:00:00.000Z")
        );
        assert!(!usage_warning(&u));
        let mut hot = u.clone();
        hot.weekly.used = 90.0;
        assert!(usage_warning(&hot));
        let limited =
            parse_usage(&json!({"usage": {"monthly": {"status": "rate-limited", "percent": 97}}}))
                .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(limited.monthly.used, 100.0);
        assert!(usage_warning(&limited));
        assert!(parse_usage(&json!({"nope": 1})).is_err());
    }

    #[test]
    fn go_errors_map_to_clear_categories() {
        let code = |e: LlmError| e.code();
        assert_eq!(
            code(map_go_error(LlmError::http(429, "slow down", None), true)),
            ErrorCode::RateLimited
        );
        assert_eq!(
            code(map_go_error(
                LlmError::http(403, "Monthly usage limit reached", None),
                true
            )),
            ErrorCode::RateLimited
        );
        assert_eq!(
            code(map_go_error(
                LlmError::http(402, "allowance exhausted", None),
                true
            )),
            ErrorCode::RateLimited
        );
        let free = map_go_error(LlmError::http(403, "Forbidden", None), true);
        assert_eq!(code(free.clone()), ErrorCode::ModelNotFound);
        assert!(free
            .to_user_error(DISPLAY_NAME)
            .message
            .contains("OpenCode"));
        let sub = map_go_error(
            LlmError::http(403, "OpenCode Go subscription required.", None),
            false,
        );
        assert_eq!(code(sub), ErrorCode::InvalidKey);
        // A 403 outside chat (usage, models) stays a key problem.
        assert_eq!(
            code(map_go_error(LlmError::http(403, "Forbidden", None), false)),
            ErrorCode::InvalidKey
        );
        assert_eq!(
            code(map_go_error(
                LlmError::Stream {
                    code: ErrorCode::Server,
                    message: "weekly limit reached".into()
                },
                true
            )),
            ErrorCode::RateLimited
        );
    }
}
