//! Server-sent events: byte stream → events → [`ChatDelta`]s (LLM-002).
//!
//! Framing is done by `eventsource-stream`, which buffers partial lines and partial UTF-8
//! sequences, so events split at any byte boundary decode the same. Each adapter supplies
//! an [`EventParser`] that turns one event into zero or more deltas.

use std::collections::VecDeque;

use bytes::Bytes;
use eventsource_stream::Eventsource as _;
use futures_util::stream::{BoxStream, Stream, StreamExt};
use tokio_util::sync::CancellationToken;

use crate::{ChatDelta, LlmError};

/// One decoded server-sent event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SseEvent {
    /// `event:` field; `"message"` when the server sent none.
    pub event: String,
    /// `data:` field (multi-line data joined with `\n`).
    pub data: String,
}

/// Result of feeding one event to an [`EventParser`].
#[derive(Debug, PartialEq)]
pub enum Step {
    /// Emit these deltas and keep reading.
    Continue(Vec<ChatDelta>),
    /// Emit these deltas, then [`ChatDelta::Done`], then stop reading.
    Finish(Vec<ChatDelta>),
}

/// Turns provider events into deltas. One parser instance handles one response.
pub trait EventParser: Send + 'static {
    /// Handles one event. An `Err` ends the stream with that error.
    fn on_event(&mut self, ev: &SseEvent) -> Result<Step, LlmError>;

    /// Called when the body ends without [`Step::Finish`]. The default emits nothing
    /// extra; [`ChatDelta::Done`] is appended either way unless this returns `Err`.
    fn on_eof(&mut self) -> Result<Vec<ChatDelta>, LlmError> {
        Ok(Vec::new())
    }
}

/// Decodes a byte stream into SSE events.
pub fn sse_events<S, E>(bytes: S) -> impl Stream<Item = Result<SseEvent, LlmError>> + Send
where
    S: Stream<Item = Result<Bytes, E>> + Send + 'static,
    E: std::fmt::Display + Send + 'static,
{
    bytes.eventsource().map(|r| match r {
        Ok(ev) => Ok(SseEvent {
            event: if ev.event.is_empty() {
                "message".to_owned()
            } else {
                ev.event
            },
            data: ev.data,
        }),
        Err(eventsource_stream::EventStreamError::Transport(e)) => Err(LlmError::Network(
            crate::error::clean_message(&e.to_string()),
        )),
        Err(e) => Err(LlmError::Decode(e.to_string())),
    })
}

struct State<P> {
    events: BoxStream<'static, Result<SseEvent, LlmError>>,
    parser: P,
    queue: VecDeque<Result<ChatDelta, LlmError>>,
    finished: bool,
    cancel: CancellationToken,
}

impl<P: EventParser> State<P> {
    fn finish_ok(&mut self, deltas: Vec<ChatDelta>) {
        self.queue.extend(deltas.into_iter().map(Ok));
        self.queue.push_back(Ok(ChatDelta::Done));
        self.finished = true;
    }

    fn finish_err(&mut self, e: LlmError) {
        self.queue.push_back(Err(e));
        self.finished = true;
    }
}

