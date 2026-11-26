//! The [`LlmProvider`] trait (SRS §4.10.1) and helpers shared by every adapter.

use std::fmt;
use std::time::Duration;

use futures_util::stream::BoxStream;
use tokio_util::sync::CancellationToken;
use url::{Host, Url};
use veilr_contract::ModelInfo;

use crate::{ChatDelta, ChatRequest, LlmError, ProviderId};

/// A chat provider. One instance per configured provider; cheap to share behind `Arc`.
#[async_trait::async_trait]
pub trait LlmProvider: Send + Sync {
    /// The configured provider id.
    fn id(&self) -> ProviderId;

    /// Whether [`Self::list_models`] can return the provider's models. When `false` the
    /// user enters model ids by hand (F-PR-04) and "Test connection" sends a minimal chat
    /// request instead (LLM-011).
    fn lists_models(&self) -> bool {
        true
    }

    /// Models the provider offers (OCG-003, F-PR-04). Empty when
    /// [`Self::lists_models`] is `false`.
    async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError>;

    /// Checks that the endpoint and key work without needing a model id (LLM-011).
    async fn test(&self) -> Result<(), LlmError>;

    /// Starts a streaming answer. The outer `Result` fails if the request is rejected
    /// before streaming starts (bad key, unknown model, network). The stream yields
    /// deltas as they arrive and ends with [`ChatDelta::Done`] or an error. Cancelling
    /// `cancel` drops the HTTP stream (LLM-004).
    async fn stream(
        &self,
        req: ChatRequest,
        cancel: CancellationToken,
    ) -> Result<BoxStream<'static, Result<ChatDelta, LlmError>>, LlmError>;
}

/// An API key held in memory. `Debug` never prints it (CON-07).
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

impl ApiKey {
    /// Wraps a key.
    pub fn new(key: impl Into<String>) -> Self {
        Self(key.into())
    }

    /// The key, for building a request header.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey([REDACTED])")
    }
}

/// Parses and checks a base URL. `https` is always allowed; plain `http` only for
/// `localhost`, `127.0.0.1` and `::1`, unless the user confirmed the host (SEC-007).
pub fn validate_base_url(raw: &str, allow_insecure_http: bool) -> Result<Url, LlmError> {
    let url = Url::parse(raw.trim())
        .map_err(|_| LlmError::Config(format!("\"{raw}\" is not a valid URL")))?;
    match url.scheme() {
        "https" => Ok(url),
        "http" => {
            let local = match url.host() {
                Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
                Some(Host::Ipv4(ip)) => ip == std::net::Ipv4Addr::LOCALHOST,
                Some(Host::Ipv6(ip)) => ip == std::net::Ipv6Addr::LOCALHOST,
                None => false,
            };
            if local || allow_insecure_http {
                Ok(url)
            } else {
                Err(LlmError::InsecureUrl(
                    url.host_str().unwrap_or_default().to_owned(),
                ))
            }
        }
        other => Err(LlmError::Config(format!(
            "unsupported URL scheme \"{other}\" (use https)"
        ))),
    }
}

/// Checks a value that goes into a URL path (model or deployment id): letters, digits,
/// `-`, `_` and `.` only, so it can't change the path or add a query.
pub(crate) fn check_path_segment<'a>(value: &'a str, what: &str) -> Result<&'a str, LlmError> {
    if !value.is_empty()
        && value != "."
        && value != ".."
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
    {
        Ok(value)
    } else {
        Err(LlmError::Config(format!(
            "\"{value}\" is not a valid {what}"
        )))
    }
}

/// `base` without a trailing slash, followed by `path` (which starts with `/`).
pub(crate) fn join(base: &Url, path: &str) -> String {
    format!("{}{path}", base.as_str().trim_end_matches('/'))
}

/// Largest error body we read.
const MAX_ERROR_BODY: usize = 16 * 1024;

/// Sends `rb`, racing `cancel`. Non-2xx responses become [`LlmError::Http`] with the
/// provider's message extracted from the body.
pub(crate) async fn send(
    rb: reqwest::RequestBuilder,
    cancel: &CancellationToken,
) -> Result<reqwest::Response, LlmError> {
    let resp = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(LlmError::Cancelled),
        r = rb.send() => r.map_err(|e| LlmError::from_reqwest(&e))?,
    };
    if resp.status().is_success() {
        return Ok(resp);
    }
    let status = resp.status().as_u16();
    let retry_after = resp
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(Duration::from_secs);
    let body = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(LlmError::Cancelled),
        b = resp.bytes() => b.unwrap_or_default(),
    };
    let body = String::from_utf8_lossy(&body[..body.len().min(MAX_ERROR_BODY)]).into_owned();
    Err(LlmError::http(
        status,
        &error_message_from_body(&body),
        retry_after,
    ))
}

