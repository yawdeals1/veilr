//! Fixture hygiene (B2-10, CON-07): no fixture may contain anything that looks like a
//! real API key, and every fixture must decode as SSE. CI runs with no live keys.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::path::Path;

use bytes::Bytes;
use futures_util::{stream, StreamExt};
use veilr_contract::redact::redact;
use veilr_llm::sse::sse_events;

fn fixtures() -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut out: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "sse"))
        .map(|p| {
            (
                p.file_name().unwrap().to_string_lossy().into_owned(),
                std::fs::read_to_string(&p).unwrap(),
            )
        })
        .collect();
    out.sort();
    assert!(out.len() >= 10, "expected fixtures for every adapter");
    out
}

#[test]
fn no_fixture_contains_a_key() {
    for (name, body) in fixtures() {
        assert_eq!(redact(&body), body, "{name} contains something key-like");
    }
}

#[tokio::test]
async fn every_fixture_is_valid_sse() {
    for (name, body) in fixtures() {
        let events: Vec<_> = sse_events(stream::iter([Ok::<_, String>(Bytes::from(body))]))
            .collect()
            .await;
        assert!(!events.is_empty(), "{name} has no events");
        for e in events {
            let e = e.unwrap_or_else(|e| panic!("{name}: {e}"));
            if e.data != "[DONE]" {
                serde_json::from_str::<serde_json::Value>(&e.data)
                    .unwrap_or_else(|err| panic!("{name}: bad JSON {err}: {}", e.data));
            }
        }
    }
}

#[test]
fn every_adapter_has_fixtures() {
    let names: Vec<_> = fixtures().into_iter().map(|(n, _)| n).collect();
    for prefix in ["openai_", "anthropic_", "gemini_", "azure_", "opencode_go_"] {
        assert!(
            names.iter().any(|n| n.starts_with(prefix)),
            "no {prefix}* fixture"
        );
    }
}
