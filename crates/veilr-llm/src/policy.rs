//! Timeouts and retry around any [`LlmProvider`] stream (LLM-007, LLM-009).
//!
//! - **First token:** the first [`ChatDelta::Text`] must arrive within
//!   [`StreamPolicy::first_token`] of the attempt starting (connect, headers and
//!   generation start all count). Fast tier 30 s, Smart tier 60 s by default.
//! - **Idle:** after the first token, each next delta must arrive within
//!   [`StreamPolicy::idle`] (30 s).
//! - **Retry:** HTTP 429 or 5xx (or the in-stream equivalents, such as Anthropic
//!   `overloaded_error`) *before any token* is retried once, after `Retry-After` or 2 s.
//!   Nothing is retried once text has started, so the user never sees duplicated text.
//!
//! The connect timeout (10 s) is set on the HTTP client ([`crate::HttpOptions`]).

use std::sync::Arc;
use std::time::Duration;

use futures_util::stream::{BoxStream, StreamExt};
use tokio::sync::mpsc;
use tokio::time::{timeout_at, Instant};
use tokio_util::sync::{CancellationToken, DropGuard};
use veilr_contract::{ErrorCode, Tier, TimeoutSettings};

use crate::{ChatDelta, ChatRequest, LlmError, LlmProvider};

/// Delay before the retry when the provider sends no `Retry-After` (LLM-009).
pub const DEFAULT_RETRY_DELAY: Duration = Duration::from_secs(2);

/// Longest `Retry-After` we wait out automatically. Longer waits are reported to the
/// user instead (with the wait time) so the panel doesn't hang.
pub const MAX_RETRY_WAIT: Duration = Duration::from_secs(20);

/// Timeouts and retry budget for one request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamPolicy {
    /// Deadline for the first text delta, per attempt.
    pub first_token: Duration,
    /// Deadline between deltas once text has started.
    pub idle: Duration,
    /// Automatic retries before the first token (LLM-009: one).
    pub retries: u8,
    /// Delay when no `Retry-After` is given.
    pub retry_delay: Duration,
    /// Longest `Retry-After` honoured automatically.
    pub max_retry_wait: Duration,
}

impl Default for StreamPolicy {
    fn default() -> Self {
        Self::for_tier(&TimeoutSettings::default(), Tier::Fast)
    }
}

fn secs(n: u32) -> Duration {
    Duration::from_secs(u64::from(n.max(1)))
}

impl StreamPolicy {
    /// Policy from the user's timeout settings for a tier (LLM-007).
    pub fn for_tier(t: &TimeoutSettings, tier: Tier) -> Self {
        Self {
            first_token: secs(match tier {
                Tier::Fast => t.first_token_fast_sec,
                Tier::Smart => t.first_token_smart_sec,
            }),
            idle: secs(t.idle_sec),
            retries: 1,
            retry_delay: DEFAULT_RETRY_DELAY,
            max_retry_wait: MAX_RETRY_WAIT,
        }
    }
}

/// How long to wait before retrying `e`, or `None` if it must not be retried.
fn retry_wait(e: &LlmError, p: &StreamPolicy) -> Option<Duration> {
    let wait = match e {
        LlmError::Http {
            status,
            retry_after,
            ..
        } if *status == 429 || (500..=599).contains(status) => retry_after.unwrap_or(p.retry_delay),
        LlmError::Stream {
            code: ErrorCode::Server | ErrorCode::RateLimited,
            ..
        } => p.retry_delay,
        _ => return None,
    };
    (wait <= p.max_retry_wait).then_some(wait)
}

type Tx = mpsc::Sender<Result<ChatDelta, LlmError>>;

/// Streams `req` from `provider` under `policy`. Same contract as
/// [`LlmProvider::stream`], but errors before streaming are delivered as the stream's
/// only item, so callers handle one shape. Cancelling `cancel`, or dropping the stream,
/// stops the request and drops the HTTP connection (LLM-004).
pub fn stream_with_policy(
    provider: Arc<dyn LlmProvider>,
    req: ChatRequest,
    policy: StreamPolicy,
    cancel: CancellationToken,
) -> BoxStream<'static, Result<ChatDelta, LlmError>> {
    let (tx, rx) = mpsc::channel(64);
    let task_cancel = cancel.child_token();
    // Dropping the returned stream cancels the worker, which drops the HTTP stream.
    let guard: DropGuard = task_cancel.clone().drop_guard();
    tokio::spawn(run(provider, req, policy, task_cancel, tx));
    futures_util::stream::unfold((rx, guard), |(mut rx, guard)| async move {
        rx.recv().await.map(|item| (item, (rx, guard)))
    })
    .boxed()
}

/// Waits `d` unless cancelled. Returns `false` if cancelled.
async fn sleep_or_cancel(d: Duration, cancel: &CancellationToken) -> bool {
    tokio::select! {
        biased;
        () = cancel.cancelled() => false,
        () = tokio::time::sleep(d) => true,
    }
}

