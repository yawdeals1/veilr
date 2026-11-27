//! Contract tests for the Anthropic adapter (B2-04: LLM-001).

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use common::*;
use veilr_contract::{ErrorCode, ProviderKind};
use veilr_llm::anthropic::{API_VERSION, KEY_HEADER, VERSION_HEADER};
use veilr_llm::{AnthropicProvider, ApiKey, ChatDelta, LlmError, LlmProvider};
use wiremock::matchers::{body_partial_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn provider(server: &MockServer) -> AnthropicProvider {
    let cfg = config("anthropic", ProviderKind::Anthropic, &server.uri(), true);
    AnthropicProvider::new(&cfg, ApiKey::new("sk-ant-test-000"), client()).unwrap()
}

#[tokio::test]
async fn streams_text_and_usage() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(header(KEY_HEADER, "sk-ant-test-000"))
        .and(header(VERSION_HEADER, API_VERSION))
        .and(body_partial_json(serde_json::json!({
            "model": "claude-test",
            "max_tokens": 32,
            "system": "Be brief.",
            "stream": true,
            "messages": [{"role": "user", "content": [{"type": "text", "text": "Say hello"}]}]
        })))
        .respond_with(sse(include_str!("fixtures/anthropic_text.sse")))
        .expect(1)
        .mount(&server)
        .await;
    let items = collect(&provider(&server), text_request("claude-test"))
        .await
        .unwrap();
    assert_eq!(text_of(&items), "Hello there");
    assert_eq!(
        items[items.len() - 2..],
        [
            Ok(ChatDelta::Usage {
                input_tokens: 25,
                output_tokens: 15
            }),
            Ok(ChatDelta::Done)
        ]
    );
    // No Authorization header: the key only goes in x-api-key.
    let reqs = server.received_requests().await.unwrap();
    assert!(reqs[0].headers.get("authorization").is_none());
}

#[tokio::test]
async fn image_is_sent_as_base64_block() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(body_partial_json(serde_json::json!({
            "messages": [{"role": "user", "content": [
                {"type": "text", "text": "What is on screen?"},
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AQID"}}
            ]}]
        })))
        .respond_with(sse(include_str!("fixtures/anthropic_text.sse")))
        .expect(1)
        .mount(&server)
        .await;
    let items = collect(&provider(&server), image_request("claude-test"))
        .await
        .unwrap();
    assert_eq!(items.last(), Some(&Ok(ChatDelta::Done)));
}

#[tokio::test]
async fn http_errors_map_to_categories() {
    for (status, ty, code) in [
        (401, "authentication_error", ErrorCode::InvalidKey),
        (404, "not_found_error", ErrorCode::ModelNotFound),
        (429, "rate_limit_error", ErrorCode::RateLimited),
        (529, "overloaded_error", ErrorCode::Server),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(status).set_body_string(format!(
                r#"{{"type":"error","error":{{"type":"{ty}","message":"nope"}},"request_id":"req_1"}}"#
            )))
            .mount(&server)
            .await;
        let err = collect(&provider(&server), text_request("claude-test"))
            .await
            .unwrap_err();
        assert_eq!(err.code(), code, "{status}");
        assert!(err.to_string().contains("nope"));
    }
}

#[tokio::test]
async fn error_event_ends_stream() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(sse(include_str!("fixtures/anthropic_stream_error.sse")))
        .mount(&server)
        .await;
    let items = collect(&provider(&server), text_request("claude-test"))
        .await
        .unwrap();
    assert_eq!(text_of(&items), "Hi");
    assert_eq!(
        items.last(),
        Some(&Err(LlmError::Stream {
            code: ErrorCode::Server,
            message: "Overloaded".into()
        }))
    );
}

#[tokio::test]
async fn refusal_stop_reason() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(sse(include_str!("fixtures/anthropic_refusal.sse")))
        .mount(&server)
        .await;
    let items = collect(&provider(&server), text_request("claude-test"))
        .await
        .unwrap();
    let last = items.last().unwrap().as_ref().unwrap_err();
    assert_eq!(last.code(), ErrorCode::ContentRefused);
}

#[tokio::test]
async fn list_models() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(query_param("limit", "1000"))
        .and(header(VERSION_HEADER, API_VERSION))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"{"data":[{"type":"model","id":"claude-test","display_name":"Claude Test","created_at":"2026-01-01T00:00:00Z","max_input_tokens":200000}],"has_more":false,"first_id":"claude-test","last_id":"claude-test"}"#,
        ))
        .mount(&server)
        .await;
    let p = provider(&server);
    let models = p.list_models().await.unwrap();
    assert_eq!(models[0].id, "claude-test");
    assert_eq!(models[0].name.as_deref(), Some("Claude Test"));
    assert_eq!(models[0].context_tokens, Some(200_000));
    assert!(models[0].vision);
    p.test().await.unwrap();
}
