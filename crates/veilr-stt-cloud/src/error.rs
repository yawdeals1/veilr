//! Cloud STT errors and their user-facing form (STT-009, USA-002).

use std::time::Duration;

use veilr_contract::redact::redact;
use veilr_contract::{ErrorCode, UserAction, UserError};

/// Error from a cloud STT engine. Messages never contain keys, audio or transcript:
/// provider text goes through the redaction layer before it is stored.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SttError {
    /// No key is stored for the engine.
    #[error("no API key is stored")]
    NoKey,
    /// The provider answered with a non-success HTTP status (also WebSocket handshakes).
    #[error("provider returned HTTP {status}: {message}")]
    Http {
        /// HTTP status code.
        status: u16,
        /// Category derived from status and body.
        code: ErrorCode,
        /// Provider message (redacted, truncated).
        message: String,
    },
    /// Connection, DNS or TLS failure, or the stream dropped.
    #[error("network error: {0}")]
    Network(String),
    /// The request timed out.
    #[error("timed out: {0}")]
    Timeout(String),
    /// The response could not be parsed.
    #[error("could not read the provider response: {0}")]
    Decode(String),
    /// Bad configuration (URL, model id, language code, key store).
    #[error("invalid configuration: {0}")]
    Config(String),
}

/// Longest provider message we keep.
const MAX_MESSAGE_CHARS: usize = 300;

/// Redacts and truncates provider-supplied text.
pub(crate) fn clean_message(raw: &str) -> String {
    let red = redact(raw.trim());
    let mut out: String = red.chars().take(MAX_MESSAGE_CHARS).collect();
    if red.chars().count() > MAX_MESSAGE_CHARS {
        out.push('…');
    }
    out
}

/// Maps an HTTP status (plus provider message hints) to a category.
pub(crate) fn code_for_status(status: u16, message: &str) -> ErrorCode {
    let lower = message.to_ascii_lowercase();
    match status {
        401 | 403 => ErrorCode::InvalidKey,
        400 if lower.contains("api key not valid") || lower.contains("api_key_invalid") => {
            ErrorCode::InvalidKey
        }
        402 | 429 => ErrorCode::RateLimited,
        404 => ErrorCode::ModelNotFound,
        400 | 422 if lower.contains("model") && lower.contains("not") => ErrorCode::ModelNotFound,
        408 | 504 => ErrorCode::Timeout,
        500..=599 => ErrorCode::Server,
        _ => ErrorCode::Internal,
    }
}

/// Pulls a message out of `{"error":{"message":..}}`, `{"error":".."}`,
/// `{"err_msg":".."}` (Deepgram) or `{"message":".."}`; falls back to the raw body.
pub(crate) fn message_from_body(body: &str) -> String {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return body.to_owned();
    };
    let v = match v {
        serde_json::Value::Array(a) => a.into_iter().next().unwrap_or_default(),
        v => v,
    };
    let err = v.get("error").unwrap_or(&v);
    if let Some(s) = err.as_str() {
        return s.to_owned();
    }
    let mut msg = ["message", "err_msg"]
        .iter()
        .find_map(|k| err.get(*k).and_then(|m| m.as_str()))
        .map(str::to_owned)
        .unwrap_or_else(|| body.to_owned());
    if let Some(reason) = err
        .get("details")
        .and_then(|d| d.as_array())
        .and_then(|d| d.iter().find_map(|x| x.get("reason")?.as_str()))
    {
        msg.push_str(&format!(" ({reason})"));
    }
    msg
}

impl SttError {
    /// Builds an [`SttError::Http`] from a status and a raw response body.
    pub(crate) fn http(status: u16, body: &str) -> Self {
        let message = clean_message(&message_from_body(body));
        Self::Http {
            status,
            code: code_for_status(status, &message),
            message,
        }
    }

