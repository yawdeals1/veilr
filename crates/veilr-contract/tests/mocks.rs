//! Drives each mock once (P0-05).
#![cfg(feature = "mock")]
#![allow(clippy::unwrap_used, missing_docs)]

use std::sync::Arc;
use std::time::Duration;

use veilr_contract::mock::*;
use veilr_contract::*;

#[tokio::test]
async fn assistant_streams_in_order() {
    let a = MockAssistant::instant();
    let sink = CollectingResponseSink::new();
    a.run(AiRunRequest::new(Mode::Say), sink.clone())
        .await
        .unwrap();
    let ev = sink.wait_terminal().await;
    assert!(matches!(
        ev[0],
        ResponseEvent::Started {
            tier: Tier::Fast,
            ..
        }
    ));
    assert!(matches!(ev[1], ResponseEvent::Delta { .. }));
    assert!(matches!(ev[ev.len() - 2], ResponseEvent::Usage { .. }));
    assert!(matches!(ev.last(), Some(ResponseEvent::Done { .. })));
}

#[tokio::test]
async fn assistant_honours_cancel() {
    let a = MockAssistant::new(Duration::from_millis(1), Duration::from_millis(20));
    let sink = CollectingResponseSink::new();
    let id = a
        .run(AiRunRequest::new(Mode::Code), sink.clone())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    a.cancel(id);
    let ev = tokio::time::timeout(Duration::from_millis(200), sink.wait_terminal())
        .await
        .unwrap();
    assert!(matches!(
        ev[0],
        ResponseEvent::Started {
            tier: Tier::Smart,
            ..
        }
    ));
    assert_eq!(ev.last(), Some(&ResponseEvent::Cancelled));
}

#[tokio::test]
async fn assistant_new_request_cancels_previous() {
    let a = MockAssistant::new(Duration::from_millis(1), Duration::from_millis(20));
    let first = CollectingResponseSink::new();
    a.run(AiRunRequest::new(Mode::Say), first.clone())
        .await
        .unwrap();
    let second = CollectingResponseSink::new();
    a.run(AiRunRequest::new(Mode::Recap), second.clone())
        .await
        .unwrap();
    let ev = tokio::time::timeout(Duration::from_millis(200), first.wait_terminal())
        .await
        .unwrap();
    assert_eq!(ev.last(), Some(&ResponseEvent::Cancelled));
    a.cancel(match second.events()[0] {
        ResponseEvent::Started { request_id, .. } => request_id,
        _ => unreachable!(),
    });
}

#[tokio::test]
async fn assistant_can_fail() {
    let a = MockAssistant::instant();
    a.set_fail_with(Some(ErrorCode::InvalidKey));
    let sink = CollectingResponseSink::new();
    a.run(AiRunRequest::new(Mode::Assist), sink.clone())
        .await
        .unwrap();
    let ev = sink.wait_terminal().await;
    assert!(matches!(
        ev.last(),
        Some(ResponseEvent::Error {
            code: ErrorCode::InvalidKey,
            ..
        })
    ));
}

#[tokio::test]
async fn session_lifecycle_and_recovery() {
    let s = MockSessionService::new().with_interrupted("Crashed call");
    let pending = s.pending_recovery().await;
    assert_eq!(pending.len(), 1);
    assert!(s.active().await.is_none());
    s.resolve_recovery(pending[0].id, RecoveryChoice::KeepAsIs)
        .await
        .unwrap();
    assert!(s.pending_recovery().await.is_empty());

    let started = s.start(None, SttEngineId::WhisperLocal).await.unwrap();
    assert_eq!(s.active().await.unwrap().id, started.id);
    s.rename(started.id, "Standup".into()).await.unwrap();
    let ended = s.end(started.id).await.unwrap();
    assert_eq!(ended.status, SessionStatus::Ended);
    s.regenerate_notes(started.id).await.unwrap();
    assert!(s
        .get(started.id)
        .await
        .unwrap()
        .summary
        .summary_line
        .is_some());
    assert_eq!(s.list(Some("stand".into()), 10, 0).await.unwrap().len(), 1);
    assert_eq!(s.get(started.id).await.unwrap().summary.title, "Standup");
    s.delete(started.id).await.unwrap();
    s.wipe_all(false).await.unwrap();
    assert!(s.list(None, 10, 0).await.unwrap().is_empty());
}