async fn run(
    provider: Arc<dyn LlmProvider>,
    req: ChatRequest,
    p: StreamPolicy,
    cancel: CancellationToken,
    tx: Tx,
) {
    let mut attempt: u8 = 0;
    'attempts: loop {
        let first_deadline = Instant::now() + p.first_token;
        let first_timeout =
            || LlmError::Timeout(format!("no answer within {} s", p.first_token.as_secs()));
        let can_retry = |e: &LlmError, attempt: u8| {
            if attempt < p.retries {
                retry_wait(e, &p)
            } else {
                None
            }
        };

        let started =
            timeout_at(first_deadline, provider.stream(req.clone(), cancel.clone())).await;
        let mut s = match started {
            Err(_) => {
                let _ = tx.send(Err(first_timeout())).await;
                return;
            }
            Ok(Err(e)) => {
                if let Some(wait) = can_retry(&e, attempt) {
                    tracing::info!(provider = %provider.id(), wait_ms = wait.as_millis() as u64, "retrying LLM request before first token");
                    attempt += 1;
                    if sleep_or_cancel(wait, &cancel).await {
                        continue 'attempts;
                    }
                    let _ = tx.send(Err(LlmError::Cancelled)).await;
                    return;
                }
                let _ = tx.send(Err(e)).await;
                return;
            }
            Ok(Ok(s)) => s,
        };

        let mut got_text = false;
        loop {
            let deadline = if got_text {
                Instant::now() + p.idle
            } else {
                first_deadline
            };
            match timeout_at(deadline, s.next()).await {
                Err(_) => {
                    let e = if got_text {
                        LlmError::Timeout(format!("the answer stopped for {} s", p.idle.as_secs()))
                    } else {
                        first_timeout()
                    };
                    let _ = tx.send(Err(e)).await;
                    return;
                }
                Ok(None) => return,
                Ok(Some(Ok(d))) => {
                    got_text |= matches!(d, ChatDelta::Text(_));
                    let done = d == ChatDelta::Done;
                    if tx.send(Ok(d)).await.is_err() || done {
                        return;
                    }
                }
                Ok(Some(Err(e))) => {
                    if !got_text {
                        if let Some(wait) = can_retry(&e, attempt) {
                            drop(s);
                            tracing::info!(provider = %provider.id(), wait_ms = wait.as_millis() as u64, "retrying LLM request before first token");
                            attempt += 1;
                            if sleep_or_cancel(wait, &cancel).await {
                                continue 'attempts;
                            }
                            let _ = tx.send(Err(LlmError::Cancelled)).await;
                            return;
                        }
                    }
                    let _ = tx.send(Err(e)).await;
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tier_timeouts_from_settings() {
        let t = TimeoutSettings::default();
        let fast = StreamPolicy::for_tier(&t, Tier::Fast);
        let smart = StreamPolicy::for_tier(&t, Tier::Smart);
        assert_eq!(fast.first_token, Duration::from_secs(30));
        assert_eq!(smart.first_token, Duration::from_secs(60));
        assert_eq!(fast.idle, Duration::from_secs(30));
        assert_eq!(fast.retries, 1);
        // A zero in settings never means "no time at all".
        let zero = TimeoutSettings {
            connect_sec: 0,
            first_token_fast_sec: 0,
            first_token_smart_sec: 0,
            idle_sec: 0,
        };
        assert_eq!(
            StreamPolicy::for_tier(&zero, Tier::Fast).idle,
            Duration::from_secs(1)
        );
    }

    #[test]
    fn what_is_retried() {
        let p = StreamPolicy::default();
        let http = |s, ra| LlmError::http(s, "x", ra);
        assert_eq!(retry_wait(&http(429, None), &p), Some(DEFAULT_RETRY_DELAY));
        assert_eq!(
            retry_wait(&http(429, Some(Duration::from_secs(5))), &p),
            Some(Duration::from_secs(5))
        );
        assert_eq!(retry_wait(&http(503, None), &p), Some(DEFAULT_RETRY_DELAY));
        assert_eq!(
            retry_wait(&http(429, Some(Duration::from_secs(600))), &p),
            None
        );
        assert_eq!(retry_wait(&http(401, None), &p), None);
        assert_eq!(retry_wait(&http(404, None), &p), None);
        assert_eq!(retry_wait(&LlmError::Timeout("t".into()), &p), None);
        assert_eq!(retry_wait(&LlmError::Network("n".into()), &p), None);
        assert_eq!(
            retry_wait(
                &LlmError::Stream {
                    code: ErrorCode::Server,
                    message: "Overloaded".into()
                },
                &p
            ),
            Some(DEFAULT_RETRY_DELAY)
        );
    }
}
