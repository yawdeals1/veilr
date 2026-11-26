//! User-facing errors (SRS §8, LLM-008, USA-002).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Error categories shown to the user.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ErrorCode {
    /// The provider rejected the key (401/403).
    InvalidKey,
    /// Quota or rate limit (429, OpenCode Go limits).
    RateLimited,
    /// The model id does not exist.
    ModelNotFound,
    /// The provider refused the content.
    ContentRefused,
    /// No connection, DNS failure, TLS failure.
    Network,
    /// Provider 5xx.
    Server,
    /// Connect, first-token or idle timeout.
    Timeout,
    /// Nothing configured for this action (no provider, no model, no key).
    NotConfigured,
    /// The selected model can't take images.
    VisionUnsupported,
    /// Audio device or display problem.
    Device,
    /// Database or file-system problem.
    Storage,
    /// Capture exclusion fell back to `WDA_MONITOR` or failed entirely.
    CaptureExclusion,
    /// Anything else.
    Internal,
}

/// Where the "Open settings" action should land.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SettingsSection {
    /// Providers.
    Providers,
    /// Models (tiers).
    Models,
    /// Transcription.
    Transcription,
    /// Audio devices.
    Audio,
    /// Hotkeys.
    Hotkeys,
    /// Personal context.
    Personal,
    /// Sessions and privacy.
    Privacy,
    /// Appearance.
    Appearance,
    /// Advanced.
    Advanced,
    /// About.
    About,
}

/// A one-click fix offered alongside an error.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum UserAction {
    /// Open the Settings window, optionally at a section.
    OpenSettings {
        /// Section to open.
        section: Option<SettingsSection>,
    },
    /// Retry the failed action.
    Retry,
    /// Switch transcription to local whisper (STT-009).
    SwitchToLocalStt,
    /// Re-download a whisper model.
    #[serde(rename_all = "camelCase")]
    RedownloadModel {
        /// Model id.
        model_id: String,
    },
    /// Switch the tier for this request (CTX-008).
    SwitchTier {
        /// Tier to switch to.
        tier: crate::Tier,
    },
    /// Resend without the screenshot (CTX-008).
    SendWithoutScreenshot,
    /// Open a documentation URL in the default browser.
    OpenDocs {
        /// URL to open.
        url: String,
    },
}

/// An error the user sees. `message` says what happened and what to do next, in plain
/// English, and never contains keys, transcript or personal context.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS, thiserror::Error)]
#[serde(rename_all = "camelCase")]
#[error("{message}")]
#[ts(export)]
pub struct UserError {
    /// Category.
    pub code: ErrorCode,
    /// Plain-English message.
    pub message: String,
    /// Optional one-click fix.
    #[serde(default)]
    pub action: Option<UserAction>,
}

impl UserError {
    /// Creates an error without an action.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            action: None,
        }
    }

    /// Adds a one-click fix.
    pub fn with_action(mut self, action: UserAction) -> Self {
        self.action = Some(action);
        self
    }

    /// Shorthand for an [`ErrorCode::Internal`] error.
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Internal, message)
    }

    /// The standard "no provider configured" error (SRS §8, HKY-004).
    pub fn not_configured() -> Self {
        Self::new(
            ErrorCode::NotConfigured,
            "Add an AI provider to get started.",
        )
        .with_action(UserAction::OpenSettings {
            section: Some(SettingsSection::Providers),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_error_wire_shape() {
        let e = UserError::not_configured();
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["code"], "not_configured");
        assert_eq!(v["action"]["type"], "open_settings");
        assert_eq!(v["action"]["section"], "providers");
        assert_eq!(e.to_string(), "Add an AI provider to get started.");
    }
}
