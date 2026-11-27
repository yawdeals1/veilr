//! One-time fallback to the other tier's provider when OpenCode Go hits a limit (OCG-008).
//!
//! [`stream_with_fallback`] runs the request on the primary provider under the normal
//! [`StreamPolicy`]. If that fails with a quota/rate-limit error *before any text*, and a
//! [`FallbackTarget`] was given, it emits [`ChatDelta::FellBack`] and sends the same
//! request once to the target, with the target's model. A failure there is final: there
//! is never a second fallback. Choosing the target (Go primary, fallback setting on,
//! other tier configured and not Go) is [`crate::LlmProviderService::fallback_for`].

use std::sync::Arc;

use futures_util::stream::{BoxStream, StreamExt};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use veilr_contract::ErrorCode;

use crate::{stream_with_policy, ChatDelta, ChatRequest, LlmError, LlmProvider, StreamPolicy};

/// Where to resend a request once if the primary provider hits its limit.
#[derive(Clone)]
pub struct FallbackTarget {
    /// The fallback adapter.
    pub provider: Arc<dyn LlmProvider>,
    /// Model to use on it (the other tier's model).
    pub model: String,
    /// Display name, for the notice.
    pub name: String,
    /// Timeouts for the fallback attempt (the other tier's policy).
    pub policy: StreamPolicy,
}

impl std::fmt::Debug for FallbackTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FallbackTarget")
            .field("provider", &self.provider.id())
            .field("model", &self.model)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// The notice shown when a request was moved to another provider (OCG-008).
pub fn fallback_notice(from: &str, to: &str, model: &str) -> String {
    format!("{from} hit its usage limit, so this answer comes from {to} ({model}).")
}

/// Streams `req` from `primary`, falling back once to `fallback` on a limit error before
/// the first token. Same item contract as [`stream_with_policy`]; cancelling `cancel` or
/// dropping the stream stops whichever request is running.
pub fn stream_with_fallback(
    primary: Arc<dyn LlmProvider>,
    primary_name: String,
    req: ChatRequest,
    policy: StreamPolicy,
    fallback: Option<FallbackTarget>,
    cancel: CancellationToken,
) -> BoxStream<'static, Result<ChatDelta, LlmError>> {
    let Some(target) = fallback else {
        return stream_with_policy(primary, req, policy, cancel);
    };
    let (tx, rx) = mpsc::channel(64);
    let task_cancel = cancel.child_token();
    let guard = task_cancel.clone().drop_guard();
    tokio::spawn(async move {
        let mut started = false;
        let mut s = stream_with_policy(primary, req.clone(), policy, task_cancel.clone());
        while let Some(item) = s.next().await {
            match item {
                Err(e) if !started && e.code() == ErrorCode::RateLimited => {
                    drop(s);
                    tracing::info!(
                        to = %target.provider.id(),
                        "primary provider hit a limit; falling back once"
                    );
                    let notice = ChatDelta::FellBack {
                        from: primary_name,
                        to: target.name.clone(),
                        model: target.model.clone(),
                    };
                    if tx.send(Ok(notice)).await.is_err() {
                        return;
                    }
                    let req = ChatRequest {
                        model: target.model,
                        ..req
                    };
                    let mut fb =
                        stream_with_policy(target.provider, req, target.policy, task_cancel);
                    while let Some(item) = fb.next().await {
                        if tx.send(item).await.is_err() {
                            return;
                        }
                    }
                    return;
                }
                item => {
                    started |= matches!(item, Ok(ChatDelta::Text(_)));
                    if tx.send(item).await.is_err() {
                        return;
                    }
                }
            }
        }
    });
    futures_util::stream::unfold((rx, guard), |(mut rx, guard)| async move {
        rx.recv().await.map(|item| (item, (rx, guard)))
    })
    .boxed()
}
