//! Rolling summaries for long sessions (CTX-004).
//!
//! While a session runs, every [`SUMMARY_SPAN_MS`] (10 minutes) of transcript is
//! summarised in the background with the Fast tier and stored (`rolling_summaries`).
//! The spans are back to back from the start of the session, so the summaries form a
//! chain that covers `0..covered_to`.
//!
//! When Recap or Notes would not fit the whole transcript in the tier's budget, they
//! send the chain of summaries followed by the raw transcript after it
//! ([`plan`]). A span with nothing said gets a stock summary without a model call, so
//! the chain has no gaps.
//!
//! [`RollingSummaries`] is the in-memory copy for the active session, shared by the
//! session service (which writes it) and the Assistant (which reads it for Recap).

use std::sync::{Mutex, MutexGuard};

use futures_util::StreamExt;
use tokio_util::sync::CancellationToken;
use veilr_contract::{ErrorCode, Segment, SessionId, Tier, TierConfig, UserError};
use veilr_llm::{ChatDelta, ChatMessage, ChatRequest};
pub use veilr_store::sessions::RollingSummary;

use crate::assistant::ChatBackend;
use crate::prompts::{system_prompt, PromptKind, PromptVars};
use crate::transcript::{format_line, TranscriptLine};

/// Length of transcript one rolling summary covers (CTX-004).
pub const SUMMARY_SPAN_MS: u64 = 10 * 60 * 1000;

/// Tokens kept free for the system prompt and request when deciding whether the raw
/// transcript fits the budget on its own.
pub const RESERVE_TOKENS: usize = 1_500;

/// Stock summary for a span in which nothing was transcribed.
pub const NOTHING_SAID_SUMMARY: &str = "- (Nothing was said in this part.)";

/// The in-memory rolling summaries of the active session.
#[derive(Debug, Default)]
pub struct RollingSummaries {
    inner: Mutex<(Option<SessionId>, Vec<RollingSummary>)>,
}

impl RollingSummaries {
    /// Empty.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, (Option<SessionId>, Vec<RollingSummary>)> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Holds `parts` (in time order) for `session`, forgetting anything else.
    pub fn reset(&self, session: Option<SessionId>, mut parts: Vec<RollingSummary>) {
        parts.sort_by_key(|p| (p.t_from_ms, p.t_to_ms));
        *self.lock() = (session, parts);
    }

    /// Adds a summary of `session`. Ignored if another session is held.
    pub fn push(&self, session: SessionId, part: RollingSummary) {
        let mut g = self.lock();
        if g.0 == Some(session) {
            g.1.push(part);
            g.1.sort_by_key(|p| (p.t_from_ms, p.t_to_ms));
        }
    }

    /// The summaries of `session`, in time order (empty if another session is held).
    pub fn parts(&self, session: SessionId) -> Vec<RollingSummary> {
        let g = self.lock();
        if g.0 == Some(session) {
            g.1.clone()
        } else {
            Vec::new()
        }
    }

    /// End of the summary chain of `session`, in ms (0 if none).
    pub fn covered_to(&self, session: SessionId) -> u64 {
        chain(&self.parts(session)).1
    }
}

/// The back-to-back summaries from 0, and where they end. Stops at the first gap.
pub fn chain(parts: &[RollingSummary]) -> (Vec<RollingSummary>, u64) {
    let mut out = Vec::new();
    let mut end = 0;
    for p in parts {
        if p.t_from_ms == end && p.t_to_ms > end {
            end = p.t_to_ms;
            out.push(p.clone());
        } else if p.t_from_ms > end {
            break;
        }
    }
    (out, end)
}

fn clock(ms: u64) -> String {
    let secs = ms / 1000;
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

/// A summary as the model sees it: `[00:00–10:00]` then its bullets.
pub fn format_part(p: &RollingSummary) -> String {
    format!(
        "[{}–{}]\n{}",
        clock(p.t_from_ms),
        clock(p.t_to_ms),
        p.text.trim()
    )
}

/// What Recap or Notes sends as conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Formatted summaries, oldest first (empty when the raw transcript fits).
    pub summaries: Vec<String>,
    /// Raw transcript sent after them: from this time on, in ms.
    pub raw_from_ms: u64,
}

/// Chooses between the raw transcript alone and summaries plus the latest raw part
/// (CTX-004). `raw_tokens` is the size of the whole transcript and `raw_complete`
/// whether all of it is at hand (not cut from memory). Summaries are used only when the
/// raw transcript doesn't fit `budget` (less [`RESERVE_TOKENS`]) and a chain exists.
pub fn plan(
    parts: &[RollingSummary],
    raw_tokens: usize,
    raw_complete: bool,
    budget: usize,
) -> Plan {
    let fits = raw_complete && raw_tokens <= budget.saturating_sub(RESERVE_TOKENS);
    let (chain, end) = chain(parts);
    if fits || chain.is_empty() {
        return Plan {
            summaries: Vec::new(),
            raw_from_ms: 0,
        };
    }
    Plan {
        summaries: chain.iter().map(format_part).collect(),
        raw_from_ms: end,
    }
}

