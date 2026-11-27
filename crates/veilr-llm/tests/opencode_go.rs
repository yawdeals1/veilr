//! Contract tests for OpenCode Go (B3-01..B3-05: OCG-001 to OCG-012, F-PR-08).
//!
//! The JSON fixtures follow the shapes documented at opencode.ai/docs/go (November 2026);
//! they were not recorded from a live key yet (SRS-B6). Fake keys only.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use std::sync::Arc;

use common::*;
use futures_util::StreamExt;
use tokio_util::sync::CancellationToken;
use veilr_contract::mock::{MockSettingsService, RecordingEventSink};
use veilr_contract::{
    CoreEvent, ErrorCode, ProviderConfig, ProviderKind, ProviderService, SecretsService, Settings,
    SettingsService, Tier, TierConfig, Tiers,
};
use veilr_llm::opencode_go::{self, launch_session_id, SESSION_HEADER};
use veilr_llm::{
    ApiKey, ChatDelta, ChatRequest, LlmError, LlmProvider, LlmProviderService, OpencodeGoProvider,
    UsagePoll, USER_AGENT,
};
use veilr_store::KeyringSecretsService;
use wiremock::matchers::{body_partial_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "go-test-000";
const BACKUP_KEY: &str = "sk-test-000";

fn go_cfg(server: &MockServer) -> ProviderConfig {
    ProviderConfig {
        name: "OpenCode Go".into(),
        ..config("opencode_go", ProviderKind::OpencodeGo, &server.uri(), true)
    }
}

fn backup_cfg(server: &MockServer) -> ProviderConfig {
    ProviderConfig {
        name: "Backup".into(),
        ..config(
            "openai_compat:backup",
            ProviderKind::OpenaiCompat,
            &format!("{}/v1", server.uri()),
            true,
        )
    }
}

fn tier(provider: &str, model: &str) -> TierConfig {
    TierConfig {
        provider: Some(provider.into()),
        model: model.into(),
        ..TierConfig::default()
    }
}

async fn service(
    providers: Vec<ProviderConfig>,
    tiers: Tiers,
) -> (
    LlmProviderService,
    Arc<MockSettingsService>,
    Arc<RecordingEventSink>,
) {
    let settings = Arc::new(MockSettingsService::new(Settings {
        providers,
        tiers,
        ..Settings::default()
    }));
    let secrets = Arc::new(KeyringSecretsService::in_memory());
    secrets.set("opencode_go", KEY).await.unwrap();
    secrets
        .set("openai_compat:backup", BACKUP_KEY)
        .await
        .unwrap();
    let sink = RecordingEventSink::new();
    let svc = LlmProviderService::with_client(settings.clone(), secrets, client())
        .with_event_sink(sink.clone());
    (svc, settings, sink)
}

fn json_fixture(name: &str) -> serde_json::Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// One-chunk OpenAI-style SSE answer.
fn sse_answer(text: &str) -> ResponseTemplate {
    let chunk = serde_json::json!({
        "id": "gen-1", "object": "chat.completion.chunk", "created": 1, "model": "m",
        "choices": [{"index": 0, "delta": {"content": text}, "finish_reason": "stop"}]
    });
    sse(&format!("data: {chunk}\n\ndata: [DONE]\n\n"))
}

async fn mount_go(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/openai/v1/chat/completions"))
        .respond_with(sse(include_str!("fixtures/opencode_go_text.sse")))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json_fixture("opencode_go_models.json")),
        )
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/usage"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json_fixture("opencode_go_usage.json")),
        )
        .mount(server)
        .await;
}

