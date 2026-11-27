//! Deepgram engine against a mock WebSocket server (STT-004, STT-009, SRS §10.1).
//! The server speaks Deepgram's live protocol: binary linear16 audio in, `Results`
//! JSON out, `Finalize` / `CloseStream` / `KeepAlive` control messages.

// `result_large_err`: tungstenite's handshake callback signature returns `ErrorResponse`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::result_large_err,
    missing_docs
)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::Message;
use veilr_contract::{
    AudioFrame, Channel, ErrorCode, SttConfig, SttEngine, SttEvent, SttInput, UserAction,
};
use veilr_stt_cloud::{DeepgramEngine, MemoryKeys, DEEPGRAM_KEY_ID};

/// What the server saw on each connection.
#[derive(Default, Debug, Clone)]
struct Seen {
    uri: String,
    auth: String,
    audio_bytes: usize,
    controls: Vec<String>,
}

fn results(text: &str, start: f64, duration: f64, is_final: bool) -> Message {
    Message::text(
        json!({
            "type": "Results",
            "channel_index": [0, 1],
            "duration": duration,
            "start": start,
            "is_final": is_final,
            "speech_final": is_final,
            "from_finalize": is_final,
            "channel": { "alternatives": [{ "transcript": text, "confidence": 0.98, "words": [] }] },
            "metadata": { "request_id": "req-test-000", "model_info": { "name": "general-nova-3" } }
        })
        .to_string(),
    )
}

/// Starts a mock Deepgram. The first `reject` handshakes get a 401.
async fn mock_deepgram(reject: usize) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/v1/listen", listener.local_addr().unwrap());
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let handshakes = Arc::new(AtomicUsize::new(0));
    let seen2 = Arc::clone(&seen);
    tokio::spawn(async move {
        loop {
            let (tcp, _) = listener.accept().await.unwrap();
            let seen = Arc::clone(&seen2);
            let n = handshakes.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut s = Seen::default();
                let cb = |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
                    s.uri = req.uri().to_string();
                    s.auth = req
                        .headers()
                        .get("authorization")
                        .map(|v| v.to_str().unwrap().to_owned())
                        .unwrap_or_default();
                    if n < reject {
                        let mut e = ErrorResponse::new(Some(
                            r#"{"err_code":"INVALID_AUTH","err_msg":"Invalid credentials."}"#
                                .to_owned(),
                        ));
                        *e.status_mut() = StatusCode::UNAUTHORIZED;
                        return Err(e);
                    }
                    Ok(resp)
                };
                let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(tcp, cb).await else {
                    return;
                };
                let idx = {
                    let mut g = seen.lock().unwrap();
                    g.push(s);
                    g.len() - 1
                };
                let mut sent_interim = false;
                let mut sent_final = false;
                while let Some(Ok(msg)) = ws.next().await {
                    match msg {
                        Message::Binary(b) => {
                            let total = {
                                let mut g = seen.lock().unwrap();
                                g[idx].audio_bytes += b.len();
                                g[idx].audio_bytes
                            };
                            // 0.5 s of 16 kHz 16-bit audio = 16 000 bytes.
                            if total >= 16_000 && !sent_interim {
                                sent_interim = true;
                                ws.send(results("hello", 0.0, 0.5, false)).await.unwrap();
                            }
                        }
                        Message::Text(t) => {
                            let v: serde_json::Value = serde_json::from_str(t.as_str()).unwrap();
                            let kind = v["type"].as_str().unwrap().to_owned();
                            seen.lock().unwrap()[idx].controls.push(kind.clone());
                            match kind.as_str() {
                                "Finalize" => {
                                    sent_final = true;
                                    ws.send(results("hello world.", 0.0, 1.0, true))
                                        .await
                                        .unwrap();
                                }
                                "CloseStream" => {
                                    // Like Deepgram, flush what's left before closing.
                                    if !sent_final {
                                        ws.send(results("hello world.", 0.0, 1.0, true))
                                            .await
                                            .unwrap();
                                    }
                                    ws.send(Message::text(
                                        json!({"type":"Metadata","request_id":"req-test-000","duration":1.0,"channels":1}).to_string(),
                                    ))
                                    .await
                                    .unwrap();
                                    ws.close(None).await.ok();
                                    break;
                                }
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                }
            });
        }
    });
    (url, seen)
}

