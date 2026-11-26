//! End-to-end: `veilr-dev provider add` + `veilr-dev chat` against a mock
//! OpenAI-compatible server (B2-10). Keyless, so it never touches Credential Manager.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::process::Command;

use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SSE: &str = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello\"}}]}\n\n\
data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\" from mock\"}}]}\n\n\
data: {\"choices\":[],\"usage\":{\"prompt_tokens\":7,\"completion_tokens\":2}}\n\n\
data: [DONE]\n\n";

fn dev(dir: &std::path::Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_veilr-dev"))
        .arg("--data-dir")
        .arg(dir)
        .args(["--keyring-service", "veilr-dev-test-unused"])
        .args(args)
        .env_remove("HTTPS_PROXY")
        .env_remove("https_proxy")
        .env_remove("ALL_PROXY")
        .env_remove("all_proxy")
        .output()
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_streams_through_the_cli() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(SSE),
        )
        .expect(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let base = format!("{}/v1", server.uri());

    let add = dev(
        dir.path(),
        &[
            "provider",
            "add",
            "openai_compat:mock",
            "--kind",
            "openai-compat",
            "--no-key",
            "--base-url",
            &base,
        ],
    );
    assert!(
        add.status.success(),
        "{}",
        String::from_utf8_lossy(&add.stderr)
    );

    let out = dev(
        dir.path(),
        &[
            "chat",
            "--provider",
            "openai_compat:mock",
            "--model",
            "m",
            "Say hello",
        ],
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "Hello from mock"
    );
    assert!(stderr.contains("7 in / 2 out tokens"), "{stderr}");
}

#[test]
fn chat_with_unknown_provider_fails_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let out = dev(
        dir.path(),
        &["chat", "--provider", "nope", "--model", "m", "hi"],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("No provider \"nope\""));
}
