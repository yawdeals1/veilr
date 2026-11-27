//! Contract tests for the OpenAI-compatible adapter (B2-03: LLM-001, MNT-001, SEC-007).

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use common::*;
use veilr_contract::{ErrorCode, ProviderKind};
use veilr_llm::openai_compat::{OpenAiCompatConfig, OpenAiCompatProvider};
use veilr_llm::{provider_for, ApiKey, ChatDelta, LlmError, USER_AGENT};
use wiremock::matchers::{body_partial_json, header, header_exists, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn provider(server: &MockServer, id: &str, key: Option<&str>) -> OpenAiCompatProvider {
    let cfg = config(
        id,
        ProviderKind::OpenaiCompat,
        &format!("{}/v1", server.uri()),
        key.is_some(),
    );
    OpenAiCompatProvider::new(
        OpenAiCompatConfig::from_provider_config(&cfg, key.map(ApiKey::new)).unwrap(),
        client(),
    )
}

#[tokio::test]
async fn streams_text_and_usage() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(header("authorization", "Bearer sk-test-000"))
        .and(header("user-agent", USER_AGENT))
        .and(body_partial_json(serde_json::json!({
            "model": "gpt-test",
            "stream": true,
            "messages": [
                {"role": "system", "content": "Be brief."},
                {"role": "user", "content": "Say hello"}
            ]
        })))
        .respond_with(sse(include_str!("fixtures/openai_text.sse")))
        .expect(1)
        .mount(&server)
        .await;

    let p = provider(&server, "openai_compat:custom", Some("sk-test-000"));
    let items = collect(&p, text_request("gpt-test")).await.unwrap();
    assert_eq!(text_of(&items), "Hello, wörld");
    assert_eq!(
        items[items.len() - 2..],
        [
            Ok(ChatDelta::Usage {
                input_tokens: 12,
                output_tokens: 3
            }),
            Ok(ChatDelta::Done)
        ]
    );
}

#[tokio::test]
async fn image_is_sent_as_data_url() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_partial_json(serde_json::json!({
            "messages": [{}, {"role": "user", "content": [
                {"type": "text", "text": "What is on screen?"},
                {"type": "image_url", "image_url": {"url": "data:image/png;base64,AQID"}}
            ]}]
        })))
        .respond_with(sse(include_str!("fixtures/openai_text.sse")))
        .expect(1)
        .mount(&server)
        .await;
    let p = provider(&server, "openai_compat:custom", Some("sk-test-000"));
    let items = collect(&p, image_request("gpt-test")).await.unwrap();
    assert_eq!(items.last(), Some(&Ok(ChatDelta::Done)));
}

#[tokio::test]
async fn keyless_local_provider_sends_no_auth_header() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(include_str!("fixtures/openai_text.sse")))
        .expect(1)
        .mount(&server)
        .await;
    let p = provider(&server, "openai_compat:ollama", None);
    collect(&p, text_request("llama-test")).await.unwrap();
    let reqs: Vec<Request> = server.received_requests().await.unwrap();
    assert!(reqs[0].headers.get("authorization").is_none());
    // Ollama preset uses max_tokens.
    let body: serde_json::Value = serde_json::from_slice(&reqs[0].body).unwrap();
    assert_eq!(body["max_tokens"], 32);
}