/// Streams a request to the end and returns the answer text and the model that wrote
/// it (which differs from the request's after an OpenCode Go fallback). `provider` is
/// the provider's display name, for error messages.
pub async fn collect_answer(
    backend: &dyn ChatBackend,
    tier: Tier,
    provider: &str,
    req: ChatRequest,
    cancel: CancellationToken,
) -> Result<(String, String), UserError> {
    let mut model = req.model.clone();
    let mut stream = backend.stream(tier, req, cancel.clone()).await?;
    let mut text = String::new();
    loop {
        let item = tokio::select! {
            biased;
            () = cancel.cancelled() => {
                return Err(UserError::new(ErrorCode::Internal, "The request was cancelled."));
            }
            item = stream.next() => item,
        };
        match item {
            Some(Ok(ChatDelta::Text(t))) => text.push_str(&t),
            Some(Ok(ChatDelta::FellBack { model: m, .. })) => model = m,
            Some(Ok(ChatDelta::Usage { .. })) => {}
            Some(Ok(ChatDelta::Done)) | None => break,
            Some(Err(e)) => return Err(e.to_user_error(provider)),
        }
    }
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err(UserError::new(
            ErrorCode::Server,
            "The model sent an empty answer. Try again.",
        ));
    }
    Ok((text, model))
}

/// Summarises one span of transcript with the Fast tier (CTX-004). A span with no
/// (non-echo) segments gets [`NOTHING_SAID_SUMMARY`] without a model call.
pub async fn summarise_span(
    backend: &dyn ChatBackend,
    fast: &TierConfig,
    provider: &str,
    from_ms: u64,
    to_ms: u64,
    segments: &[Segment],
    cancel: CancellationToken,
) -> Result<RollingSummary, UserError> {
    let lines = TranscriptLine::from_segments(segments);
    let text = if lines.is_empty() {
        NOTHING_SAID_SUMMARY.to_string()
    } else {
        let mut msg = String::from("# Conversation transcript\n\n");
        for s in segments.iter().filter(|s| !s.is_echo) {
            msg.push_str(&format_line(s));
            msg.push('\n');
        }
        msg.push_str("\n# Request\n\nSummarise this part of the conversation.");
        let req = ChatRequest {
            model: fast.model.clone(),
            system: system_prompt(PromptKind::RollingSummary, &PromptVars::default()),
            messages: vec![ChatMessage::user(msg)],
            max_output_tokens: fast.max_output_tokens,
            temperature: Some(fast.temperature),
            conversation_id: None,
        };
        collect_answer(backend, Tier::Fast, provider, req, cancel)
            .await?
            .0
    };
    Ok(RollingSummary {
        t_from_ms: from_ms,
        t_to_ms: to_ms,
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(from: u64, to: u64, text: &str) -> RollingSummary {
        RollingSummary {
            t_from_ms: from,
            t_to_ms: to,
            text: text.into(),
        }
    }

    #[test]
    fn chain_stops_at_the_first_gap() {
        let parts = [
            part(0, 600_000, "a"),
            part(600_000, 1_200_000, "b"),
            part(1_800_000, 2_400_000, "d"),
        ];
        let (c, end) = chain(&parts);
        assert_eq!(c.len(), 2);
        assert_eq!(end, 1_200_000);
        assert_eq!(chain(&[part(5, 10, "x")]).1, 0);
    }

    #[test]
    fn plan_uses_raw_when_it_fits_and_summaries_otherwise() {
        let parts = [part(0, 600_000, "- a"), part(600_000, 1_200_000, "- b")];
        let raw = plan(&parts, 1_000, true, 8_000);
        assert!(raw.summaries.is_empty());
        assert_eq!(raw.raw_from_ms, 0);

        let long = plan(&parts, 20_000, true, 8_000);
        assert_eq!(long.summaries, ["[00:00–10:00]\n- a", "[10:00–20:00]\n- b"]);
        assert_eq!(long.raw_from_ms, 1_200_000);

        // Incomplete raw transcript also prefers the summaries.
        assert_eq!(plan(&parts, 10, false, 8_000).raw_from_ms, 1_200_000);
        // No chain: raw it is, trimmed by the builder.
        assert!(plan(&[], 20_000, true, 8_000).summaries.is_empty());
    }

    #[test]
    fn rolling_summaries_hold_one_session() {
        let rs = RollingSummaries::new();
        let s = SessionId::new();
        rs.reset(
            Some(s),
            vec![part(600_000, 1_200_000, "b"), part(0, 600_000, "a")],
        );
        assert_eq!(rs.covered_to(s), 1_200_000);
        rs.push(SessionId::new(), part(1_200_000, 1_800_000, "ignored"));
        rs.push(s, part(1_200_000, 1_800_000, "c"));
        assert_eq!(rs.parts(s).len(), 3);
        assert!(rs.parts(SessionId::new()).is_empty());
    }
}
