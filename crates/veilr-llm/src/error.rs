//! Adapter errors and their mapping to user-facing categories (LLM-008).
//!
//! Full timeout and retry handling is B2-07; this module already maps HTTP statuses and
//! provider error bodies so every adapter reports errors the same way.

use std::time::Duration;

use veilr_contract::redact::redact;
use veilr_contract::{ErrorCode, SettingsSection, UserAction, UserError};

/// Error from an LLM adapter. Messages never contain keys: provider error text is passed
/// through the redaction layer before it is stored here.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum LlmError {
    /// The provider answered with a non-success HTTP status.
    #[error("provider returned HTTP {status}: {message}")]
    Http {
        /// HTTP status code.
        status: u16,
        /// Category derived from status and body.
        code: ErrorCode,
        /// Provider message (redacted, truncated).
        message: String,
        /// `Retry-After`, when sent.
        retry_after: Option<Duration>,
    },
    /// The provider reported an error inside the stream (for example Anthropic `overloaded_error`).
    #[error("provider stream error: {message}")]
    Stream {
        /// Category.
        code: ErrorCode,
        /// Provider message (redacted, truncated).
        message: String,
    },
    /// The provider refused to answer (safety block, `refusal` stop reason).
    #[error("the provider refused the request: {0}")]
    Refused(String),
    /// Connection, DNS or TLS failure.
    #[error("network error: {0}")]
    Network(String),
    /// Connect, first-token or idle timeout.
    #[error("timed out: {0}")]
    Timeout(String),
    /// The response could not be parsed.
    #[error("could not read the provider response: {0}")]
    Decode(String),
    /// Plain HTTP to a non-local host without the user's confirmation (SEC-007).
    #[error("refusing plain HTTP to non-local host {0}")]
    InsecureUrl(String),
    /// Bad or missing configuration (base URL, key).
    #[error("invalid provider configuration: {0}")]
    Config(String),
    /// The request was cancelled (LLM-004).
    #[error("cancelled")]
    Cancelled,
    /// The provider refused this client or model, with a message written for the user
    /// (OpenCode Go free models and missing subscriptions, OCG-011).
    #[error("{message}")]
    Restricted {
        /// Category.
        code: ErrorCode,
        /// Plain-English message shown as is.
        message: String,
    },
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
        // Gemini reports a bad key as 400 INVALID_ARGUMENT / API_KEY_INVALID.
        400 if lower.contains("api key not valid") || lower.contains("api_key_invalid") => {
            ErrorCode::InvalidKey
        }
        404 => ErrorCode::ModelNotFound,
        400 | 422 if lower.contains("model") && lower.contains("not") => ErrorCode::ModelNotFound,
        408 | 504 => ErrorCode::Timeout,
        429 => ErrorCode::RateLimited,
        // 529 is Anthropic's "overloaded".
        500..=599 => ErrorCode::Server,
        _ => ErrorCode::Internal,
    }
}

impl LlmError {
    /// Builds an [`LlmError::Http`] from a status and a provider message.
    pub(crate) fn http(status: u16, message: &str, retry_after: Option<Duration>) -> Self {
        let message = clean_message(message);
        Self::Http {
            status,
            code: code_for_status(status, &message),
            message,
            retry_after,
        }
    }

