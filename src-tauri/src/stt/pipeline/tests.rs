use std::sync::atomic::AtomicUsize;
use std::time::Instant;

use async_trait::async_trait;
use veilr_contract::mock::{MockSttEngine, RecordingEventSink, RecordingTranscriptSink};
use veilr_contract::SttStream;

use super::*;

/// Answers every `UtteranceEnd` with a final saying how much audio it got.
struct CountingEngine {
    id: SttEngineId,
}

#[async_trait]
impl SttEngine for CountingEngine {
    fn id(&self) -> SttEngineId {
        self.id
    }
    async fn start(&self, channel: Channel, _cfg: SttConfig) -> Result<SttStream, UserError> {
        let (audio_tx, mut rx) = mpsc::channel(256);
        let (tx, events_rx) = mpsc::channel(64);
        tokio::spawn(async move {
            let mut n = 0usize;
            let mut start = None;
            while let Some(i) = rx.recv().await {
                match i {
                    SttInput::Frame(f) => {
                        start.get_or_insert(f.t_ms);
                        n += f.samples.len();
                        if n >= 16_000 && n - f.samples.len() < 16_000 {
                            let _ = tx
                                .send(SttEvent::Partial {
                                    channel,
                                    text: "partial".into(),
                                    t_start_ms: start.unwrap_or(0),
                                })
                                .await;
                        }
                    }
                    SttInput::UtteranceEnd { t_end_ms } => {
                        let _ = tx
                            .send(SttEvent::Final {
                                channel,
                                text: format!("{} ms", n / 16),
                                t_start_ms: start.take().unwrap_or(0),
                                t_end_ms,
                            })
                            .await;
                        n = 0;
                    }
                }
            }
        });
        Ok(SttStream {
            audio_tx,
            events_rx,
        })
    }
}

/// Fails `start` with `code` the first `fail_times` calls, then behaves like
/// [`CountingEngine`].
struct FlakyEngine {
    code: ErrorCode,
    fail_times: usize,
    calls: AtomicUsize,
}

#[async_trait]
impl SttEngine for FlakyEngine {
    fn id(&self) -> SttEngineId {
        SttEngineId::Deepgram
    }
    async fn start(&self, channel: Channel, cfg: SttConfig) -> Result<SttStream, UserError> {
        if self.calls.fetch_add(1, Ordering::SeqCst) < self.fail_times {
            return Err(UserError::new(self.code, "The provider is unreachable."));
        }
        CountingEngine {
            id: SttEngineId::Deepgram,
        }
        .start(channel, cfg)
        .await
    }
}

fn settings(engine: SttEngineId, vad: bool) -> SttSettings {
    SttSettings {
        engine,
        vad_enabled: vad,
        ..Default::default()
    }
}

fn pipeline(
    engine: Arc<dyn SttEngine>,
) -> (
    Pipeline,
    Arc<RecordingEventSink>,
    Arc<RecordingTranscriptSink>,
) {
    let mut r = SttRegistry::new();
    r.register(engine);
    let events = RecordingEventSink::new();
    let transcript = RecordingTranscriptSink::new();
    let p = Pipeline::new(Arc::new(r), events.clone(), transcript.clone())
        .with_backoff(vec![Duration::from_millis(10); 6]);
    (p, events, transcript)
}

