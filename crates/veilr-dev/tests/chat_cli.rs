//! End-to-end: `veilr-dev provider add` + `key set` + `chat` against mock servers for
//! every adapter (B2 exit criterion, B2-10). No live keys: keyed providers get the fake
//! key `sk-test-000`, stored under a throwaway Credential Manager service that the test
//! deletes again.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::io::Write as _;
use std::process::{Command, Stdio};

use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const OPENAI_SSE: &str = include_str!("../../veilr-llm/tests/fixtures/openai_text.sse");
const AZURE_SSE: &str = include_str!("../../veilr-llm/tests/fixtures/azure_text.sse");
const ANTHROPIC_SSE: &str = include_str!("../../veilr-llm/tests/fixtures/anthropic_text.sse");
const GEMINI_SSE: &str = include_str!("../../veilr-llm/tests/fixtures/gemini_text.sse");

const FAKE_KEY: &str = "sk-test-000";

fn dev_with(
    dir: &std::path::Path,
    keyring: &str,
    args: &[&str],
    stdin: Option<&str>,
) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_veilr-dev"))
        .arg("--data-dir")
        .arg(dir)
        .args(["--keyring-service", keyring])
        .args(args)
        .env_remove("HTTPS_PROXY")
        .env_remove("https_proxy")
        .env_remove("ALL_PROXY")
        .env_remove("all_proxy")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut si = child.stdin.take().unwrap();
        if let Some(input) = stdin {
            si.write_all(input.as_bytes()).unwrap();
        }
    }
    child.wait_with_output().unwrap()
}

fn dev(dir: &std::path::Path, args: &[&str]) -> std::process::Output {
    dev_with(dir, "veilr-dev-test-unused", args, None)
}

fn ok(out: &std::process::Output) {
    assert!(
        out.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn sse(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "text/event-stream")
        .set_body_string(body)
}

#[tokio::test(flavor = "multi_thread")]
async fn keyless_compat_provider_streams_through_the_cli() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(OPENAI_SSE))
        .expect(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let base = format!("{}/v1", server.uri());
    ok(&dev(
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
    ));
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
    ok(&out);
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "Hello, wörld");
    assert!(String::from_utf8_lossy(&out.stderr).contains("12 in / 3 out tokens"));
}

/// Every keyed adapter, through the real Credential Manager under a throwaway service.
#[cfg(target_os = "windows")]
#[tokio::test(flavor = "multi_thread")]
async fn every_keyed_adapter_streams_through_the_cli() {
    struct Case {
        id: &'static str,
        kind: &'static str,
        base_suffix: &'static str,
        model: &'static str,
        mock_path: &'static str,
        key_header: (&'static str, &'static str),
        body: &'static str,
        text: &'static str,
    }
    let bearer = "Bearer sk-test-000";
    let cases = [
        Case {
            id: "openai",
            kind: "openai",
            base_suffix: "/v1",
            model: "gpt-test",
            mock_path: "/v1/chat/completions",
            key_header: ("authorization", bearer),
            body: OPENAI_SSE,
            text: "Hello, wörld",
        },
        Case {
            id: "openai_compat:groq",
            kind: "openai-compat",
            base_suffix: "/openai/v1",
            model: "llama-test",
            mock_path: "/openai/v1/chat/completions",
            key_header: ("authorization", bearer),
            body: OPENAI_SSE,
            text: "Hello, wörld",
        },
        Case {
            id: "anthropic",
            kind: "anthropic",
            base_suffix: "",
            model: "claude-test",
            mock_path: "/v1/messages",
            key_header: ("x-api-key", FAKE_KEY),
            body: ANTHROPIC_SSE,
            text: "Hello there",
        },
        Case {
            id: "gemini",
            kind: "gemini",
            base_suffix: "/v1beta",
            model: "gemini-test",
            mock_path: "/v1beta/models/gemini-test:streamGenerateContent",
            key_header: ("x-goog-api-key", FAKE_KEY),
            body: GEMINI_SSE,
            text: "Hello from Gemini",
        },
        Case {
            id: "azure",
            kind: "azure",
            base_suffix: "",
            model: "my-deployment",
            mock_path: "/openai/deployments/my-deployment/chat/completions",
            key_header: ("api-key", FAKE_KEY),
            body: AZURE_SSE,
            text: "Hi from Azure",
        },
    ];

    let keyring = format!("veilr-dev-test-{}", std::process::id());
    let dir = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    for c in &cases {
        Mock::given(method("POST"))
            .and(path(c.mock_path))
            .and(header(c.key_header.0, c.key_header.1))
            .respond_with(sse(c.body))
            .expect(1)
            .mount(&server)
            .await;
    }

    let mut failures = Vec::new();
    for c in &cases {
        let base = format!("{}{}", server.uri(), c.base_suffix);
        ok(&dev_with(
            dir.path(),
            &keyring,
            &[
                "provider",
                "add",
                c.id,
                "--kind",
                c.kind,
                "--base-url",
                &base,
            ],
            None,
        ));
        ok(&dev_with(
            dir.path(),
            &keyring,
            &["key", "set", c.id],
            Some(&format!("{FAKE_KEY}\n")),
        ));
        let out = dev_with(
            dir.path(),
            &keyring,
            &["chat", "--provider", c.id, "--model", c.model, "Say hello"],
            None,
        );
        let got = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !out.status.success() || got != c.text {
            failures.push(format!(
                "{}: status {:?}, stdout {got:?}, stderr {}",
                c.id,
                out.status.code(),
                String::from_utf8_lossy(&out.stderr)
            ));
        }
    }
    // Always remove the fake keys, even if a case failed.
    for c in &cases {
        let _ = dev_with(dir.path(), &keyring, &["key", "delete", c.id], None);
    }
    assert!(failures.is_empty(), "{failures:#?}");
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