// ---------------------------------------------------------------------------------------
// B3-01: adapter, URLs and headers (OCG-001, 002, 004, 005, 012)
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn every_request_has_go_url_and_headers() {
    let server = MockServer::start().await;
    mount_go(&server).await;
    let p = OpencodeGoProvider::new(&go_cfg(&server), ApiKey::new(KEY), client()).unwrap();

    let in_thread = ChatRequest {
        conversation_id: opencode_go::conversation_id(None, Some(veilr_contract::SessionId::new())),
        ..text_request("go-test-model")
    };
    let session = in_thread.conversation_id.clone().unwrap();
    let items = collect(&p, in_thread).await.unwrap();
    assert_eq!(text_of(&items), "Hi from Go");
    assert_eq!(items.last(), Some(&Ok(ChatDelta::Done)));
    collect(&p, text_request("go-test-model")).await.unwrap();
    p.list_models().await.unwrap();
    p.usage().await.unwrap();
    p.test().await.unwrap();

    let reqs = server.received_requests().await.unwrap();
    assert_eq!(reqs.len(), 5);
    let paths: Vec<_> = reqs.iter().map(|r| r.url.path().to_owned()).collect();
    assert_eq!(
        paths,
        [
            "/openai/v1/chat/completions",
            "/openai/v1/chat/completions",
            "/v1/models",
            "/v1/usage",
            "/v1/usage"
        ]
    );
    let h = |r: &wiremock::Request, name: &str| {
        r.headers
            .get(name)
            .map(|v| v.to_str().unwrap().to_owned())
            .unwrap_or_else(|| panic!("{} has no {name}", r.url))
    };
    for r in &reqs {
        assert_eq!(h(r, "authorization"), format!("Bearer {KEY}"), "{}", r.url);
        assert_eq!(h(r, "user-agent"), USER_AGENT, "{}", r.url);
        assert!(h(r, "user-agent").starts_with("Veilr/"));
        assert!(!h(r, SESSION_HEADER).is_empty(), "{}", r.url);
    }
    // Conversation id for the session; per-launch id everywhere else.
    assert_eq!(h(&reqs[0], SESSION_HEADER), session);
    for r in &reqs[1..] {
        assert_eq!(h(r, SESSION_HEADER), launch_session_id(), "{}", r.url);
    }
    let body: serde_json::Value = serde_json::from_slice(&reqs[0].body).unwrap();
    assert_eq!(body["stream"], true);
    assert_eq!(body["model"], "go-test-model");
}

#[tokio::test]
async fn provider_for_builds_go_without_a_base_url() {
    let cfg = ProviderConfig {
        id: "opencode_go".into(),
        kind: ProviderKind::OpencodeGo,
        name: "OpenCode Go".into(),
        base_url: None,
        requires_key: true,
        allow_insecure_http: false,
    };
    let p = veilr_llm::provider_for(&cfg, Some(ApiKey::new(KEY)), client()).unwrap();
    assert_eq!(p.id().as_str(), "opencode_go");
    assert!(veilr_llm::provider_for(&cfg, None, client()).is_err());
}

// ---------------------------------------------------------------------------------------
// B3-02: model list, cache, refresh, free models, 403 (OCG-003, OCG-011)
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn model_list_is_cached_hides_free_models_and_refreshes() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json_fixture("opencode_go_models.json")),
        )
        .expect(2)
        .mount(&server)
        .await;
    let (svc, _, _) = service(vec![go_cfg(&server)], Tiers::default()).await;

    let first = svc.models("opencode_go", false).await.unwrap();
    let ids: Vec<_> = first.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(
        ids,
        ["go-test-model", "go-test-vision"],
        "free model hidden"
    );
    assert!(first.iter().all(|m| !m.vision && !m.free));
    assert_eq!(first[0].context_tokens, Some(262_144));
    // Cached: no second request.
    assert_eq!(svc.models("opencode_go", false).await.unwrap(), first);
    // Refresh bypasses the cache.
    svc.models("opencode_go", true).await.unwrap();
}

#[tokio::test]
async fn forbidden_model_gets_a_clear_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/openai/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(403).set_body_json(serde_json::json!({
            "type": "error",
            "error": {"type": "ForbiddenError", "message": "Model not available for this client"}
        })))
        .mount(&server)
        .await;
    let p = OpencodeGoProvider::new(&go_cfg(&server), ApiKey::new(KEY), client()).unwrap();
    let e = match p
        .stream(text_request("beam-free"), CancellationToken::new())
        .await
    {
        Err(e) => e,
        Ok(_) => panic!("expected an error"),
    };
    assert_eq!(e.code(), ErrorCode::ModelNotFound);
    let u = e.to_user_error("OpenCode Go");
    assert!(
        u.message.contains("only serves this model inside"),
        "{}",
        u.message
    );
    assert!(u.message.contains("paid Go model"), "{}", u.message);
}

#[tokio::test]
async fn key_without_subscription_is_explained() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/usage"))
        .respond_with(ResponseTemplate::new(403).set_body_json(serde_json::json!({
            "type": "error",
            "error": {"type": "EntitlementError", "message": "OpenCode Go subscription required."}
        })))
        .mount(&server)
        .await;
    let (svc, _, _) = service(vec![go_cfg(&server)], Tiers::default()).await;
    let r = svc.test("opencode_go").await.unwrap();
    assert!(!r.ok);
    let e = r.error.unwrap();
    assert_eq!(e.code, ErrorCode::InvalidKey);
    assert!(e.message.contains("Go subscription"), "{}", e.message);
}