/// Pulls a human message out of the common error body shapes:
/// `{"error":{"message":..}}` (OpenAI, Anthropic, Gemini), `[{"error":{..}}]` (Gemini
/// streaming), `{"error":".."}` (Ollama) and `{"message":".."}`. Falls back to the raw
/// body.
pub(crate) fn error_message_from_body(body: &str) -> String {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return body.to_owned();
    };
    let v = match &v {
        serde_json::Value::Array(a) => a.first().cloned().unwrap_or_default(),
        _ => v,
    };
    message_from_value(&v).unwrap_or_else(|| body.to_owned())
}

/// Message from an already-parsed error value (see [`error_message_from_body`]).
pub(crate) fn message_from_value(v: &serde_json::Value) -> Option<String> {
    let err = v.get("error").unwrap_or(v);
    if let Some(s) = err.as_str() {
        return Some(s.to_owned());
    }
    let mut msg = err.get("message")?.as_str()?.to_owned();
    // Gemini puts the machine reason in details; keep it so key errors map correctly.
    if let Some(reason) = err
        .get("details")
        .and_then(|d| d.as_array())
        .and_then(|d| d.iter().find_map(|x| x.get("reason")?.as_str()))
    {
        msg.push_str(&format!(" ({reason})"));
    }
    Some(msg)
}

/// Parses one JSON event payload.
pub(crate) fn parse_json(data: &str) -> Result<serde_json::Value, LlmError> {
    serde_json::from_str(data).map_err(|e| LlmError::Decode(format!("bad JSON event: {e}")))
}

/// Temperature as JSON, rounded to 3 decimals so `0.4f32` is sent as `0.4`, not
/// `0.4000000059604645`.
pub(crate) fn temperature_json(t: f32) -> serde_json::Value {
    let v = (f64::from(t) * 1000.0).round() / 1000.0;
    serde_json::json!(v)
}

/// Reads a `u32` field, treating missing or out-of-range as 0.
pub(crate) fn u32_at(v: &serde_json::Value, key: &str) -> u32 {
    v.get(key)
        .and_then(serde_json::Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sec_007_plain_http_only_for_localhost() {
        for ok in [
            "https://api.groq.com/openai/v1",
            "http://localhost:11434/v1",
            "http://LOCALHOST:1234/v1",
            "http://127.0.0.1:1234/v1",
            "http://[::1]:1234/v1",
        ] {
            assert!(validate_base_url(ok, false).is_ok(), "{ok}");
        }
        for bad in [
            "http://192.168.1.5:11434/v1",
            "http://example.com/v1",
            "http://127.0.0.2/",
        ] {
            assert!(
                matches!(validate_base_url(bad, false), Err(LlmError::InsecureUrl(_))),
                "{bad}"
            );
            assert!(validate_base_url(bad, true).is_ok(), "{bad} confirmed");
        }
        assert!(matches!(
            validate_base_url("ftp://x/", true),
            Err(LlmError::Config(_))
        ));
        assert!(matches!(
            validate_base_url("nope", true),
            Err(LlmError::Config(_))
        ));
    }

    #[test]
    fn error_bodies() {
        assert_eq!(
            error_message_from_body(r#"{"error":{"message":"bad key","type":"x"}}"#),
            "bad key"
        );
        assert_eq!(
            error_message_from_body(
                r#"[{"error":{"code":400,"message":"API key not valid.","status":"INVALID_ARGUMENT","details":[{"reason":"API_KEY_INVALID"}]}}]"#
            ),
            "API key not valid. (API_KEY_INVALID)"
        );
        assert_eq!(
            error_message_from_body(r#"{"error":"model not found"}"#),
            "model not found"
        );
        assert_eq!(error_message_from_body("plain text"), "plain text");
    }

    #[test]
    fn api_key_debug_is_redacted() {
        assert_eq!(
            format!("{:?}", ApiKey::new("sk-test-000")),
            "ApiKey([REDACTED])"
        );
    }
}
