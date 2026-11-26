//! Contract tests for the Azure AI Foundry adapter (B2-06: LLM-001).

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use common::*;
use veilr_contract::{ErrorCode, ProviderKind};
use veilr_llm::azure::{API_VERSION, KEY_HEADER};
use veilr_llm::{provider_for, ApiKey, ChatDelta, LlmError, LlmProvider};
use wiremock::matchers::{body_partial_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn azure(base: &str) -> std::sync::Arc<dyn LlmProvider> {
    let cfg = config("azure", ProviderKind::Azure, base, true);
    provider_for(&cfg, Some(ApiKey::new("az-test-000")), client()).unwrap()
}

#[tokio::test]
async fn deployment_url_streams_text_and_usage() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/openai/deployments/my-gpt/chat/completions"))
        .and(query_param("api-version", API_VERSION))
        .and(header(KEY_HEADER, "az-test-000"))
        .and(body_partial_json(serde_json::json!({
            "stream": true,
            "max_completion_tokens": 32,
            "stream_options": {"include_usage": true}
        })))
        .respond_with(sse(include_str!("fixtures/azure_text.sse")))
        .expect(1)
        .mount(&server)
        .await;
    let p = azure(&server.uri());
    assert!(!p.lists_models());
    let items = collect(p.as_ref(), text_request("my-gpt")).await.unwrap();
    assert_eq!(text_of(&items), "Hi from Azure");
    assert_eq!(
        items[items.len() - 2..],
        [
            Ok(ChatDelta::Usage {
                input_tokens: 11,
                output_tokens: 3
            }),
            Ok(ChatDelta::Done)
        ]
    );
    let reqs = server.received_requests().await.unwrap();
    assert!(reqs[0].headers.get("authorization").is_none());
}

#[tokio::test]
async fn v1_endpoint_uses_model_in_body_and_lists_models() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/openai/v1/chat/completions"))
        .and(header(KEY_HEADER, "az-test-000"))
        .and(body_partial_json(serde_json::json!({"model": "my-gpt"})))
        .respond_with(sse(include_str!("fixtures/azure_text.sse")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/openai/v1/models"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(r#"{"object":"list","data":[{"id":"my-gpt","object":"model"}]}"#),
        )
        .mount(&server)
        .await;
    let p = azure(&format!("{}/openai/v1", server.uri()));
    assert!(p.lists_models());
    let items = collect(p.as_ref(), image_request("my-gpt")).await.unwrap();
    assert_eq!(text_of(&items), "Hi from Azure");
    assert_eq!(p.list_models().await.unwrap()[0].id, "my-gpt");
}

#[tokio::test]
async fn errors_and_content_filter() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/openai/deployments/missing/chat/completions"))
        .respond_with(ResponseTemplate::new(404).set_body_string(
            r#"{"error":{"code":"DeploymentNotFound","message":"The API deployment for this resource does not exist."}}"#,
        ))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/openai/deployments/badkey/chat/completions"))
        .respond_with(ResponseTemplate::new(401).set_body_string(
            r#"{"error":{"code":"401","message":"Access denied due to invalid subscription key or wrong API endpoint."}}"#,
        ))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/openai/deployments/filtered/chat/completions"))
        .respond_with(sse(include_str!("fixtures/azure_content_filter.sse")))
        .mount(&server)
        .await;
    let p = azure(&server.uri());
    let e = collect(p.as_ref(), text_request("missing"))
        .await
        .unwrap_err();
    assert_eq!(e.code(), ErrorCode::ModelNotFound);
    let e = collect(p.as_ref(), text_request("badkey"))
        .await
        .unwrap_err();
    assert_eq!(e.code(), ErrorCode::InvalidKey);
    let items = collect(p.as_ref(), text_request("filtered")).await.unwrap();
    assert_eq!(text_of(&items), "Sure");
    assert!(matches!(items.last(), Some(Err(LlmError::Refused(_)))));
}

#[tokio::test]
async fn bad_deployment_name_is_rejected_before_sending() {
    let server = MockServer::start().await;
    let p = azure(&server.uri());
    let e = collect(p.as_ref(), text_request("../x?api-key=y"))
        .await
        .unwrap_err();
    assert!(matches!(e, LlmError::Config(_)));
    assert!(server.received_requests().await.unwrap().is_empty());
}