// ---------------------------------------------------------------------------------------
// B3-03: usage and 90% warning (OCG-006, OCG-007)
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn usage_fixture_parses_and_warns_at_90_percent() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/usage"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json_fixture("opencode_go_usage.json")),
        )
        .expect(2)
        .mount(&server)
        .await;
    let (svc, _, sink) = service(vec![go_cfg(&server)], Tiers::default()).await;

    let u = svc.go_usage().await.unwrap();
    assert_eq!((u.five_hour.used, u.five_hour.limit), (30.0, 100.0));
    assert_eq!(u.weekly.used, 90.0);
    assert_eq!(
        u.monthly.resets_at.as_deref(),
        Some("2026-12-01T00:00:00.000Z")
    );
    let events = sink.events();
    let [CoreEvent::GoUsage(ev)] = events.as_slice() else {
        panic!("expected one usage event, got {events:?}");
    };
    assert!(ev.warning, "weekly is at 90%");
    assert_eq!(ev.usage, u);

    // During a session, reads are at most every 5 minutes.
    assert_eq!(
        svc.poll_go_usage(UsagePoll::SessionActive).await.unwrap(),
        None
    );
    // A session end always reads.
    assert!(svc
        .poll_go_usage(UsagePoll::SessionEnded)
        .await
        .unwrap()
        .is_some());
    assert_eq!(sink.events().len(), 2);
}

#[tokio::test]
async fn usage_polling_is_quiet_without_go() {
    let (svc, _, sink) = service(vec![], Tiers::default()).await;
    assert_eq!(
        svc.poll_go_usage(UsagePoll::SessionActive).await.unwrap(),
        None
    );
    assert_eq!(
        svc.poll_go_usage(UsagePoll::SessionEnded).await.unwrap(),
        None
    );
    assert_eq!(
        svc.go_usage().await.unwrap_err().code,
        ErrorCode::NotConfigured
    );
    assert!(sink.events().is_empty());
}

// ---------------------------------------------------------------------------------------
// B3-04: limit fallback (OCG-008)
// ---------------------------------------------------------------------------------------

/// Go answers every chat with 429 (`Retry-After: 0` so the policy retry is instant).
async fn go_limited() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/openai/v1/chat/completions"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "0")
                .set_body_json(serde_json::json!({
                    "type": "error",
                    "error": {"type": "RateLimitError", "message": "Weekly usage limit reached"}
                })),
        )
        .mount(&server)
        .await;
    server
}

async fn run_tier(svc: &LlmProviderService, t: Tier) -> Vec<Result<ChatDelta, LlmError>> {
    svc.stream_tier(t, text_request(""), CancellationToken::new())
        .await
        .unwrap()
        .collect()
        .await
}

#[tokio::test]
async fn go_429_falls_back_once_with_a_notice() {
    let go = go_limited().await;
    let backup = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_partial_json(serde_json::json!({"model": "gpt-test"})))
        .respond_with(sse(include_str!("fixtures/openai_text.sse")))
        .expect(1)
        .mount(&backup)
        .await;
    let (svc, _, _) = service(
        vec![go_cfg(&go), backup_cfg(&backup)],
        Tiers {
            fast: tier("opencode_go", "go-test-model"),
            smart: tier("openai_compat:backup", "gpt-test"),
        },
    )
    .await;

    let items = run_tier(&svc, Tier::Fast).await;
    assert_eq!(
        items[0],
        Ok(ChatDelta::FellBack {
            from: "OpenCode Go".into(),
            to: "Backup".into(),
            model: "gpt-test".into()
        })
    );
    assert_eq!(text_of(&items), "Hello, wörld");
    assert_eq!(items.last(), Some(&Ok(ChatDelta::Done)));
    let notices = items
        .iter()
        .filter(|i| matches!(i, Ok(ChatDelta::FellBack { .. })))
        .count();
    assert_eq!(notices, 1);
    // One request plus the policy's single retry on Go, then exactly one fallback.
    assert_eq!(go.received_requests().await.unwrap().len(), 2);
    assert!(
        veilr_llm::fallback::fallback_notice("OpenCode Go", "Backup", "gpt-test")
            .contains("usage limit")
    );
}

