//! `LlmProviderService` (B2-09: LLM-011, F-PR-03, F-PR-04).

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use std::sync::Arc;

use common::*;
use veilr_contract::mock::MockSettingsService;
use veilr_contract::{
    ErrorCode, ProviderConfig, ProviderKind, ProviderService, SecretsService, Settings,
    SettingsService, TierConfig,
};
use veilr_llm::LlmProviderService;
use veilr_store::KeyringSecretsService;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "sk-test-000";

async fn service(providers: Vec<ProviderConfig>) -> (LlmProviderService, Arc<MockSettingsService>) {
    let settings = Arc::new(MockSettingsService::new(Settings {
        providers,
        ..Settings::default()
    }));
    let secrets = Arc::new(KeyringSecretsService::in_memory());
    secrets.set("keyed", KEY).await.unwrap();
    secrets.set("azure", KEY).await.unwrap();
    let svc = LlmProviderService::with_client(settings.clone(), secrets, client());
    (svc, settings)
}

fn compat(id: &str, base: &str, requires_key: bool) -> ProviderConfig {
    config(id, ProviderKind::OpenaiCompat, base, requires_key)
}

#[tokio::test]
async fn list_reports_key_presence_never_the_key() {
    let (svc, _) = service(vec![
        compat("keyed", "https://a.example/v1", true),
        compat("openai_compat:ollama", "http://localhost:11434/v1", false),
    ])
    .await;
    let list = svc.list().await.unwrap();
    assert_eq!(list.len(), 2);
    assert!(list[0].has_key);
    assert!(!list[1].has_key);
    assert!(!serde_json::to_string(&list).unwrap().contains(KEY));
}

#[tokio::test]
async fn save_validates_and_upserts() {
    let (svc, settings) = service(vec![]).await;
    // SEC-007: non-local plain HTTP needs confirmation.
    let mut lan = compat("openai_compat:lan", "http://192.168.1.9:1234/v1", false);
    let e = svc.save(lan.clone()).await.unwrap_err();
    assert_eq!(e.code, ErrorCode::NotConfigured);
    assert!(e.message.contains("plain HTTP"), "{}", e.message);
    lan.allow_insecure_http = true;
    svc.save(lan.clone()).await.unwrap();
    // Custom compat provider without a base URL.
    let mut nobase = compat("openai_compat:mine", "", false);
    nobase.base_url = None;
    assert!(svc.save(nobase).await.is_err());
    // A preset needs no base URL.
    let mut groq = compat("openai_compat:groq", "", true);
    groq.base_url = None;
    svc.save(groq).await.unwrap();
    // Update in place.
    lan.name = "Renamed".into();
    svc.save(lan).await.unwrap();
    let stored = settings.get().await.providers;
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[0].name, "Renamed");
    assert_eq!(
        stored[1].base_url.as_deref(),
        Some("https://api.groq.com/openai/v1")
    );
}

#[tokio::test]
async fn save_works_with_the_real_settings_store() {
    // The SQLite settings service validates too (base URL required for compat providers).
    let dir = tempfile::tempdir().unwrap();
    let store = veilr_store::Store::open(dir.path(), Arc::new(veilr_contract::mock::NullEventSink))
        .unwrap();
    let settings = Arc::new(
        veilr_store::SqliteSettingsService::load(store.writer().clone())
            .await
            .unwrap(),
    );
    let svc = LlmProviderService::with_client(
        settings.clone(),
        Arc::new(KeyringSecretsService::in_memory()),
        client(),
    );
    let mut ollama = compat("openai_compat:ollama", "", false);
    ollama.base_url = None;
    svc.save(ollama).await.unwrap();
    assert_eq!(
        settings.get().await.providers[0].base_url.as_deref(),
        Some("http://localhost:11434/v1")
    );
    store
        .writer()
        .shutdown(std::time::Duration::from_secs(5))
        .unwrap();
}

#[tokio::test]
async fn test_connection_success_with_latency() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(header("authorization", format!("Bearer {KEY}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"data":[{"id":"m1"}]}"#))
        .mount(&server)
        .await;
    let (svc, _) = service(vec![compat("keyed", &format!("{}/v1", server.uri()), true)]).await;
    let r = svc.test("keyed").await.unwrap();
    assert!(r.ok, "{r:?}");
    assert!(r.latency_ms.is_some());
    assert!(r.error.is_none());
}

#[tokio::test]
async fn test_connection_reports_mapped_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(401).set_body_string(r#"{"error":{"message":"bad key"}}"#),
        )
        .mount(&server)
        .await;
    let (svc, _) = service(vec![compat("keyed", &format!("{}/v1", server.uri()), true)]).await;
    let r = svc.test("keyed").await.unwrap();
    assert!(!r.ok);
    assert!(r.latency_ms.is_some());
    let e = r.error.unwrap();
    assert_eq!(e.code, ErrorCode::InvalidKey);
    assert!(e.message.contains("Test"), "{}", e.message); // provider display name
}

#[tokio::test]
async fn test_connection_without_key_or_provider() {
    let (svc, _) = service(vec![compat("nokey", "https://a.example/v1", true)]).await;
    let r = svc.test("nokey").await.unwrap();
    assert_eq!(r.error.unwrap().code, ErrorCode::NotConfigured);
    let r = svc.test("missing").await.unwrap();
    assert!(!r.ok);
    assert_eq!(r.error.unwrap().code, ErrorCode::NotConfigured);
}

#[tokio::test]
async fn azure_test_probes_with_the_tier_deployment() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/openai/deployments/my-dep/chat/completions"))
        .respond_with(sse(include_str!("fixtures/azure_text.sse")))
        .expect(1)
        .mount(&server)
        .await;
    let azure = config("azure", ProviderKind::Azure, &server.uri(), true);
    let (svc, settings) = service(vec![azure]).await;

    // No model configured yet: clear guidance, no request.
    let r = svc.test("azure").await.unwrap();
    assert!(r.error.unwrap().message.contains("deployment name"));

    let mut s = settings.get().await;
    s.tiers.fast = TierConfig {
        provider: Some("azure".into()),
        model: "my-dep".into(),
        ..TierConfig::default()
    };
    settings.set(s).await.unwrap();
    let r = svc.test("azure").await.unwrap();
    assert!(r.ok, "{r:?}");
    // Model listing is unsupported: empty list means manual entry.
    assert!(svc.models("azure", false).await.unwrap().is_empty());
}

#[tokio::test]
async fn models_are_cached_until_refresh() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"data":[{"id":"m1"}]}"#))
        .mount(&server)
        .await;
    let (svc, _) = service(vec![compat("keyed", &format!("{}/v1", server.uri()), true)]).await;
    assert_eq!(svc.models("keyed", false).await.unwrap()[0].id, "m1");
    svc.models("keyed", false).await.unwrap();
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    svc.models("keyed", true).await.unwrap();
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn model_list_errors_are_user_errors() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let (svc, _) = service(vec![compat("keyed", &format!("{}/v1", server.uri()), true)]).await;
    let e = svc.models("keyed", false).await.unwrap_err();
    assert_eq!(e.code, ErrorCode::Server);
}
