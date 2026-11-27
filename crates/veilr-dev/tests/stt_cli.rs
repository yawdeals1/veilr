//! End-to-end: `veilr-dev key set` + `veilr-dev stt` against mock servers (B3-10). The
//! fixture WAV is written by the test (48 kHz stereo, to exercise conversion). No live
//! keys: the fake key is stored under a throwaway Credential Manager service that the
//! test deletes again.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::io::Write as _;
use std::process::{Command, Stdio};

use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const OPENAI_JSON: &str =
    include_str!("../../veilr-stt-cloud/tests/fixtures/openai_transcription.json");
const GEMINI_JSON: &str =
    include_str!("../../veilr-stt-cloud/tests/fixtures/gemini_transcription.json");

fn dev(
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

/// 2.5 s of a 440 Hz tone, 48 kHz stereo 16-bit.
fn fixture_wav(path: &std::path::Path) {
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 48_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for i in 0..120_000u32 {
        let s = (f64::from(i) * 440.0 * std::f64::consts::TAU / 48_000.0).sin();
        let v = (s * 8_000.0) as i16;
        w.write_sample(v).unwrap();
        w.write_sample(v).unwrap();
    }
    w.finalize().unwrap();
}

#[test]
fn missing_key_is_a_clear_error() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("fixture.wav");
    fixture_wav(&wav);
    let out = dev(
        dir.path(),
        "veilr-dev-test-unused",
        &["stt", "--engine", "groq", "--wav", wav.to_str().unwrap()],
        None,
    );
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("No key stored for openai_compat:groq"),
        "{err}"
    );
}

#[cfg(target_os = "windows")]
#[tokio::test(flavor = "multi_thread")]
async fn stt_prints_segments_for_a_fixture_wav() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/audio/transcriptions"))
        .and(header("authorization", "Bearer sk-test-000"))
        .respond_with(ResponseTemplate::new(200).set_body_string(OPENAI_JSON))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-2.5-flash:generateContent"))
        .and(header("x-goog-api-key", "sk-test-000"))
        .respond_with(ResponseTemplate::new(200).set_body_string(GEMINI_JSON))
        .expect(1)
        .mount(&server)
        .await;

    let keyring = format!("veilr-dev-stt-test-{}", std::process::id());
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("fixture.wav");
    fixture_wav(&wav);
    let wav = wav.to_str().unwrap();
    for id in ["openai", "gemini"] {
        let out = dev(
            dir.path(),
            &keyring,
            &["key", "set", id],
            Some("sk-test-000\n"),
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // OpenAI with a VAD-style marker every 1.5 s: two utterances, two segments.
    let base = format!("{}/v1", server.uri());
    let openai = dev(
        dir.path(),
        &keyring,
        &[
            "stt",
            "--engine",
            "openai",
            "--wav",
            wav,
            "--base-url",
            &base,
            "--utterance-ms",
            "1500",
        ],
        None,
    );
    let gemini_base = format!("{}/v1beta", server.uri());
    let gemini = dev(
        dir.path(),
        &keyring,
        &[
            "stt",
            "--engine",
            "gemini",
            "--wav",
            wav,
            "--base-url",
            &gemini_base,
            "--channel",
            "you",
        ],
        None,
    );
    for id in ["openai", "gemini"] {
        let _ = dev(dir.path(), &keyring, &["key", "delete", id], None);
    }

    for out in [&openai, &gemini] {
        assert!(
            out.status.success(),
            "stdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let stdout = String::from_utf8_lossy(&openai.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines,
        [
            "[00:00.000 - 00:01.500] them: Can you walk me through a project you're proud of?",
            "[00:01.500 - 00:02.500] them: Can you walk me through a project you're proud of?",
        ]
    );
    assert!(String::from_utf8_lossy(&openai.stderr).contains("2 segment(s)"));
    assert_eq!(
        String::from_utf8_lossy(&gemini.stdout).trim(),
        "[00:00.000 - 00:02.500] you: How would you handle a production outage?"
    );
}