#[tokio::test]
async fn fallback_happens_only_once() {
    let go = go_limited().await;
    let backup = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "0"))
        .mount(&backup)
        .await;
    let (svc, _, _) = service(
        vec![go_cfg(&go), backup_cfg(&backup)],
        Tiers {
            fast: tier("opencode_go", "go-test-model"),
            smart: tier("openai_compat:backup", "gpt-test"),
        },
    )
    .await;
    let items = run_tier(&svc, Tier::Fast).await;
    assert!(matches!(items[0], Ok(ChatDelta::FellBack { .. })));
    assert_eq!(items.len(), 2, "{items:?}");
    assert_eq!(
        items[1].as_ref().unwrap_err().code(),
        ErrorCode::RateLimited
    );
    assert_eq!(go.received_requests().await.unwrap().len(), 2);
    assert_eq!(backup.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn no_fallback_when_disabled_or_other_tier_is_go() {
    let go = go_limited().await;
    let backup = MockServer::start().await;
    let (svc, settings, _) = service(
        vec![go_cfg(&go), backup_cfg(&backup)],
        Tiers {
            fast: tier("opencode_go", "go-test-model"),
            smart: tier("openai_compat:backup", "gpt-test"),
        },
    )
    .await;
    assert!(svc.fallback_for(Tier::Fast).await.is_some());
    // The non-Go tier never falls back.
    assert!(svc.fallback_for(Tier::Smart).await.is_none());

    let mut s = settings.get().await;
    s.opencode_go.fallback_on_limits = false;
    settings.set(s).await.unwrap();
    let items = run_tier(&svc, Tier::Fast).await;
    assert_eq!(items.len(), 1, "{items:?}");
    let e = items[0].as_ref().unwrap_err();
    assert_eq!(e.code(), ErrorCode::RateLimited);
    assert!(backup.received_requests().await.unwrap().is_empty());

    let mut s = settings.get().await;
    s.opencode_go.fallback_on_limits = true;
    s.tiers.smart = tier("opencode_go", "other-go-model");
    settings.set(s).await.unwrap();
    assert!(svc.fallback_for(Tier::Fast).await.is_none());
}

// ---------------------------------------------------------------------------------------
// B3-05: vision flag and vision check (OCG-009)
// ---------------------------------------------------------------------------------------

async fn vision_server(answer: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/openai/v1/chat/completions"))
        .and(body_partial_json(serde_json::json!({
            "model": "go-test-vision",
            "messages": [{"role": "user", "content": [
                {"type": "text", "text": veilr_llm::vision::PROMPT},
                {"type": "image_url"}
            ]}]
        })))
        .respond_with(answer)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json_fixture("opencode_go_models.json")),
        )
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn vision_check_sets_the_flag_when_the_model_answers_correctly() {
    let server = vision_server(sse_answer("Red.")).await;
    let (svc, settings, _) = service(
        vec![go_cfg(&server)],
        Tiers {
            fast: tier("opencode_go", "go-test-model"),
            smart: tier("opencode_go", "go-test-vision"),
        },
    )
    .await;
    // Default: no vision.
    assert!(svc
        .models("opencode_go", false)
        .await
        .unwrap()
        .iter()
        .all(|m| !m.vision));

    assert!(svc
        .vision_check("opencode_go", "go-test-vision")
        .await
        .unwrap());
    let s = settings.get().await;
    assert_eq!(s.opencode_go.vision_models, ["go-test-vision"]);
    assert!(s.tiers.smart.vision, "the tier using the model is updated");
    assert!(!s.tiers.fast.vision);
    // The (cached) model list now shows the flag.
    let models = svc.models("opencode_go", false).await.unwrap();
    let flagged: Vec<_> = models
        .iter()
        .filter(|m| m.vision)
        .map(|m| m.id.as_str())
        .collect();
    assert_eq!(flagged, ["go-test-vision"]);
}

#[tokio::test]
async fn vision_check_clears_the_flag_on_a_wrong_answer_or_rejection() {
    for answer in [
        sse_answer("I can't see any image."),
        ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "error": {"message": "This model does not support image input"}
        })),
    ] {
        let server = vision_server(answer).await;
        let (svc, settings, _) = service(vec![go_cfg(&server)], Tiers::default()).await;
        svc.set_go_vision("go-test-vision", true).await.unwrap();
        assert!(!svc
            .vision_check("opencode_go", "go-test-vision")
            .await
            .unwrap());
        assert!(settings.get().await.opencode_go.vision_models.is_empty());
    }
}

#[tokio::test]
async fn user_can_mark_a_model_by_hand() {
    let (svc, settings, _) = service(vec![], Tiers::default()).await;
    svc.set_go_vision("m1", true).await.unwrap();
    svc.set_go_vision("m1", true).await.unwrap();
    assert_eq!(settings.get().await.opencode_go.vision_models, ["m1"]);
    svc.set_go_vision("m1", false).await.unwrap();
    assert!(settings.get().await.opencode_go.vision_models.is_empty());
}
