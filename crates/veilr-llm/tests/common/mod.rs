//! Shared helpers for adapter contract tests. Fixtures in `tests/fixtures/` are written
//! from each provider's documented stream format; no live keys are used (fake keys like
//! `sk-test-000` only).

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, missing_docs)]

use futures_util::StreamExt;
use tokio_util::sync::CancellationToken;
use veilr_contract::{ProviderConfig, ProviderKind};
use veilr_llm::{
    build_client, ChatDelta, ChatMessage, ChatRequest, ContentPart, HttpOptions, LlmError,
    LlmProvider,
};
use wiremock::ResponseTemplate;

/// A config pointing at the mock server.
pub fn config(id: &str, kind: ProviderKind, base: &str, requires_key: bool) -> ProviderConfig {
    ProviderConfig {
        id: id.into(),
        kind,
        name: "Test".into(),
        base_url: Some(base.into()),
        requires_key,
        allow_insecure_http: false,
    }
}

/// Client with no proxy, so a developer's `HTTPS_PROXY` can't break the tests.
pub fn client() -> reqwest::Client {
    build_client(&HttpOptions::default()).unwrap()
}

/// SSE response with the given body.
pub fn sse(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "text/event-stream")
        .set_body_string(body)
}

/// A text request.
pub fn text_request(model: &str) -> ChatRequest {
    ChatRequest {
        model: model.into(),
        system: "Be brief.".into(),
        messages: vec![ChatMessage::user("Say hello")],
        max_output_tokens: 32,
        temperature: Some(0.2),
        conversation_id: None,
    }
}

/// A request with a 3-byte "image" (base64 `AQID`).
pub fn image_request(model: &str) -> ChatRequest {
    ChatRequest {
        messages: vec![ChatMessage::user("What is on screen?")
            .with_part(ContentPart::image("image/png", vec![1u8, 2, 3]))],
        ..text_request(model)
    }
}

/// Runs a request to completion.
pub async fn collect(
    p: &dyn LlmProvider,
    req: ChatRequest,
) -> Result<Vec<Result<ChatDelta, LlmError>>, LlmError> {
    let s = p.stream(req, CancellationToken::new()).await?;
    Ok(s.collect().await)
}

/// Joined text of all `Text` deltas.
pub fn text_of(items: &[Result<ChatDelta, LlmError>]) -> String {
    items
        .iter()
        .filter_map(|d| match d {
            Ok(ChatDelta::Text(t)) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}
