//! `MockAssistant`: streams lorem-ipsum deltas with realistic timing and honours cancel.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use crate::{
    AiRunRequest, Assistant, ErrorCode, Mode, RequestId, ResponseEvent, ResponseSink, ThreadId,
    Tier, UserError,
};

const LOREM: &str = "**Suggested reply:** That's a great question. Lorem ipsum dolor sit amet, \
consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua.\n\n\
- Ut enim ad minim veniam, quis nostrud exercitation.\n\
- Duis aute irure dolor in reprehenderit in voluptate.\n\
- Excepteur sint occaecat cupidatat non proident.\n\n\
```python\ndef answer():\n    return 42\n```\n";

/// Scripted [`Assistant`].
#[derive(Debug)]
pub struct MockAssistant {
    first_token_delay: Duration,
    delta_interval: Duration,
    fail_with: Mutex<Option<ErrorCode>>,
    running: Arc<Mutex<HashMap<RequestId, CancellationToken>>>,
    /// Cancels the previous request on a new one, unless it's a follow-up (LLM-005).
    current: Mutex<Option<RequestId>>,
}

impl Default for MockAssistant {
    fn default() -> Self {
        Self::new(Duration::from_millis(400), Duration::from_millis(30))
    }
}

impl MockAssistant {
    /// A mock with the given latency to first token and spacing between deltas.
    pub fn new(first_token_delay: Duration, delta_interval: Duration) -> Self {
        Self {
            first_token_delay,
            delta_interval,
            fail_with: Mutex::new(None),
            running: Arc::new(Mutex::new(HashMap::new())),
            current: Mutex::new(None),
        }
    }

    /// Fast timings for tests.
    pub fn instant() -> Self {
        Self::new(Duration::from_millis(1), Duration::from_millis(1))
    }

    /// Make the next requests fail with `code` (`None` = succeed again).
    pub fn set_fail_with(&self, code: Option<ErrorCode>) {
        if let Ok(mut f) = self.fail_with.lock() {
            *f = code;
        }
    }

    fn tier_for(req: &AiRunRequest) -> Tier {
        req.tier.unwrap_or(match req.mode {
            Mode::Code | Mode::Notes => Tier::Smart,
            _ => Tier::Fast,
        })
    }
}

#[async_trait]
impl Assistant for MockAssistant {
    async fn run(
        &self,
        req: AiRunRequest,
        sink: Arc<dyn ResponseSink>,
    ) -> Result<RequestId, UserError> {
        if req.mode == Mode::Ask && req.text.as_deref().is_none_or(str::is_empty) {
            return Err(UserError::new(
                ErrorCode::Internal,
                "Type a question first, then press Enter.",
            ));
        }

        let id = RequestId::new();
        let token = CancellationToken::new();
        let is_follow_up = req.thread_id.is_some();
        {
            let mut running = self
                .running
                .lock()
                .map_err(|_| UserError::internal("The mock assistant is unavailable."))?;
            if let Ok(mut cur) = self.current.lock() {
                if let (Some(prev), false) = (cur.take(), is_follow_up) {
                    if let Some(t) = running.get(&prev) {
                        t.cancel();
                    }
                }
                *cur = Some(id);
            }
            running.insert(id, token.clone());
        }

        let fail = self.fail_with.lock().ok().and_then(|f| *f);
        let tier = Self::tier_for(&req);
        let thread_id = req.thread_id.unwrap_or_default();
        let (first, gap) = (self.first_token_delay, self.delta_interval);
        let running = Arc::clone(&self.running);

        tokio::spawn(async move {
            stream(
                id,
                thread_id,
                req.mode,
                tier,
                fail,
                first,
                gap,
                &token,
                sink.as_ref(),
            )
            .await;
            if let Ok(mut r) = running.lock() {
                r.remove(&id);
            }
        });
        Ok(id)
    }

    fn cancel(&self, id: RequestId) {
        if let Ok(r) = self.running.lock() {
            if let Some(t) = r.get(&id) {
                t.cancel();
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn stream(
    id: RequestId,
    thread_id: ThreadId,
    mode: Mode,
    tier: Tier,
    fail: Option<ErrorCode>,
    first: Duration,
    gap: Duration,
    token: &CancellationToken,
    sink: &dyn ResponseSink,
) {
    let start = Instant::now();
    sink.send(ResponseEvent::Started {
        request_id: id,
        thread_id,
        mode,
        tier,
        model: format!("mock-{}", if tier == Tier::Fast { "fast" } else { "smart" }),
    });

    tokio::select! {
        _ = token.cancelled() => { sink.send(ResponseEvent::Cancelled); return; }
        _ = tokio::time::sleep(first) => {}
    }

    if let Some(code) = fail {
        sink.send(ResponseEvent::Error {
            code,
            message: format!("Mock failure ({code:?}). Check your provider in Settings."),
        });
        return;
    }

    let first_token_ms = start.elapsed().as_millis() as u64;
    let mut out_tokens = 0u32;
    for word in LOREM.split_inclusive(' ') {
        if token.is_cancelled() {
            sink.send(ResponseEvent::Cancelled);
            return;
        }
        sink.send(ResponseEvent::Delta {
            text: word.to_string(),
        });
        out_tokens += 1;
        tokio::select! {
            _ = token.cancelled() => { sink.send(ResponseEvent::Cancelled); return; }
            _ = tokio::time::sleep(gap) => {}
        }
    }
    sink.send(ResponseEvent::Usage {
        input_tokens: 512,
        output_tokens: out_tokens,
    });
    sink.send(ResponseEvent::Done {
        first_token_ms,
        total_ms: start.elapsed().as_millis() as u64,
    });
}