/// Runs `parser` over the SSE events in `bytes`, yielding deltas as soon as each event
/// arrives. The stream ends after [`ChatDelta::Done`] or the first error. Cancelling
/// `cancel` yields [`LlmError::Cancelled`] and drops the underlying body at once (LLM-004).
pub fn delta_stream<S, E, P>(
    bytes: S,
    parser: P,
    cancel: CancellationToken,
) -> BoxStream<'static, Result<ChatDelta, LlmError>>
where
    S: Stream<Item = Result<Bytes, E>> + Send + 'static,
    E: std::fmt::Display + Send + 'static,
    P: EventParser,
{
    let state = State {
        events: sse_events(bytes).boxed(),
        parser,
        queue: VecDeque::new(),
        finished: false,
        cancel,
    };
    futures_util::stream::unfold(state, |mut st| async move {
        loop {
            if let Some(item) = st.queue.pop_front() {
                return Some((item, st));
            }
            if st.finished {
                return None;
            }
            let next = tokio::select! {
                biased;
                () = st.cancel.cancelled() => {
                    st.finish_err(LlmError::Cancelled);
                    continue;
                }
                n = st.events.next() => n,
            };
            match next {
                None => match st.parser.on_eof() {
                    Ok(d) => st.finish_ok(d),
                    Err(e) => st.finish_err(e),
                },
                Some(Err(e)) => st.finish_err(e),
                Some(Ok(ev)) => match st.parser.on_event(&ev) {
                    Ok(Step::Continue(d)) => st.queue.extend(d.into_iter().map(Ok)),
                    Ok(Step::Finish(d)) => st.finish_ok(d),
                    Err(e) => st.finish_err(e),
                },
            }
        }
    })
    .boxed()
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::stream;

    /// Collects events from `body` delivered in the given chunks.
    async fn decode(chunks: Vec<Vec<u8>>) -> Vec<SseEvent> {
        let s = stream::iter(chunks.into_iter().map(|c| Ok::<_, String>(Bytes::from(c))));
        sse_events(s)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
            .unwrap_or_else(|e| panic!("decode failed: {e}"))
    }

    const BODY: &str = "event: content_block_delta\r\n\
data: {\"text\":\"héllo — 世界 🎉\"}\r\n\
\r\n\
: keep-alive comment\n\
\n\
data: line one\n\
data: line two\n\
\n\
data: {\"x\":1}\r\r\
data: [DONE]\n\n";

    fn expected() -> Vec<SseEvent> {
        vec![
            SseEvent {
                event: "content_block_delta".into(),
                data: "{\"text\":\"héllo — 世界 🎉\"}".into(),
            },
            SseEvent {
                event: "message".into(),
                data: "line one\nline two".into(),
            },
            SseEvent {
                event: "message".into(),
                data: "{\"x\":1}".into(),
            },
            SseEvent {
                event: "message".into(),
                data: "[DONE]".into(),
            },
        ]
    }

    #[tokio::test]
    async fn whole_body_decodes() {
        assert_eq!(decode(vec![BODY.as_bytes().to_vec()]).await, expected());
    }

    #[tokio::test]
    async fn split_at_every_byte_boundary() {
        let b = BODY.as_bytes();
        for i in 1..b.len() {
            let got = decode(vec![b[..i].to_vec(), b[i..].to_vec()]).await;
            assert_eq!(got, expected(), "split at byte {i}");
        }
    }

    #[tokio::test]
    async fn one_byte_chunks() {
        let chunks = BODY.as_bytes().iter().map(|b| vec![*b]).collect();
        assert_eq!(decode(chunks).await, expected());
    }

    #[tokio::test]
    async fn split_at_every_pair_of_boundaries() {
        let b = BODY.as_bytes();
        for i in 1..b.len() {
            for j in (i + 1)..b.len() {
                let got = decode(vec![b[..i].to_vec(), b[i..j].to_vec(), b[j..].to_vec()]).await;
                assert_eq!(got, expected(), "split at bytes {i},{j}");
            }
        }
    }

    struct Echo;
    impl EventParser for Echo {
        fn on_event(&mut self, ev: &SseEvent) -> Result<Step, LlmError> {
            if ev.data == "[DONE]" {
                Ok(Step::Finish(vec![]))
            } else if ev.data == "boom" {
                Err(LlmError::Decode("boom".into()))
            } else {
                Ok(Step::Continue(vec![ChatDelta::Text(ev.data.clone())]))
            }
        }
    }

    fn body(s: &'static str) -> impl Stream<Item = Result<Bytes, String>> + Send + 'static {
        stream::iter(vec![Ok(Bytes::from_static(s.as_bytes()))])
    }

    #[tokio::test]
    async fn deltas_then_done_and_stop_after_finish() {
        let got: Vec<_> = delta_stream(
            body("data: a\n\ndata: b\n\ndata: [DONE]\n\ndata: ignored\n\n"),
            Echo,
            CancellationToken::new(),
        )
        .collect()
        .await;
        assert_eq!(
            got,
            vec![
                Ok(ChatDelta::Text("a".into())),
                Ok(ChatDelta::Text("b".into())),
                Ok(ChatDelta::Done)
            ]
        );
    }

    #[tokio::test]
    async fn eof_without_sentinel_still_ends_with_done() {
        let got: Vec<_> = delta_stream(body("data: a\n\n"), Echo, CancellationToken::new())
            .collect()
            .await;
        assert_eq!(
            got,
            vec![Ok(ChatDelta::Text("a".into())), Ok(ChatDelta::Done)]
        );
    }

    #[tokio::test]
    async fn parser_error_ends_stream() {
        let got: Vec<_> = delta_stream(
            body("data: a\n\ndata: boom\n\ndata: c\n\n"),
            Echo,
            CancellationToken::new(),
        )
        .collect()
        .await;
        assert_eq!(
            got,
            vec![
                Ok(ChatDelta::Text("a".into())),
                Err(LlmError::Decode("boom".into()))
            ]
        );
    }

    #[tokio::test]
    async fn cancel_ends_a_stalled_stream() {
        // A body that sends one event and then never finishes.
        let s = stream::iter(vec![Ok::<_, String>(Bytes::from_static(b"data: a\n\n"))])
            .chain(stream::pending());
        let cancel = CancellationToken::new();
        let mut d = delta_stream(s, Echo, cancel.clone());
        assert_eq!(d.next().await, Some(Ok(ChatDelta::Text("a".into()))));
        cancel.cancel();
        let r = tokio::time::timeout(std::time::Duration::from_millis(200), d.next()).await;
        assert_eq!(r, Ok(Some(Err(LlmError::Cancelled))));
        assert_eq!(d.next().await, None);
    }
}
