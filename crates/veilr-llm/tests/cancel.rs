//! Cancellation drops the HTTP stream within 200 ms (B2-08: LLM-004).
//!
//! A raw TCP server streams one SSE event every 50 ms forever and records the moment the
//! client closes the socket, so the tests check the connection itself is dropped, not
//! just that our stream stops yielding.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use std::time::Duration;

use common::*;
use futures_util::StreamExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use veilr_contract::ProviderKind;
use veilr_llm::{
    provider_for, stream_with_policy, ApiKey, ChatDelta, LlmError, LlmProvider, StreamPolicy,
};

/// Budget from LLM-004.
const BUDGET: Duration = Duration::from_millis(200);

/// One SSE event per adapter format.
#[derive(Clone, Copy)]
enum Format {
    OpenAi,
    Anthropic,
    Gemini,
}

impl Format {
    fn event(self, n: usize) -> String {
        match self {
            Format::OpenAi => format!(
                "data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"t{n} \"}}}}]}}\n\n"
            ),
            Format::Anthropic => format!(
                "event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"t{n} \"}}}}\n\n"
            ),
            Format::Gemini => format!(
                "data: {{\"candidates\":[{{\"content\":{{\"parts\":[{{\"text\":\"t{n} \"}}],\"role\":\"model\"}}}}]}}\n\n"
            ),
        }
    }
}

/// Starts the drip server. Returns its base URL and a receiver for the instant the client
/// closed the connection.
async fn drip_server(format: Format) -> (String, oneshot::Receiver<Instant>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (closed_tx, closed_rx) = oneshot::channel();
    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        // Read the request head and body (small JSON) before answering.
        let mut buf = vec![0u8; 64 * 1024];
        let mut seen = Vec::new();
        loop {
            let n = sock.read(&mut buf).await.unwrap();
            seen.extend_from_slice(&buf[..n]);
            if let Some(end) = find(&seen, b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&seen[..end]).to_ascii_lowercase();
                let len = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if seen.len() >= end + 4 + len {
                    break;
                }
            }
        }
        sock.write_all(
            b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n",
        )
        .await
        .unwrap();
        let mut tick = tokio::time::interval(Duration::from_millis(50));
        let mut n = 0usize;
        loop {
            tokio::select! {
                r = sock.read(&mut buf) => {
                    // 0 bytes or an error: the client closed the connection.
                    if matches!(r, Ok(0) | Err(_)) {
                        let _ = closed_tx.send(Instant::now());
                        return;
                    }
                }
                _ = tick.tick() => {
                    if sock.write_all(format.event(n).as_bytes()).await.is_err() {
                        let _ = closed_tx.send(Instant::now());
                        return;
                    }
                    n += 1;
                }
            }
        }
    });
    (format!("http://{addr}"), closed_rx)
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

fn provider(format: Format, base: &str) -> std::sync::Arc<dyn LlmProvider> {
    let (id, kind, base) = match format {
        Format::OpenAi => (
            "openai_compat:drip",
            ProviderKind::OpenaiCompat,
            format!("{base}/v1"),
        ),
        Format::Anthropic => ("anthropic", ProviderKind::Anthropic, base.to_owned()),
        Format::Gemini => ("gemini", ProviderKind::Gemini, format!("{base}/v1beta")),
    };
    let cfg = config(id, kind, &base, true);
    provider_for(&cfg, Some(ApiKey::new("sk-test-000")), client()).unwrap()
}

async fn assert_cancel_drops_connection(format: Format) {
    let (base, closed) = drip_server(format).await;
    let p = provider(format, &base);
    let cancel = CancellationToken::new();
    let mut s = p.stream(text_request("m"), cancel.clone()).await.unwrap();
    // Let a few tokens through.
    for _ in 0..3 {
        assert!(matches!(s.next().await, Some(Ok(ChatDelta::Text(_)))));
    }
    let t0 = Instant::now();
    cancel.cancel();
    let r = tokio::time::timeout(BUDGET, s.next()).await;
    assert_eq!(r, Ok(Some(Err(LlmError::Cancelled))));
    assert_eq!(s.next().await, None);
    drop(s);
    let closed_at = tokio::time::timeout(BUDGET, closed).await.unwrap().unwrap();
    let took = closed_at.duration_since(t0);
    assert!(took <= BUDGET, "connection closed after {took:?}");
}

#[tokio::test]
async fn cancel_drops_openai_stream() {
    assert_cancel_drops_connection(Format::OpenAi).await;
}

#[tokio::test]
async fn cancel_drops_anthropic_stream() {
    assert_cancel_drops_connection(Format::Anthropic).await;
}

#[tokio::test]
async fn cancel_drops_gemini_stream() {
    assert_cancel_drops_connection(Format::Gemini).await;
}

#[tokio::test]
async fn cancel_through_policy_drops_connection() {
    let (base, closed) = drip_server(Format::OpenAi).await;
    let cancel = CancellationToken::new();
    let mut s = stream_with_policy(
        provider(Format::OpenAi, &base),
        text_request("m"),
        StreamPolicy::default(),
        cancel.clone(),
    );
    assert!(matches!(s.next().await, Some(Ok(ChatDelta::Text(_)))));
    let t0 = Instant::now();
    cancel.cancel();
    // Deltas already buffered may still arrive; the stream must end with Cancelled fast.
    let rest = tokio::time::timeout(BUDGET, s.by_ref().collect::<Vec<_>>())
        .await
        .unwrap();
    assert_eq!(rest.last(), Some(&Err(LlmError::Cancelled)));
    let closed_at = tokio::time::timeout(BUDGET, closed).await.unwrap().unwrap();
    assert!(closed_at.duration_since(t0) <= BUDGET);
}

#[tokio::test]
async fn dropping_the_stream_drops_connection() {
    let (base, closed) = drip_server(Format::OpenAi).await;
    let mut s = stream_with_policy(
        provider(Format::OpenAi, &base),
        text_request("m"),
        StreamPolicy::default(),
        CancellationToken::new(),
    );
    assert!(matches!(s.next().await, Some(Ok(ChatDelta::Text(_)))));
    let t0 = Instant::now();
    drop(s);
    let closed_at = tokio::time::timeout(BUDGET, closed).await.unwrap().unwrap();
    assert!(closed_at.duration_since(t0) <= BUDGET);
}