    /// Maps a transport error from `reqwest`.
    #[allow(dead_code)] // used by the REST engines from B3-07
    pub(crate) fn from_reqwest(e: &reqwest::Error) -> Self {
        let msg = clean_message(&e.to_string());
        if e.is_timeout() {
            Self::Timeout(msg)
        } else if e.is_decode() {
            Self::Decode(msg)
        } else if e.is_builder() {
            Self::Config(msg)
        } else {
            Self::Network(msg)
        }
    }

    /// The user-facing category.
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Http { code, .. } => *code,
            Self::NoKey | Self::Config(_) => ErrorCode::NotConfigured,
            Self::Network(_) => ErrorCode::Network,
            Self::Timeout(_) => ErrorCode::Timeout,
            Self::Decode(_) => ErrorCode::Internal,
        }
    }

    /// The plain-English error shown in the transcript panel. It always carries the
    /// one-click "switch to local transcription" fix (STT-009). `retry_in` is the next
    /// backoff delay, when the engine will retry by itself.
    pub fn to_user_error(&self, engine_name: &str, retry_in: Option<Duration>) -> UserError {
        let retry = retry_in
            .map(|d| format!(" Retrying in {} s.", d.as_secs().max(1)))
            .unwrap_or_default();
        let tail = " You can switch to local transcription.";
        let what = match self.code() {
            ErrorCode::InvalidKey => {
                format!("Your {engine_name} key was rejected. Check it in Settings.")
            }
            ErrorCode::RateLimited => format!("{engine_name} quota or rate limit reached."),
            ErrorCode::ModelNotFound => format!(
                "{engine_name} doesn't know this transcription model. Pick another in Settings."
            ),
            ErrorCode::Network => {
                format!("Couldn't reach {engine_name}. Check your internet connection.")
            }
            ErrorCode::Server => format!("{engine_name} had a server problem."),
            ErrorCode::Timeout => format!("{engine_name} took too long to transcribe."),
            ErrorCode::NotConfigured => match self {
                Self::NoKey => format!("No {engine_name} key is stored. Add it in Settings."),
                _ => format!("{engine_name} transcription isn't set up correctly: {self}."),
            },
            _ => format!("{engine_name} transcription failed."),
        };
        UserError::new(self.code(), format!("{what}{retry}{tail}"))
            .with_action(UserAction::SwitchToLocalStt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_error_offers_switch_to_local() {
        for e in [
            SttError::NoKey,
            SttError::http(401, r#"{"error":{"message":"bad key"}}"#),
            SttError::http(429, "slow down"),
            SttError::Network("dns".into()),
            SttError::Timeout("t".into()),
            SttError::http(503, ""),
        ] {
            let u = e.to_user_error("Deepgram", Some(Duration::from_secs(4)));
            assert_eq!(u.action, Some(UserAction::SwitchToLocalStt), "{e:?}");
            assert!(u.message.contains("Retrying in 4 s"), "{}", u.message);
            assert!(u.message.contains("local transcription"), "{}", u.message);
        }
        assert_eq!(
            SttError::http(401, "").to_user_error("Deepgram", None).code,
            ErrorCode::InvalidKey
        );
        assert_eq!(SttError::NoKey.code(), ErrorCode::NotConfigured);
    }

    #[test]
    fn body_messages_and_redaction() {
        assert_eq!(
            message_from_body(r#"{"err_code":"INVALID_AUTH","err_msg":"Invalid credentials."}"#),
            "Invalid credentials."
        );
        assert_eq!(message_from_body(r#"{"error":"nope"}"#), "nope");
        assert_eq!(
            message_from_body(
                r#"{"error":{"message":"API key not valid.","details":[{"reason":"API_KEY_INVALID"}]}}"#
            ),
            "API key not valid. (API_KEY_INVALID)"
        );
        let e = SttError::http(
            401,
            "Incorrect API key provided: sk-test-0000000000000000000000",
        );
        assert!(
            !e.to_string().contains("sk-test-0000000000000000000000"),
            "{e}"
        );
        assert_eq!(
            SttError::http(400, r#"{"error":{"message":"API key not valid."}}"#).code(),
            ErrorCode::InvalidKey
        );
    }
}