/// Pushes 100 ms frames, a little faster than real time.
async fn feed(p: &Pipeline, channel: Channel, t0: u64, ms: u64) {
    for i in 0..ms / 100 {
        p.push(
            channel,
            AudioFrame {
                samples: vec![0.2; 1_600],
                t_ms: t0 + i * 100,
            },
        );
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

async fn wait_for(mut cond: impl FnMut() -> bool) {
    let t = Instant::now();
    while !cond() {
        assert!(t.elapsed() < Duration::from_secs(10), "timed out");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn finals(t: &RecordingTranscriptSink) -> Vec<Segment> {
    t.events()
        .into_iter()
        .filter_map(|e| match e {
            TranscriptEvent::Final(s) => Some(s),
            TranscriptEvent::Partial { .. } => None,
        })
        .collect()
}

fn statuses(events: &RecordingEventSink, channel: Channel) -> Vec<SttStatus> {
    events
        .events()
        .into_iter()
        .filter_map(|e| match e {
            CoreEvent::SttStatus(s) if s.channel == Some(channel) => Some(s.status),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn fixed_windows_reach_the_sink_and_the_ui_with_session_times() {
    let (p, events, transcript) = pipeline(Arc::new(CountingEngine {
        id: SttEngineId::WhisperLocal,
    }));
    let session_id = SessionId::new();
    p.start(SessionStt {
        session_id,
        t0_ms: 10_000,
        settings: settings(SttEngineId::WhisperLocal, false),
        channels: vec![Channel::You, Channel::Them],
    });
    assert!(p.is_running());

    feed(&p, Channel::Them, 10_000, 12_000).await;
    p.stop();
    wait_for(|| statuses(&events, Channel::Them).contains(&SttStatus::Stopped)).await;

    let f = finals(&transcript);
    let windows: Vec<_> = f
        .iter()
        .map(|s| (s.t_start_ms, s.t_end_ms, s.text.as_str()))
        .collect();
    assert_eq!(
        windows,
        vec![
            (0, 5_000, "5000 ms"),
            (4_500, 9_500, "5000 ms"),
            (9_000, 12_000, "3000 ms")
        ],
        "times are relative to the session start (STT-007)"
    );
    for s in &f {
        assert_eq!(s.channel, Channel::Them);
        assert_eq!(s.session_id, session_id);
        assert_eq!(s.engine, SttEngineId::WhisperLocal);
    }

    // The UI got the same segments, and partials share their final's id (STT-008).
    let ui: Vec<TranscriptSegmentEvent> = events
        .events()
        .into_iter()
        .filter_map(|e| match e {
            CoreEvent::TranscriptSegment(s) => Some(s),
            _ => None,
        })
        .collect();
    assert_eq!(ui.iter().filter(|s| s.is_final).count(), 3);
    let first_partial = ui.iter().find(|s| !s.is_final).expect("a partial");
    let first_final = ui.iter().find(|s| s.is_final).expect("a final");
    assert_eq!(first_partial.segment_id, first_final.segment_id);
    assert_eq!(first_final.t_end_ms, Some(5_000));

    assert_eq!(
        statuses(&events, Channel::Them),
        vec![SttStatus::Starting, SttStatus::Running, SttStatus::Stopped]
    );
    // Nothing was fed to "You", so it produced nothing.
    assert!(f.iter().all(|s| s.channel != Channel::You));
}

#[tokio::test(flavor = "multi_thread")]
async fn frames_before_start_and_after_stop_are_ignored() {
    let (p, _events, transcript) = pipeline(Arc::new(CountingEngine {
        id: SttEngineId::WhisperLocal,
    }));
    feed(&p, Channel::You, 0, 6_000).await;
    p.start(SessionStt {
        session_id: SessionId::new(),
        t0_ms: 0,
        settings: settings(SttEngineId::WhisperLocal, false),
        channels: vec![Channel::You],
    });
    p.stop();
    assert!(!p.is_running());
    feed(&p, Channel::You, 0, 6_000).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(finals(&transcript).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn network_errors_retry_with_backoff_and_offer_local_stt() {
    let engine = Arc::new(FlakyEngine {
        code: ErrorCode::Network,
        fail_times: 2,
        calls: AtomicUsize::new(0),
    });
    let (p, events, transcript) = pipeline(engine.clone());
    p.start(SessionStt {
        session_id: SessionId::new(),
        t0_ms: 0,
        settings: settings(SttEngineId::Deepgram, true),
        channels: vec![Channel::You],
    });
    wait_for(|| statuses(&events, Channel::You).contains(&SttStatus::Running)).await;
    assert_eq!(engine.calls.load(Ordering::SeqCst), 3);
    assert_eq!(
        statuses(&events, Channel::You),
        vec![
            SttStatus::Starting,
            SttStatus::Retrying,
            SttStatus::Starting,
            SttStatus::Retrying,
            SttStatus::Starting,
            SttStatus::Running
        ]
    );
    // One user error for the failure streak, with the switch to local STT (STT-009).
    let errors: Vec<UserError> = events
        .events()
        .into_iter()
        .filter_map(|e| match e {
            CoreEvent::UserError(e) => Some(e),
            _ => None,
        })
        .collect();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].action, Some(UserAction::SwitchToLocalStt));

    p.stop();
    wait_for(|| statuses(&events, Channel::You).contains(&SttStatus::Stopped)).await;
    assert!(finals(&transcript).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn other_errors_stop_the_channel_with_a_reason() {
    let engine = Arc::new(FlakyEngine {
        code: ErrorCode::InvalidKey,
        fail_times: 1,
        calls: AtomicUsize::new(0),
    });
    let (p, events, _t) = pipeline(engine.clone());
    p.start(SessionStt {
        session_id: SessionId::new(),
        t0_ms: 0,
        settings: settings(SttEngineId::Deepgram, true),
        channels: vec![Channel::You],
    });
    wait_for(|| statuses(&events, Channel::You).contains(&SttStatus::Failed)).await;
    // Audio keeps flowing without blocking capture.
    feed(&p, Channel::You, 0, 3_000).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(engine.calls.load(Ordering::SeqCst), 1, "not retried");
    p.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_engine_is_reported() {
    let (p, events, _t) = pipeline(Arc::new(CountingEngine {
        id: SttEngineId::WhisperLocal,
    }));
    p.start(SessionStt {
        session_id: SessionId::new(),
        t0_ms: 0,
        settings: settings(SttEngineId::Groq, true),
        channels: vec![Channel::Them],
    });
    assert_eq!(statuses(&events, Channel::Them), vec![SttStatus::Failed]);
    p.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_cloud_mock_produces_transcript_through_the_pipeline() {
    let (p, _events, transcript) = pipeline(Arc::new(MockSttEngine::new(
        SttEngineId::OpenAi,
        Duration::from_millis(50),
    )));
    p.start(SessionStt {
        session_id: SessionId::new(),
        t0_ms: 0,
        settings: settings(SttEngineId::OpenAi, true),
        channels: vec![Channel::You],
    });
    wait_for(|| !finals(&transcript).is_empty()).await;
    p.stop();
}

#[test]
fn settings_choose_the_segmenter_and_config() {
    let mut s = settings(SttEngineId::WhisperLocal, true);
    s.vad_silence_ms = 900;
    assert_eq!(
        segmenter_spec(&s),
        SegmenterSpec::Vad(VadConfig::with_silence_ms(900))
    );
    s.vad_enabled = false;
    assert_eq!(
        segmenter_spec(&s),
        SegmenterSpec::Fixed(FixedWindowConfig::default())
    );
    s.engine = SttEngineId::Deepgram;
    assert_eq!(segmenter_spec(&s), SegmenterSpec::Passthrough);

    let mut s = SttSettings {
        threads: Some(4),
        cloud_model: Some("nova-3".into()),
        ..Default::default()
    };
    assert_eq!(stt_config(&s).model.as_deref(), Some("base.en-q5"));
    assert_eq!(stt_config(&s).threads, Some(4));
    s.engine = SttEngineId::Deepgram;
    assert_eq!(stt_config(&s).model.as_deref(), Some("nova-3"));
}
