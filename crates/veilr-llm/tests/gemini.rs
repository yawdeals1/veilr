//! Contract tests for the Gemini adapter (B2-05: LLM-001).

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use common::*;
use veilr_contract::{ErrorCode, ProviderKind};
use veilr_llm::gemini::KEY_HEADER;
use veilr_llm::{ApiKey, ChatDelta, GeminiProvider, LlmError, LlmProvider};
use wiremock::matchers::{body_partial_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn provider(server: &MockServer) -> GeminiProvider {
    let cfg = config(
        "gemini",
        ProviderKind::Gemini,
        &format!("{}/v1beta", server.uri()),
        true,
    );
    GeminiProvider::new(&cfg, ApiKey::new("AIza-test-000"), client()).unwrap()
}

#[tokio::test]
async fn streams_text_and_usage() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-test:streamGenerateContent"))
        .and(query_param("alt", "sse"))
        .and(header(KEY_HEADER, "AIza-test-000"))
        .and(body_partial_json(serde_json::json!({
            "systemInstruction": {"parts": [{"text": "Be brief."}]},
            "contents": [{"role": "user", "parts": [{"text": "Say hello"}]}],
            "generationConfig": {"maxOutputTokens": 32, "temperature": 0.2}
        })))
        .respond_with(sse(include_str!("fixtures/gemini_text.sse")))
        .expect(1)
        .mount(&server)
        .await;
    let items = collect(&provider(&server), text_request("gemini-test"))
        .await
        .unwrap();
    assert_eq!(text_of(&items), "Hello from Gemini");
    assert_eq!(
        items[items.len() - 2..],
        [
            Ok(ChatDelta::Usage {
                input_tokens: 9,
                output_tokens: 6
            }),
            Ok(ChatDelta::Done)
        ]
    );
    // The key is never put in the URL.
    let reqs = server.received_requests().await.unwrap();
    assert!(!reqs[0].url.as_str().contains("AIza"));
}

#[tokio::test]
async fn image_is_sent_inline() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-test:streamGenerateContent"))
        .and(body_partial_json(serde_json::json!({
            "contents": [{"role": "user", "parts": [
                {"text": "What is on screen?"},
                {"inlineData": {"mimeType": "image/png", "data": "AQID"}}
            ]}]
        })))
        .respond_with(sse(include_str!("fixtures/gemini_text.sse")))
        .expect(1)
        .mount(&server)
        .await;
    let items = collect(&provider(&server), image_request("models/gemini-test"))
        .await
        .unwrap();
    assert_eq!(items.last(), Some(&Ok(ChatDelta::Done)));
}

#[tokio::test]
async fn http_errors_map_to_categories() {
    for (status, body, code) in [
        (
            400,
            r#"[{"error":{"code":400,"message":"API key not valid. Please pass a valid API key.","status":"INVALID_ARGUMENT","details":[{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"API_KEY_INVALID"}]}}]"#,
            ErrorCode::InvalidKey,
        ),
        (
            404,
            r#"{"error":{"code":404,"message":"models/nope is not found for API version v1beta","status":"NOT_FOUND"}}"#,
            ErrorCode::ModelNotFound,
        ),
        (
            429,
            r#"{"error":{"code":429,"message":"Resource has been exhausted","status":"RESOURCE_EXHAUSTED"}}"#,
            ErrorCode::RateLimited,
        ),
        (
            500,
            r#"{"error":{"code":500,"message":"Internal error","status":"INTERNAL"}}"#,
            ErrorCode::Server,
        ),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(status).set_body_string(body))
            .mount(&server)
            .await;
        let err = collect(&provider(&server), text_request("gemini-test"))
            .await
            .unwrap_err();
        assert_eq!(err.code(), code, "{status}");
    }
}

#[tokio::test]
async fn blocked_prompt_and_blocked_answer_are_refusals() {
    for fixture in [
        include_str!("fixtures/gemini_blocked.sse"),
        include_str!("fixtures/gemini_finish_safety.sse"),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(sse(fixture))
            .mount(&server)
            .await;
        let items = collect(&provider(&server), text_request("gemini-test"))
            .await
            .unwrap();
        assert!(matches!(items.last(), Some(Err(LlmError::Refused(_)))));
    }
}

#[tokio::test]
async fn bad_model_id_is_rejected_before_sending() {
    let server = MockServer::start().await;
    let err = collect(&provider(&server), text_request("../x?key=y"))
        .await
        .unwrap_err();
    assert!(matches!(err, LlmError::Config(_)));
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn list_models_follows_pages_and_skips_non_chat() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1beta/models"))
        .and(query_param("pageToken", "p2"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"{"models":[{"name":"models/gemma-test","displayName":"Gemma","inputTokenLimit":8192,"supportedGenerationMethods":["generateContent"]}]}"#,
        ))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1beta/models"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"{"models":[{"name":"models/gemini-test","displayName":"Gemini Test","inputTokenLimit":1048576,"supportedGenerationMethods":["generateContent","countTokens"]},{"name":"models/embedding-test","supportedGenerationMethods":["embedContent"]}],"nextPageToken":"p2"}"#,
        ))
        .with_priority(2)
        .mount(&server)
        .await;
    let p = provider(&server);
    let models = p.list_models().await.unwrap();
    let ids: Vec<_> = models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["gemini-test", "gemma-test"]);
    assert!(models[0].vision);
    assert!(!models[1].vision);
    assert_eq!(models[0].context_tokens, Some(1_048_576));
}
