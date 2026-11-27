//! Timeouts, retry and error categories (B2-07: LLM-007, LLM-008, LLM-009).

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use futures_util::stream::{self, BoxStream, StreamExt};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use veilr_contract::{ErrorCode, ModelInfo, ProviderKind, Tier, TimeoutSettings};
use veilr_llm::{
    provider_for, stream_with_policy, ChatDelta, ChatRequest, LlmError, LlmProvider, ProviderId,
    StreamPolicy,
};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

// ---------------------------------------------------------------------------------------
// Scripted provider (deterministic, paused clock)
// ---------------------------------------------------------------------------------------

#[derive(Clone)]
enum Item {
    Delta(Result<ChatDelta, LlmError>),
    Wait(Duration),
    Hang,
}

enum Attempt {
    Reject(LlmError),
    Stream(Vec<Item>),
}

struct Scripted {
    attempts: Mutex<VecDeque<Attempt>>,
    calls: AtomicUsize,
}

impl Scripted {
    fn new(attempts: Vec<Attempt>) -> Arc<Self> {
        Arc::new(Self {
            attempts: Mutex::new(attempts.into()),
            calls: AtomicUsize::new(0),
        })
    }
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl LlmProvider for Scripted {
    fn id(&self) -> ProviderId {
        ProviderId::new("scripted")
    }
    async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        Ok(Vec::new())
    }
    async fn test(&self) -> Result<(), LlmError> {
        Ok(())
    }
    async fn stream(
        &self,
        _req: ChatRequest,
        _cancel: CancellationToken,
    ) -> Result<BoxStream<'static, Result<ChatDelta, LlmError>>, LlmError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let next = self.attempts.lock().unwrap().pop_front();
        match next {
            None => panic!("unexpected extra attempt"),
            Some(Attempt::Reject(e)) => Err(e),
            Some(Attempt::Stream(items)) => Ok(stream::iter(items)
                .then(|i| async move {
                    match i {
                        Item::Delta(d) => Some(d),
                        Item::Wait(d) => {
                            tokio::time::sleep(d).await;
                            None
                        }
                        Item::Hang => std::future::pending().await,
                    }
                })
                .filter_map(|x| async move { x })
                .boxed()),
        }
    }
}

fn text(t: &str) -> Item {
    Item::Delta(Ok(ChatDelta::Text(t.into())))
}
fn done() -> Item {
    Item::Delta(Ok(ChatDelta::Done))
}
fn http(status: u16, retry_after: Option<u64>) -> LlmError {
    LlmError::Http {
        status,
        code: match status {
            429 => ErrorCode::RateLimited,
            401 => ErrorCode::InvalidKey,
            _ => ErrorCode::Server,
        },
        message: "x".into(),
        retry_after: retry_after.map(Duration::from_secs),
    }
}

async fn run(p: Arc<Scripted>, policy: StreamPolicy) -> Vec<Result<ChatDelta, LlmError>> {
    stream_with_policy(p, text_request("m"), policy, CancellationToken::new())
        .collect()
        .await
}

#[tokio::test(start_paused = true)]
async fn retries_once_on_429_after_default_delay() {
    let p = Scripted::new(vec![
        Attempt::Reject(http(429, None)),
        Attempt::Stream(vec![text("ok"), done()]),
    ]);
    let t0 = Instant::now();
    let items = run(p.clone(), StreamPolicy::default()).await;
    assert_eq!(p.calls(), 2);
    assert_eq!(
        items,
        vec![Ok(ChatDelta::Text("ok".into())), Ok(ChatDelta::Done)]
    );
    assert_eq!(t0.elapsed().as_secs(), 2);
}

#[tokio::test(start_paused = true)]
async fn retry_honours_retry_after() {
    let p = Scripted::new(vec![
        Attempt::Reject(http(503, Some(7))),
        Attempt::Stream(vec![text("ok"), done()]),
    ]);
    let t0 = Instant::now();
    run(p.clone(), StreamPolicy::default()).await;
    assert_eq!(p.calls(), 2);
    assert_eq!(t0.elapsed().as_secs(), 7);
}

#[tokio::test(start_paused = true)]
async fn only_one_retry() {
    let p = Scripted::new(vec![
        Attempt::Reject(http(429, None)),
        Attempt::Reject(http(429, Some(3))),
    ]);
    let items = run(p.clone(), StreamPolicy::default()).await;
    assert_eq!(p.calls(), 2);
    assert!(matches!(
        items.as_slice(),
        [Err(LlmError::Http { status: 429, .. })]
    ));
}

