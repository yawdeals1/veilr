//! AI request and response types (SRS §4.11, §5.2.1, §5.2.3).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{ErrorCode, RequestId, SessionId, ThreadId};

/// Assistance modes (MOD-001..006).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Mode {
    /// "What should I say?"
    Say,
    /// Smart assist with a screenshot.
    Assist,
    /// Typed question.
    Ask,
    /// Summary of the session so far.
    Recap,
    /// Coding help from screenshot(s).
    Code,
    /// End-of-session notes.
    Notes,
    /// Follow-up in an existing thread.
    FollowUp,
}

/// Model tier (LLM-006).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Tier {
    /// Quick, cheap model.
    #[default]
    Fast,
    /// Stronger, slower model.
    Smart,
}

impl Tier {
    /// The other tier.
    pub fn toggled(self) -> Self {
        match self {
            Tier::Fast => Tier::Smart,
            Tier::Smart => Tier::Fast,
        }
    }
}

/// Arguments of the `ai_run` command.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AiRunRequest {
    /// Which mode to run.
    pub mode: Mode,
    /// Tier override; `None` = the mode's default tier.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub tier: Option<Tier>,
    /// User text (Ask, follow-up).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub text: Option<String>,
    /// Attach a screenshot; `None` = the mode's default.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub include_screen: Option<bool>,
    /// Attach the transcript window; `None` = the mode's default.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub include_transcript: Option<bool>,
    /// Continue this thread (follow-up).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub thread_id: Option<ThreadId>,
    /// Session to attach the exchange to; `None` = the active session, if any.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub session_id: Option<SessionId>,
}

impl AiRunRequest {
    /// A request for `mode` with every option at its default.
    pub fn new(mode: Mode) -> Self {
        Self {
            mode,
            tier: None,
            text: None,
            include_screen: None,
            include_transcript: None,
            thread_id: None,
            session_id: None,
        }
    }
}

/// Return value of the `ai_run` command.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AiRunResult {
    /// Id to pass to `ai_cancel`.
    pub request_id: RequestId,
}

/// Events on the per-request response channel (SRS §5.2.3). Order: `Started`, any number of
/// `Delta`, optionally `Usage`, then exactly one of `Done`, `Cancelled` or `Error`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum ResponseEvent {
    /// The request was accepted and is being sent.
    #[serde(rename_all = "camelCase")]
    Started {
        /// Request id.
        request_id: RequestId,
        /// Thread the response belongs to (pass back for follow-ups).
        thread_id: ThreadId,
        /// Mode that is running.
        mode: Mode,
        /// Tier in use.
        tier: Tier,
        /// Model name shown in the response chrome (MOD-007).
        model: String,
    },
    /// More response text (Markdown).
    Delta {
        /// Text to append.
        text: String,
    },
    /// Token usage reported by the provider.
    #[serde(rename_all = "camelCase")]
    Usage {
        /// Prompt tokens.
        input_tokens: u32,
        /// Completion tokens.
        output_tokens: u32,
    },
    /// The response finished.
    #[serde(rename_all = "camelCase")]
    Done {
        /// Latency to first token.
        #[ts(type = "number")]
        first_token_ms: u64,
        /// Total latency.
        #[ts(type = "number")]
        total_ms: u64,
    },
    /// The request was cancelled.
    Cancelled,
    /// The request failed.
    Error {
        /// Error category.
        code: ErrorCode,
        /// Plain-English message (USA-002).
        message: String,
    },
}

impl ResponseEvent {
    /// True for `Done`, `Cancelled` and `Error`.
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            ResponseEvent::Done { .. } | ResponseEvent::Cancelled | ResponseEvent::Error { .. }
        )
    }
}