fn frame(t_ms: u64) -> SttInput {
    SttInput::Frame(AudioFrame {
        samples: vec![0.25; 1600],
        t_ms,
    })
}

async fn speak(engine: &DeepgramEngine) -> Vec<SttEvent> {
    let cfg = SttConfig {
        language: "en".into(),
        ..Default::default()
    };
    let mut s = engine.start(Channel::Them, cfg).await.unwrap();
    // 1 s of audio from session time 5 s, then the VAD marker, then end of stream.
    for i in 0..10 {
        s.audio_tx.send(frame(5_000 + i * 100)).await.unwrap();
    }
    s.audio_tx
        .send(SttInput::UtteranceEnd { t_end_ms: 6_000 })
        .await
        .unwrap();
    drop(s.audio_tx);
    let mut events = Vec::new();
    while let Some(ev) = tokio::time::timeout(Duration::from_secs(20), s.events_rx.recv())
        .await
        .expect("engine stalled")
    {
        events.push(ev);
    }
    events
}

fn engine(url: &str) -> DeepgramEngine {
    let keys = Arc::new(MemoryKeys::new().with(DEEPGRAM_KEY_ID, "dg-test-000"));
    DeepgramEngine::with_url(keys, url).unwrap()
}

#[tokio::test]
async fn streams_partials_and_finals_in_session_time() {
    let (url, seen) = mock_deepgram(0).await;
    let events = speak(&engine(&url)).await;
    assert_eq!(
        events,
        [
            SttEvent::Partial {
                channel: Channel::Them,
                text: "hello".into(),
                t_start_ms: 5_000,
            },
            SttEvent::Final {
                channel: Channel::Them,
                text: "hello world.".into(),
                t_start_ms: 5_000,
                t_end_ms: 6_000,
            },
        ]
    );
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "one connection per channel");
    let s = &seen[0];
    assert_eq!(s.auth, "Token dg-test-000");
    for q in [
        "model=nova-3",
        "encoding=linear16",
        "sample_rate=16000",
        "channels=1",
        "interim_results=true",
        "language=en",
    ] {
        assert!(s.uri.contains(q), "{q} missing from {}", s.uri);
    }
    assert_eq!(s.audio_bytes, 32_000, "1 s of linear16 audio");
    assert_eq!(s.controls, ["Finalize", "CloseStream"]);
}

#[tokio::test]
async fn rejected_key_is_reported_with_switch_to_local_then_retried() {
    let (url, seen) = mock_deepgram(1).await;
    let started = std::time::Instant::now();
    let events = speak(&engine(&url)).await;
    let SttEvent::Error(e) = &events[0] else {
        panic!("expected an error first, got {events:?}");
    };
    assert_eq!(e.code, ErrorCode::InvalidKey);
    assert_eq!(e.action, Some(UserAction::SwitchToLocalStt));
    assert!(
        e.message.contains("Deepgram key was rejected"),
        "{}",
        e.message
    );
    assert!(e.message.contains("Retrying in 1 s"), "{}", e.message);
    // The backlog is sent after the 1 s backoff and still lands in session time.
    assert!(started.elapsed() >= Duration::from_secs(1));
    assert!(events.contains(&SttEvent::Final {
        channel: Channel::Them,
        text: "hello world.".into(),
        t_start_ms: 5_000,
        t_end_ms: 6_000,
    }));
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "only the second handshake was accepted");
    assert_eq!(seen[0].audio_bytes, 32_000);
}

#[tokio::test]
async fn missing_key_is_not_configured() {
    let (url, _) = mock_deepgram(0).await;
    let e = DeepgramEngine::with_url(Arc::new(MemoryKeys::new()), &url).unwrap();
    let mut s = e.start(Channel::You, SttConfig::default()).await.unwrap();
    drop(s.audio_tx);
    let Some(SttEvent::Error(err)) = s.events_rx.recv().await else {
        panic!("expected an error");
    };
    assert_eq!(err.code, ErrorCode::NotConfigured);
    assert!(err.message.contains("No Deepgram key"), "{}", err.message);
    assert!(
        s.events_rx.recv().await.is_none(),
        "gives up once input ended"
    );
}