    /// Maps a transport error from `reqwest`.
    pub(crate) fn from_reqwest(e: &reqwest::Error) -> Self {
        // reqwest errors can include the URL; ours never carry keys (keys go in headers),
        // but redact anyway.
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

    /// The user-facing category (LLM-008).
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Http { code, .. } | Self::Stream { code, .. } | Self::Restricted { code, .. } => {
                *code
            }
            Self::Refused(_) => ErrorCode::ContentRefused,
            Self::Network(_) => ErrorCode::Network,
            Self::Timeout(_) => ErrorCode::Timeout,
            Self::Decode(_) | Self::Cancelled => ErrorCode::Internal,
            Self::InsecureUrl(_) | Self::Config(_) => ErrorCode::NotConfigured,
        }
    }

    /// Converts to the plain-English error shown in the UI (USA-002, SRS §8).
    pub fn to_user_error(&self, provider_name: &str) -> UserError {
        let settings = UserAction::OpenSettings {
            section: Some(SettingsSection::Providers),
        };
        if let Self::Restricted { code, message } = self {
            let section = if *code == ErrorCode::ModelNotFound {
                SettingsSection::Models
            } else {
                SettingsSection::Providers
            };
            return UserError::new(*code, message.clone()).with_action(UserAction::OpenSettings {
                section: Some(section),
            });
        }
        if let Self::InsecureUrl(host) = self {
            return UserError::new(
                ErrorCode::NotConfigured,
                format!(
                    "{provider_name} uses plain HTTP to {host}, which isn't encrypted. Use an \
                     https URL, or confirm in Settings that you want to allow it."
                ),
            )
            .with_action(settings);
        }
        match self.code() {
            ErrorCode::InvalidKey => UserError::new(
                ErrorCode::InvalidKey,
                format!("Your {provider_name} key was rejected. Check it in Settings."),
            )
            .with_action(settings),
            ErrorCode::RateLimited => {
                let wait = match self {
                    Self::Http {
                        retry_after: Some(d),
                        ..
                    } => format!(" Try again in {} s.", d.as_secs().max(1)),
                    _ => " Wait a moment and try again.".to_owned(),
                };
                UserError::new(
                    ErrorCode::RateLimited,
                    format!("{provider_name} rate limit or quota reached.{wait}"),
                )
                .with_action(UserAction::Retry)
            }
            ErrorCode::ModelNotFound => UserError::new(
                ErrorCode::ModelNotFound,
                format!("{provider_name} doesn't know this model. Pick another in Settings."),
            )
            .with_action(UserAction::OpenSettings {
                section: Some(SettingsSection::Models),
            }),
            ErrorCode::ContentRefused => UserError::new(
                ErrorCode::ContentRefused,
                format!("{provider_name} declined to answer this request."),
            ),
            ErrorCode::Network => UserError::new(
                ErrorCode::Network,
                format!("Couldn't reach {provider_name}. Check your internet connection."),
            )
            .with_action(UserAction::Retry),
            ErrorCode::Server => UserError::new(
                ErrorCode::Server,
                format!("{provider_name} had a server problem. Try again shortly."),
            )
            .with_action(UserAction::Retry),
            ErrorCode::Timeout => UserError::new(
                ErrorCode::Timeout,
                format!("{provider_name} took too long to answer."),
            )
            .with_action(UserAction::Retry),
            ErrorCode::NotConfigured => UserError::new(
                ErrorCode::NotConfigured,
                format!("{provider_name} isn't set up correctly: {self}"),
            )
            .with_action(settings),
            _ => UserError::internal(format!(
                "Something went wrong talking to {provider_name}. Try again."
            ))
            .with_action(UserAction::Retry),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_map_to_categories() {
        assert_eq!(code_for_status(401, ""), ErrorCode::InvalidKey);
        assert_eq!(code_for_status(403, ""), ErrorCode::InvalidKey);
        assert_eq!(
            code_for_status(400, "API key not valid. Please pass a valid API key."),
            ErrorCode::InvalidKey
        );
        assert_eq!(code_for_status(404, ""), ErrorCode::ModelNotFound);
        assert_eq!(
            code_for_status(400, "The model `gpt-x` does not exist"),
            ErrorCode::ModelNotFound
        );
        assert_eq!(code_for_status(429, ""), ErrorCode::RateLimited);
        assert_eq!(code_for_status(529, ""), ErrorCode::Server);
        assert_eq!(code_for_status(504, ""), ErrorCode::Timeout);
        assert_eq!(code_for_status(400, "bad json"), ErrorCode::Internal);
    }

    #[test]
    fn messages_are_redacted_and_truncated() {
        let e = LlmError::http(
            401,
            "Incorrect API key provided: sk-test-0000000000000000000000",
            None,
        );
        let LlmError::Http { message, .. } = &e else {
            panic!("expected Http");
        };
        assert!(
            !message.contains("sk-test-0000000000000000000000"),
            "{message}"
        );
        let long = "x".repeat(1000);
        assert!(clean_message(&long).chars().count() <= MAX_MESSAGE_CHARS + 1);
    }

    #[test]
    fn user_error_for_rate_limit_mentions_wait() {
        let e = LlmError::http(429, "slow down", Some(Duration::from_secs(7)));
        let u = e.to_user_error("Groq");
        assert_eq!(u.code, ErrorCode::RateLimited);
        assert!(u.message.contains("7 s"), "{}", u.message);
    }
}