#[tokio::test]
async fn http_errors_map_to_categories() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(401).set_body_string(
            r#"{"error":{"message":"Incorrect API key provided: sk-test-000000000000.","type":"invalid_request_error","code":"invalid_api_key"}}"#,
        ))
        .mount(&server)
        .await;
    let p = provider(&server, "openai_compat:custom", Some("sk-test-000"));
    let err = collect(&p, text_request("gpt-test")).await.unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidKey);
    assert!(!err.to_string().contains("sk-test-000000000000"), "{err}");

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "3")
                .set_body_string(r#"{"error":{"message":"Rate limit reached","type":"requests"}}"#),
        )
        .mount(&server)
        .await;
    let p = provider(&server, "openai_compat:custom", Some("sk-test-000"));
    match collect(&p, text_request("gpt-test")).await.unwrap_err() {
        LlmError::Http {
            status: 429,
            code: ErrorCode::RateLimited,
            retry_after: Some(d),
            ..
        } => assert_eq!(d.as_secs(), 3),
        other => panic!("unexpected {other:?}"),
    }

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(404).set_body_string(
            r#"{"error":{"message":"The model `nope` does not exist","code":"model_not_found"}}"#,
        ))
        .mount(&server)
        .await;
    let p = provider(&server, "openai_compat:custom", Some("sk-test-000"));
    let err = collect(&p, text_request("nope")).await.unwrap_err();
    assert_eq!(err.code(), ErrorCode::ModelNotFound);

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(503).set_body_string("upstream down"))
        .mount(&server)
        .await;
    let p = provider(&server, "openai_compat:custom", Some("sk-test-000"));
    let err = collect(&p, text_request("gpt-test")).await.unwrap_err();
    assert_eq!(err.code(), ErrorCode::Server);
}

#[tokio::test]
async fn error_inside_stream_ends_it() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(sse(include_str!("fixtures/openai_stream_error.sse")))
        .mount(&server)
        .await;
    let p = provider(&server, "openai_compat:custom", Some("sk-test-000"));
    let items = collect(&p, text_request("gpt-test")).await.unwrap();
    assert_eq!(text_of(&items), "Par");
    assert!(matches!(
        items.last(),
        Some(Err(LlmError::Stream {
            code: ErrorCode::Server,
            ..
        }))
    ));
}

#[tokio::test]
async fn content_filter_is_a_refusal() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(sse(include_str!("fixtures/openai_content_filter.sse")))
        .mount(&server)
        .await;
    let p = provider(&server, "openai_compat:custom", Some("sk-test-000"));
    let items = collect(&p, text_request("gpt-test")).await.unwrap();
    assert!(matches!(items.last(), Some(Err(LlmError::Refused(_)))));
}

#[tokio::test]
async fn list_models_and_test() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(header_exists("authorization"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"{"object":"list","data":[{"id":"gpt-a","object":"model"},{"id":"or-b","name":"B","context_length":128000}]}"#,
        ))
        .mount(&server)
        .await;
    let p = provider(&server, "openai_compat:custom", Some("sk-test-000"));
    let models = veilr_llm::LlmProvider::list_models(&p).await.unwrap();
    assert_eq!(models.len(), 2);
    assert_eq!(models[1].context_tokens, Some(128_000));
    veilr_llm::LlmProvider::test(&p).await.unwrap();
}

#[tokio::test]
async fn new_compat_provider_is_config_only() {
    // A provider Veilr has never heard of: just an id and a base URL.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v2/chat/completions"))
        .respond_with(sse(include_str!("fixtures/openai_text.sse")))
        .expect(1)
        .mount(&server)
        .await;
    let cfg = config(
        "openai_compat:brand-new",
        ProviderKind::OpenaiCompat,
        &format!("{}/api/v2/", server.uri()),
        false,
    );
    let p = provider_for(&cfg, None, client()).unwrap();
    let items = collect(p.as_ref(), text_request("m")).await.unwrap();
    assert_eq!(text_of(&items), "Hello, wörld");
}

#[tokio::test]
async fn non_local_http_is_refused_without_confirmation() {
    let mut cfg = config(
        "openai_compat:lan",
        ProviderKind::OpenaiCompat,
        "http://10.0.0.5:11434/v1",
        false,
    );
    assert!(matches!(
        provider_for(&cfg, None, client()),
        Err(LlmError::InsecureUrl(_))
    ));
    cfg.allow_insecure_http = true;
    assert!(provider_for(&cfg, None, client()).is_ok());
}