#[tokio::test(start_paused = true)]
async fn long_retry_after_is_reported_not_waited() {
    let p = Scripted::new(vec![Attempt::Reject(http(429, Some(3600)))]);
    let t0 = Instant::now();
    let items = run(p.clone(), StreamPolicy::default()).await;
    assert_eq!(p.calls(), 1);
    assert!(t0.elapsed() < Duration::from_secs(1));
    let u = items[0].as_ref().unwrap_err().to_user_error("Groq");
    assert!(u.message.contains("3600 s"), "{}", u.message);
}

#[tokio::test(start_paused = true)]
async fn in_stream_overload_before_text_is_retried() {
    let overloaded = LlmError::Stream {
        code: ErrorCode::Server,
        message: "Overloaded".into(),
    };
    let p = Scripted::new(vec![
        Attempt::Stream(vec![
            Item::Delta(Ok(ChatDelta::Usage {
                input_tokens: 1,
                output_tokens: 0,
            })),
            Item::Delta(Err(overloaded)),
        ]),
        Attempt::Stream(vec![text("ok"), done()]),
    ]);
    let items = run(p.clone(), StreamPolicy::default()).await;
    assert_eq!(p.calls(), 2);
    assert_eq!(items.last(), Some(&Ok(ChatDelta::Done)));
}

#[tokio::test(start_paused = true)]
async fn no_retry_after_text_started() {
    let p = Scripted::new(vec![Attempt::Stream(vec![
        text("Hel"),
        Item::Delta(Err(LlmError::Stream {
            code: ErrorCode::Server,
            message: "Overloaded".into(),
        })),
    ])]);
    let items = run(p.clone(), StreamPolicy::default()).await;
    assert_eq!(p.calls(), 1);
    assert_eq!(items[0], Ok(ChatDelta::Text("Hel".into())));
    assert!(matches!(items[1], Err(LlmError::Stream { .. })));
}

#[tokio::test(start_paused = true)]
async fn non_retryable_errors_are_not_retried() {
    let p = Scripted::new(vec![Attempt::Reject(http(401, None))]);
    let items = run(p.clone(), StreamPolicy::default()).await;
    assert_eq!(p.calls(), 1);
    assert_eq!(items[0].as_ref().unwrap_err().code(), ErrorCode::InvalidKey);
}

#[tokio::test(start_paused = true)]
async fn first_token_timeout_fast_and_smart() {
    for (tier, secs) in [(Tier::Fast, 30), (Tier::Smart, 60)] {
        let p = Scripted::new(vec![Attempt::Stream(vec![Item::Hang])]);
        let t0 = Instant::now();
        let items = run(p, StreamPolicy::for_tier(&TimeoutSettings::default(), tier)).await;
        assert_eq!(t0.elapsed().as_secs(), secs, "{tier:?}");
        assert!(matches!(items.as_slice(), [Err(LlmError::Timeout(_))]));
        assert_eq!(items[0].as_ref().unwrap_err().code(), ErrorCode::Timeout);
    }
}

#[tokio::test(start_paused = true)]
async fn first_token_deadline_counts_from_request_start() {
    // Usage arrives early, but no text: still the first-token deadline, not idle.
    let p = Scripted::new(vec![Attempt::Stream(vec![
        Item::Wait(Duration::from_secs(20)),
        Item::Delta(Ok(ChatDelta::Usage {
            input_tokens: 1,
            output_tokens: 0,
        })),
        Item::Hang,
    ])]);
    let t0 = Instant::now();
    let items = run(p, StreamPolicy::default()).await;
    assert_eq!(t0.elapsed().as_secs(), 30);
    assert!(matches!(items.last(), Some(Err(LlmError::Timeout(_)))));
}

