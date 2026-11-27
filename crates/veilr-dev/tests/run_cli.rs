//! B4-09: `veilr-dev run <mode>` streams an answer for every mode through the real
//! Assistant, with a fixture transcript and an image file as the screen, against a mock
//! OpenAI-compatible server (no live keys).

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const OPENAI_SSE: &str = include_str!("../../veilr-llm/tests/fixtures/openai_text.sse");

fn dev(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_veilr-dev"))
        .arg("--data-dir")
        .arg(dir)
        .args(["--keyring-service", "veilr-dev-test-unused"])
        .args(args)
        .env_remove("HTTPS_PROXY")
        .env_remove("https_proxy")
        .env_remove("ALL_PROXY")
        .env_remove("all_proxy")
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn ok(out: &Output) -> String {
    assert!(
        out.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn standup() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../veilr-context/tests/fixtures/standup.json")
}

/// A keyless provider on the mock server, used by both tiers. `vision` marks the Fast
/// tier's model as vision-capable.
async fn setup(vision: bool) -> (MockServer, tempfile::TempDir) {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(OPENAI_SSE),
        )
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
    let mut fast = vec![
        "tier",
        "set",
        "fast",
        "--provider",
        "openai_compat:mock",
        "--model",
        "fast-m",
    ];
    if vision {
        fast.push("--vision");
    }
    ok(&dev(dir.path(), &fast));
    let out = ok(&dev(
        dir.path(),
        &[
            "tier",
            "set",
            "smart",
            "--provider",
            "openai_compat:mock",
            "--model",
            "smart-m",
            "--vision",
        ],
    ));
    assert!(out.contains("fast   openai_compat:mock"), "{out}");
    assert!(out.contains("smart-m"), "{out}");
    (server, dir)
}

fn png(dir: &Path) -> PathBuf {
    let p = dir.join("screen.png");
    std::fs::write(&p, veilr_llm::vision::TEST_IMAGE_PNG).unwrap();
    p
}

async fn bodies(server: &MockServer) -> Vec<serde_json::Value> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r: &Request| serde_json::from_slice(&r.body).unwrap())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_mode_streams_an_answer() {
    let (server, dir) = setup(true).await;
    let transcript = standup();
    let image = png(dir.path());
    let t = transcript.to_str().unwrap();
    let i = image.to_str().unwrap();
    let cases: [(&str, &[&str], &str); 6] = [
        ("say", &["--transcript", t], "fast-m"),
        ("assist", &["--transcript", t, "--image", i], "fast-m"),
        (
            "ask",
            &["--transcript", t, "--text", "What did we agree?"],
            "fast-m",
        ),
        ("recap", &["--transcript", t], "fast-m"),
        ("code", &["--image", i], "smart-m"),
        ("notes", &["--transcript", t], "smart-m"),
    ];
    for (k, (mode, extra, model)) in cases.into_iter().enumerate() {
        let mut args = vec!["run", mode];
        args.extend_from_slice(extra);
        let out = dev(dir.path(), &args);
        let stdout = ok(&out);
        assert_eq!(stdout.trim(), "Hello, wörld", "{mode}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(model), "{mode}: {stderr}");
        assert!(stderr.contains("12 in / 3 out tokens"), "{mode}: {stderr}");

        let body = &bodies(&server).await[k];
        assert_eq!(body["model"], model, "{mode}");
        let user = body["messages"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .to_string();
        let has_transcript = user.contains("Them: Great. Last thing");
        assert_eq!(has_transcript, mode != "code", "{mode}");
        assert_eq!(
            user.contains("image_url"),
            matches!(mode, "assist" | "code"),
            "{mode}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn follow_ups_continue_the_thread_and_personal_context_is_used() {
    let (server, dir) = setup(true).await;
    let runbook = dir.path().join("runbook.md");
    std::fs::write(
        &runbook,
        "# Cutover runbook\n\nWhen the payment provider times out during the cutover, retry \
         with exponential backoff and jitter, at most three times, then park the invoice.\n\n\
         Unrelated filler about office plants, lunch menus and parking spaces. "
            .repeat(3),
    )
    .unwrap();
    ok(&dev(
        dir.path(),
        &[
            "personal",
            "upload",
            runbook.to_str().unwrap(),
            "--kind",
            "reference",
        ],
    ));
    let list = ok(&dev(
        dir.path(),
        &[
            "personal",
            "profile",
            "I lead the billing team at Example Corp.",
        ],
    ));
    assert!(
        list.contains("runbook.md") && list.contains("profile"),
        "{list}"
    );

    let out = dev(
        dir.path(),
        &[
            "run",
            "say",
            "--transcript",
            standup().to_str().unwrap(),
            "--follow-up",
            "Shorter, please.",
        ],
    );
    assert_eq!(ok(&out).matches("Hello, wörld").count(), 2);

    let bodies = bodies(&server).await;
    let system = bodies[0]["messages"][0]["content"].to_string();
    assert!(system.contains("I lead the billing team"), "{system}");
    assert!(
        system.contains("park the invoice"),
        "the runbook chunk: {system}"
    );
    let follow = bodies[1]["messages"].as_array().unwrap();
    // System, first request, first answer, follow-up.
    assert_eq!(follow.len(), 4, "{follow:?}");
    assert_eq!(follow[2]["content"], "Hello, wörld");
    assert!(follow[3].to_string().contains("Shorter, please."));

    // --no-personal leaves it out.
    ok(&dev(
        dir.path(),
        &[
            "run",
            "say",
            "--transcript",
            standup().to_str().unwrap(),
            "--no-personal",
        ],
    ));
    let last = bodies_last(&server).await;
    assert!(!last["messages"][0]["content"]
        .to_string()
        .contains("I lead the billing team"));
}

async fn bodies_last(server: &MockServer) -> serde_json::Value {
    bodies(server).await.pop().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn vision_warning_say_guard_and_missing_text() {
    let (server, dir) = setup(false).await;
    let image = png(dir.path());

    // The Fast model can't read images: the CTX-008 warning, nothing sent.
    let out = dev(
        dir.path(),
        &["run", "assist", "--image", image.to_str().unwrap()],
    );
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("can't read screenshots"), "{err}");
    assert!(err.contains("SwitchTier"), "{err}");
    // Its suggestions work: the Smart tier, or no screenshot.
    let i = image.to_str().unwrap();
    ok(&dev(
        dir.path(),
        &["run", "assist", "--image", i, "--tier", "smart"],
    ));
    ok(&dev(
        dir.path(),
        &["run", "assist", "--image", i, "--no-screen"],
    ));
    assert_eq!(bodies(&server).await.len(), 2);

    // Say with only "You" speech says so without calling the model (MOD-001).
    let you_only = dir.path().join("you.json");
    std::fs::write(
        &you_only,
        r#"[{"channel":"you","startMs":0,"endMs":1500,"text":"Can you hear me?"}]"#,
    )
    .unwrap();
    let out = ok(&dev(
        dir.path(),
        &["run", "say", "--transcript", you_only.to_str().unwrap()],
    ));
    assert!(out.contains("haven't heard the other person"), "{out}");
    assert_eq!(bodies(&server).await.len(), 2);

    // Ask needs --text.
    let out = dev(dir.path(), &["run", "ask"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("Type a question"));
}