#[tokio::test]
async fn settings_validate_and_notify() {
    let s = MockSettingsService::default();
    let mut rx = s.subscribe();
    let mut new = s.get().await;
    new.overlay.opacity = 0.6;
    s.set(new).await.unwrap();
    rx.changed().await.unwrap();
    assert_eq!(rx.borrow().overlay.opacity, 0.6);

    let mut bad = s.get().await;
    bad.overlay.opacity = 0.1;
    assert!(s.set(bad).await.is_err());
}

#[tokio::test]
async fn secrets_track_presence_only() {
    let s = MockSecretsService::default();
    assert!(!s.has("openai").await.unwrap());
    s.set("openai", "sk-test-000").await.unwrap();
    assert!(s.has("openai").await.unwrap());
    s.delete("openai").await.unwrap();
    assert!(!s.has("openai").await.unwrap());
}

#[tokio::test]
async fn providers() {
    let p = MockProviderService::default();
    assert_eq!(p.list().await.unwrap().len(), 1);
    assert!(p.test("opencode_go").await.unwrap().ok);
    assert!(!p.test("nope").await.unwrap().ok);
    assert_eq!(p.models("opencode_go", false).await.unwrap().len(), 2);
    assert!(p.go_usage().await.unwrap().five_hour.limit > 0.0);
}

#[tokio::test]
async fn personal_docs() {
    let p = MockPersonalService::default();
    p.set_profile("I build data pipelines.".into())
        .await
        .unwrap();
    let docs = p
        .upload("C:/cv/resume.pdf".into(), PersonalDocKind::Resume)
        .await
        .unwrap();
    assert_eq!(docs.len(), 2);
    let left = p.delete(docs[0].id).await.unwrap();
    assert_eq!(left.len(), 1);
}

#[tokio::test]
async fn stt_emits_scripted_segments() {
    let e = MockSttEngine::new(SttEngineId::Deepgram, Duration::from_millis(10));
    let mut stream = e.start(Channel::Them, SttConfig::default()).await.unwrap();
    stream
        .audio_tx
        .send(SttInput::Frame(AudioFrame {
            samples: vec![0.0; 160],
            t_ms: 5000,
        }))
        .await
        .unwrap();
    let first = stream.events_rx.recv().await.unwrap();
    assert!(matches!(
        first,
        SttEvent::Partial {
            channel: Channel::Them,
            ..
        }
    ));
    let second = stream.events_rx.recv().await.unwrap();
    assert!(matches!(
        second,
        SttEvent::Final {
            channel: Channel::Them,
            ..
        }
    ));
    drop(stream.audio_tx);
}

#[tokio::test]
async fn screen_returns_png() {
    let img = MockScreenSource
        .capture(CaptureOpts::default())
        .await
        .unwrap();
    assert_eq!(&img.bytes[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!((img.width, img.height), (640, 360));
    assert_eq!(img.mime, "image/png");
}

/// A source without a queue gives one fresh screenshot per batch (SCR-005 default).
#[tokio::test]
async fn default_batch_is_one_capture() {
    let shots = MockScreenSource
        .capture_batch(CaptureOpts::default())
        .await
        .unwrap();
    assert_eq!(shots.len(), 1);
}

#[test]
fn sinks() {
    NullEventSink.emit(CoreEvent::AudioLevels(AudioLevels::default()));
    let rec = RecordingEventSink::new();
    rec.emit(CoreEvent::Session(None));
    assert_eq!(rec.events().len(), 1);
    let t = RecordingTranscriptSink::new();
    t.push(TranscriptEvent::Partial {
        channel: Channel::You,
        text: "hi".into(),
        t_start_ms: 0,
    });
    assert_eq!(t.events().len(), 1);
    let _ = Arc::clone(&rec);
}