#[tokio::test(start_paused = true)]
async fn idle_timeout_after_first_token() {
    let p = Scripted::new(vec![Attempt::Stream(vec![
        text("a"),
        Item::Wait(Duration::from_secs(29)),
        text("b"),
        Item::Hang,
    ])]);
    let t0 = Instant::now();
    let items = run(p, StreamPolicy::default()).await;
    assert_eq!(t0.elapsed().as_secs(), 29 + 30);
    assert_eq!(text_of(&items), "ab");
    match items.last() {
        Some(Err(LlmError::Timeout(m))) => assert!(m.contains("stopped"), "{m}"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn slow_headers_count_against_first_token() {
    struct SlowStart;
    #[async_trait::async_trait]
    impl LlmProvider for SlowStart {
        fn id(&self) -> ProviderId {
            ProviderId::new("slow")
        }
        async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError> {
            Ok(Vec::new())
        }
        async fn test(&self) -> Result<(), LlmError> {
            Ok(())
        }
        async fn stream(
            &self,
            _: ChatRequest,
            _: CancellationToken,
        ) -> Result<BoxStream<'static, Result<ChatDelta, LlmError>>, LlmError> {
            std::future::pending().await
        }
    }
    let t0 = Instant::now();
    let items: Vec<_> = stream_with_policy(
        Arc::new(SlowStart),
        text_request("m"),
        StreamPolicy::default(),
        CancellationToken::new(),
    )
    .collect()
    .await;
    assert_eq!(t0.elapsed().as_secs(), 30);
    assert!(matches!(items.as_slice(), [Err(LlmError::Timeout(_))]));
}

// ---------------------------------------------------------------------------------------
// Every user-facing category, end to end over HTTP (LLM-008)
// ---------------------------------------------------------------------------------------

fn fast_policy() -> StreamPolicy {
    StreamPolicy {
        first_token: Duration::from_millis(300),
        idle: Duration::from_millis(300),
        retry_delay: Duration::from_millis(10),
        ..StreamPolicy::default()
    }
}

async fn category_for(resp: ResponseTemplate) -> (ErrorCode, usize) {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(resp)
        .mount(&server)
        .await;
    let cfg = config(
        "openai_compat:t",
        ProviderKind::OpenaiCompat,
        &format!("{}/v1", server.uri()),
        false,
    );
    let p = provider_for(&cfg, None, client()).unwrap();
    let items: Vec<_> = stream_with_policy(
        p,
        text_request("m"),
        fast_policy(),
        CancellationToken::new(),
    )
    .collect()
    .await;
    let code = items
        .iter()
        .find_map(|i| i.as_ref().err())
        .map(LlmError::code)
        .unwrap_or_else(|| panic!("no error in {items:?}"));
    (code, server.received_requests().await.unwrap().len())
}

#[tokio::test]
async fn every_error_category_over_http() {
    let body = |m: &str| format!(r#"{{"error":{{"message":"{m}"}}}}"#);
    let cases = [
        (
            ResponseTemplate::new(401).set_body_string(body("bad key")),
            ErrorCode::InvalidKey,
            1,
        ),
        (
            ResponseTemplate::new(429).set_body_string(body("slow down")),
            ErrorCode::RateLimited,
            2,
        ),
        (
            ResponseTemplate::new(404).set_body_string(body("no such model")),
            ErrorCode::ModelNotFound,
            1,
        ),
        (
            sse(include_str!("fixtures/openai_content_filter.sse")),
            ErrorCode::ContentRefused,
            1,
        ),
        (
            ResponseTemplate::new(500).set_body_string(body("oops")),
            ErrorCode::Server,
            2,
        ),
        (
            ResponseTemplate::new(200).set_delay(Duration::from_secs(5)),
            ErrorCode::Timeout,
            1,
        ),
    ];
    for (resp, want, requests) in cases {
        let (got, n) = category_for(resp).await;
        assert_eq!(got, want);
        assert_eq!(n, requests, "{want:?} request count");
    }
}

#[tokio::test]
async fn network_category_for_refused_connection() {
    // Bind then drop a listener so the port is closed.
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let cfg = config(
        "openai_compat:t",
        ProviderKind::OpenaiCompat,
        &format!("http://127.0.0.1:{port}/v1"),
        false,
    );
    let p = provider_for(&cfg, None, client()).unwrap();
    // Windows retries a refused loopback connect for ~2 s, so allow more than that.
    let policy = StreamPolicy {
        first_token: Duration::from_secs(15),
        ..fast_policy()
    };
    let items: Vec<_> = stream_with_policy(p, text_request("m"), policy, CancellationToken::new())
        .collect()
        .await;
    let e = items[0].as_ref().unwrap_err();
    assert_eq!(e.code(), ErrorCode::Network);
    assert!(e
        .to_user_error("Ollama")
        .message
        .contains("Couldn't reach Ollama"));
}

#[tokio::test]
async fn retry_then_success_over_http() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "0"))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(sse(include_str!("fixtures/openai_text.sse")))
        .with_priority(2)
        .mount(&server)
        .await;
    let cfg = config(
        "openai_compat:t",
        ProviderKind::OpenaiCompat,
        &format!("{}/v1", server.uri()),
        false,
    );
    let p = provider_for(&cfg, None, client()).unwrap();
    let items: Vec<_> = stream_with_policy(
        p,
        text_request("m"),
        fast_policy(),
        CancellationToken::new(),
    )
    .collect()
    .await;
    assert_eq!(text_of(&items), "Hello, wörld");
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}
