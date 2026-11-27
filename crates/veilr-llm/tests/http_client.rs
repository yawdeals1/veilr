//! HTTP client tests (B2-01: SRS §5.4 proxy support, LLM-004 cancel before headers).

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use std::time::{Duration, Instant};

use common::*;
use tokio_util::sync::CancellationToken;
use veilr_contract::ProviderKind;
use veilr_llm::{build_client, provider_for, HttpOptions, LlmError, USER_AGENT};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn requests_go_through_the_configured_proxy() {
    // The mock server plays the proxy: a plain-HTTP request to an unreachable host must
    // arrive there in absolute form.
    let proxy = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string("via proxy"))
        .mount(&proxy)
        .await;
    let c = build_client(&HttpOptions {
        proxy: Some(proxy.uri()),
        ..HttpOptions::default()
    })
    .unwrap();
    let body = c
        .get("http://veilr-proxy-test.invalid/ping")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(body, "via proxy");
    let reqs = proxy.received_requests().await.unwrap();
    assert_eq!(reqs.len(), 1);
    assert_eq!(
        reqs[0].headers.get("user-agent").unwrap().to_str().unwrap(),
        USER_AGENT
    );
}

#[tokio::test]
async fn cancel_before_response_headers() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(10)))
        .mount(&server)
        .await;
    let cfg = config(
        "openai_compat:slow",
        ProviderKind::OpenaiCompat,
        &format!("{}/v1", server.uri()),
        false,
    );
    let p = provider_for(&cfg, None, client()).unwrap();
    let cancel = CancellationToken::new();
    let c2 = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        c2.cancel();
    });
    let start = Instant::now();
    let r = p.stream(text_request("m"), cancel).await;
    assert!(matches!(r, Err(LlmError::Cancelled)));
    assert!(start.elapsed() < Duration::from_millis(500));
}
