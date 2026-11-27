//! B4-07 and B4-08: the Assistant with a scripted model backend and a mock
//! `ScreenSource`, for every mode, the cancel rule, threads, the vision check, the
//! setup prompt, exchange recording and the Say guard (MOD-001..006, CTX-008, LLM-005,
//! LLM-006, LLM-010, HKY-004).

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures_util::stream::{self, BoxStream, StreamExt};
use tokio_util::sync::CancellationToken;
use veilr_context::builder::PersonalContext;
use veilr_context::tokens::CountedText;
use veilr_context::{
    say_guard_message, AssistantParts, ChatBackend, ExchangeRecorder, PersonalSource,
    TranscriptStore, VeilrAssistant,
};
use veilr_contract::mock::{CollectingResponseSink, MockScreenSource, MockSettingsService};
use veilr_contract::{
    AiRunRequest, Assistant, CaptureOpts, CapturedImage, Channel, ErrorCode, Exchange,
    ExchangeStatus, ImageFormat, Mode, ProviderConfig, ProviderKind, ResponseEvent, ScreenSource,
    SessionId, Settings, SettingsSection, ThreadId, Tier, UserAction, UserError,
};
use veilr_llm::{ChatDelta, ChatRequest, ContentPart, LlmError, Role};

// ---------------------------------------------------------------------------------------
// Test doubles
// ---------------------------------------------------------------------------------------

#[derive(Clone)]
enum Script {
    /// Stream these deltas, a millisecond apart.
    Answer(Vec<ChatDelta>),
    /// Never answer (until cancelled).
    Hang,
    /// Refuse before streaming.
    Refuse(UserError),
    /// Fail mid-stream after one delta.
    BreakAfterHello,
}

fn answer(text: &[&str], usage: Option<(u32, u32)>) -> Script {
    let mut d: Vec<ChatDelta> = text
        .iter()
        .map(|t| ChatDelta::Text(t.to_string()))
        .collect();
    if let Some((i, o)) = usage {
        d.push(ChatDelta::Usage {
            input_tokens: i,
            output_tokens: o,
        });
    }
    d.push(ChatDelta::Done);
    Script::Answer(d)
}

/// Plays one script per call (the last one repeats) and records every request.
struct ScriptedBackend {
    scripts: Mutex<VecDeque<Script>>,
    calls: Mutex<Vec<(Tier, ChatRequest)>>,
}

impl ScriptedBackend {
    fn new(scripts: Vec<Script>) -> Arc<Self> {
        Arc::new(Self {
            scripts: Mutex::new(scripts.into()),
            calls: Mutex::new(Vec::new()),
        })
    }

    fn calls(&self) -> Vec<(Tier, ChatRequest)> {
        self.calls.lock().unwrap().clone()
    }
}

#[async_trait]
impl ChatBackend for ScriptedBackend {
    async fn stream(
        &self,
        tier: Tier,
        req: ChatRequest,
        _cancel: CancellationToken,
    ) -> Result<BoxStream<'static, Result<ChatDelta, LlmError>>, UserError> {
        self.calls.lock().unwrap().push((tier, req));
        let script = {
            let mut q = self.scripts.lock().unwrap();
            if q.len() > 1 {
                q.pop_front().unwrap()
            } else {
                q.front().cloned().unwrap()
            }
        };
        match script {
            Script::Answer(items) => Ok(stream::iter(items)
                .then(|d| async move {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                    Ok(d)
                })
                .boxed()),
            Script::Hang => Ok(stream::pending().boxed()),
            Script::Refuse(e) => Err(e),
            Script::BreakAfterHello => Ok(stream::iter(vec![
                Ok(ChatDelta::Text("Hel".into())),
                Err(LlmError::Decode("bad frame".into())),
            ])
            .boxed()),
        }
    }
}

/// `MockScreenSource` that remembers the options it was called with.
#[derive(Default)]
struct RecordingScreen {
    opts: Mutex<Vec<CaptureOpts>>,
}

#[async_trait]
impl ScreenSource for RecordingScreen {
    async fn capture(&self, opts: CaptureOpts) -> Result<CapturedImage, UserError> {
        self.opts.lock().unwrap().push(opts.clone());
        MockScreenSource.capture(opts).await
    }
}

#[derive(Default)]
struct Recorder {
    rows: Mutex<Vec<(SessionId, Exchange)>>,
}

impl ExchangeRecorder for Recorder {
    fn record(&self, session: SessionId, exchange: Exchange) {
        self.rows.lock().unwrap().push((session, exchange));
    }
}

impl Recorder {
    async fn wait_for(&self, n: usize) -> Vec<(SessionId, Exchange)> {
        for _ in 0..200 {
            let rows = self.rows.lock().unwrap().clone();
            if rows.len() >= n {
                return rows;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("expected {n} recorded exchanges");
    }
}

struct StaticPersonal {
    ctx: PersonalContext,
    session_setting: Option<bool>,
    queries: Mutex<Vec<Vec<String>>>,
}

#[async_trait]
impl PersonalSource for StaticPersonal {
    async fn context(&self, terms: &[String]) -> Result<PersonalContext, UserError> {
        self.queries.lock().unwrap().push(terms.to_vec());
        Ok(self.ctx.clone())
    }

    async fn session_override(&self, _session: SessionId) -> Option<bool> {
        self.session_setting
    }
}

// ---------------------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------------------

fn settings(fast_vision: bool, smart_vision: bool) -> Settings {
    let mut s = Settings::default();
    s.providers.push(ProviderConfig {
        id: "mock".into(),
        kind: ProviderKind::OpenaiCompat,
        name: "Mock AI".into(),
        base_url: Some("http://127.0.0.1:1/v1".into()),
        requires_key: false,
        allow_insecure_http: false,
    });
    s.tiers.fast.provider = Some("mock".into());
    s.tiers.fast.model = "fast-model".into();
    s.tiers.fast.vision = fast_vision;
    s.tiers.smart.provider = Some("mock".into());
    s.tiers.smart.model = "smart-model".into();
    s.tiers.smart.vision = smart_vision;
    s
}

struct Harness {
    assistant: VeilrAssistant,
    backend: Arc<ScriptedBackend>,
    screen: Arc<RecordingScreen>,
    recorder: Arc<Recorder>,
    session: SessionId,
}

fn harness_with(
    settings: Settings,
    scripts: Vec<Script>,
    transcript: &str,
    personal: Option<Arc<dyn PersonalSource>>,
) -> Harness {
    let session = SessionId::new();
    let store = Arc::new(TranscriptStore::new());
    store.reset(Some(session));
    if !transcript.is_empty() {
        for seg in common::fixture_segments(transcript, session) {
            store.insert(seg);
        }
    }
    let backend = ScriptedBackend::new(scripts);
    let screen = Arc::new(RecordingScreen::default());
    let recorder = Arc::new(Recorder::default());
    let assistant = VeilrAssistant::new(AssistantParts {
        settings: Arc::new(MockSettingsService::new(settings)),
        backend: backend.clone(),
        screen: screen.clone(),
        transcript: store,
        personal,
        recorder: Some(recorder.clone()),
        summaries: None,
    });
    Harness {
        assistant,
        backend,
        screen,
        recorder,
        session,
    }
}

fn harness(scripts: Vec<Script>) -> Harness {
    harness_with(settings(true, true), scripts, "standup.json", None)
}

fn ask(text: &str) -> AiRunRequest {
    AiRunRequest {
        text: Some(text.into()),
        ..AiRunRequest::new(Mode::Ask)
    }
}

async fn run(h: &Harness, req: AiRunRequest) -> Vec<ResponseEvent> {
    let sink = CollectingResponseSink::new();
    h.assistant.run(req, sink.clone()).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), sink.wait_terminal())
        .await
        .expect("the request finished")
}

fn started(events: &[ResponseEvent]) -> (Mode, Tier, String, ThreadId) {
    match &events[0] {
        ResponseEvent::Started {
            mode,
            tier,
            model,
            thread_id,
            ..
        } => (*mode, *tier, model.clone(), *thread_id),
        e => panic!("expected Started first, got {e:?}"),
    }
}

fn text_of(events: &[ResponseEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            ResponseEvent::Delta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn message_text(req: &ChatRequest, i: usize) -> String {
    req.messages[i]
        .parts
        .iter()
        .filter_map(|p| match p {
            ContentPart::Text(t) => Some(t.as_str()),
            ContentPart::Image { .. } => None,
        })
        .collect()
}

fn images_in(req: &ChatRequest) -> usize {
    req.messages
        .iter()
        .flat_map(|m| &m.parts)
        .filter(|p| matches!(p, ContentPart::Image { .. }))
        .count()
}

// ---------------------------------------------------------------------------------------
// Every mode
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn every_mode_streams_with_its_tier_context_and_screenshot() {
    let cases = [
        (AiRunRequest::new(Mode::Say), Tier::Fast, false, true),
        (AiRunRequest::new(Mode::Assist), Tier::Fast, true, true),
        (ask("What is the deadline?"), Tier::Fast, false, true),
        (AiRunRequest::new(Mode::Recap), Tier::Fast, false, true),
        (AiRunRequest::new(Mode::Code), Tier::Smart, true, false),
        (AiRunRequest::new(Mode::Notes), Tier::Smart, false, true),
    ];
    for (req, tier, screenshot, transcript) in cases {
        let mode = req.mode;
        let h = harness(vec![answer(&["Hello", " world"], Some((321, 2)))]);
        let events = run(&h, req).await;

        let (m, t, model, _) = started(&events);
        assert_eq!((m, t), (mode, tier), "{mode:?}");
        let want_model = if tier == Tier::Smart {
            "smart-model"
        } else {
            "fast-model"
        };
        assert_eq!(model, want_model);
        assert_eq!(text_of(&events), "Hello world", "{mode:?}");
        let n = events.len();
        assert_eq!(
            events[n - 2],
            ResponseEvent::Usage {
                input_tokens: 321,
                output_tokens: 2
            }
        );
        assert!(
            matches!(events[n - 1], ResponseEvent::Done { .. }),
            "{mode:?}"
        );

        let calls = h.backend.calls();
        assert_eq!(calls.len(), 1);
        let (called_tier, req) = &calls[0];
        assert_eq!(*called_tier, tier);
        assert_eq!(images_in(req), usize::from(screenshot), "{mode:?}");
        let msg = message_text(req, 0);
        assert_eq!(
            msg.contains("[00:34] Them: Great. Last thing"),
            transcript,
            "{mode:?}: {msg}"
        );
        assert_eq!(req.conversation_id, Some(h.session.to_string()));
    }
}

#[tokio::test]
async fn mode_specific_details() {
    // Recap and Notes read the whole session; Say only its window.
    let h = harness(vec![answer(&["ok"], None)]);
    run(&h, AiRunRequest::new(Mode::Recap)).await;
    assert!(message_text(&h.backend.calls()[0].1, 0).contains("[00:02] Them: Morning!"));

    // Code asks for a PNG and uses the coding language; Assist a JPEG.
    let mut s = settings(true, true);
    s.coding.language = "Rust".into();
    let h = harness_with(s, vec![answer(&["ok"], None)], "standup.json", None);
    run(&h, AiRunRequest::new(Mode::Code)).await;
    run(&h, AiRunRequest::new(Mode::Assist)).await;
    let opts = h.screen.opts.lock().unwrap().clone();
    assert_eq!(opts[0].format, ImageFormat::Png);
    assert_eq!(opts[1].format, ImageFormat::Jpeg { quality: 85 });
    assert!(h.backend.calls()[0].1.system.contains("Write code in Rust"));

    // The Code tier follows the coding setting (MOD-005).
    let mut s = settings(true, true);
    s.coding.tier = Tier::Fast;
    let h = harness_with(s, vec![answer(&["ok"], None)], "", None);
    let events = run(&h, AiRunRequest::new(Mode::Code)).await;
    assert_eq!(started(&events).1, Tier::Fast);

    // The request's tier override wins; transcript and screen toggles are honoured.
    let h = harness(vec![answer(&["ok"], None)]);
    let req = AiRunRequest {
        tier: Some(Tier::Smart),
        include_screen: Some(true),
        include_transcript: Some(false),
        ..ask("Is this right?")
    };
    let events = run(&h, req).await;
    assert_eq!(started(&events).1, Tier::Smart);
    let (_, req) = &h.backend.calls()[0];
    assert_eq!(images_in(req), 1);
    assert!(!message_text(req, 0).contains("Them:"));
    assert!(message_text(req, 0).contains("Is this right?"));
}

#[tokio::test]
async fn ask_and_follow_up_need_text() {
    let h = harness(vec![answer(&["ok"], None)]);
    let sink = CollectingResponseSink::new();
    for req in [
        AiRunRequest::new(Mode::Ask),
        ask("   "),
        AiRunRequest::new(Mode::FollowUp),
    ] {
        let e = h.assistant.run(req, sink.clone()).await.unwrap_err();
        assert!(e.message.contains("Type a question"), "{}", e.message);
    }
    assert!(h.backend.calls().is_empty());
}

// ---------------------------------------------------------------------------------------
// Threads (MOD-006)
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn follow_up_continues_the_thread_on_its_tier() {
    let h = harness(vec![
        answer(&["Friday."], None),
        answer(&["Priya checks the tax mapping."], None),
    ]);
    let first = run(
        &h,
        AiRunRequest {
            tier: Some(Tier::Smart),
            ..ask("When is the deadline?")
        },
    )
    .await;
    let (_, _, _, thread) = started(&first);

    let req = AiRunRequest {
        thread_id: Some(thread),
        ..AiRunRequest {
            text: Some("And who checks the taxes?".into()),
            ..AiRunRequest::new(Mode::FollowUp)
        }
    };
    let second = run(&h, req).await;
    let (mode, tier, _, thread2) = started(&second);
    assert_eq!((mode, tier, thread2), (Mode::FollowUp, Tier::Smart, thread));

    let (_, req) = &h.backend.calls()[1];
    assert_eq!(req.messages.len(), 3);
    assert_eq!(req.messages[0].role, Role::User);
    assert!(message_text(req, 0).contains("When is the deadline?"));
    assert_eq!(req.messages[1].role, Role::Assistant);
    assert_eq!(message_text(req, 1), "Friday.");
    assert!(message_text(req, 2).contains("And who checks the taxes?"));
    assert!(req.system.contains("following up"));
    assert_eq!(req.conversation_id, Some(thread.to_string()));

    // An unknown thread starts over as a plain question, keeping the id.
    let stranger = ThreadId::new();
    let req = AiRunRequest {
        thread_id: Some(stranger),
        ..ask("Anything else?")
    };
    let third = run(&h, req).await;
    let (mode, _, _, t) = started(&third);
    assert_eq!((mode, t), (Mode::Ask, stranger));
    assert_eq!(h.backend.calls()[2].1.messages.len(), 1);
}

#[tokio::test]
async fn follow_up_on_a_tier_without_vision_drops_old_screenshots() {
    let h = harness_with(
        settings(false, true),
        vec![answer(&["Looks fine."], None)],
        "",
        None,
    );
    let first = run(
        &h,
        AiRunRequest {
            tier: Some(Tier::Smart),
            ..AiRunRequest::new(Mode::Assist)
        },
    )
    .await;
    let thread = started(&first).3;
    let req = AiRunRequest {
        thread_id: Some(thread),
        tier: Some(Tier::Fast),
        ..ask("Shorter please")
    };
    run(&h, req).await;
    let calls = h.backend.calls();
    assert_eq!(images_in(&calls[0].1), 1);
    assert_eq!(images_in(&calls[1].1), 0);
}

// ---------------------------------------------------------------------------------------
// One request per panel (LLM-005) and cancel (LLM-004)
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn a_new_request_cancels_the_running_one() {
    let h = harness(vec![Script::Hang]);
    let a = CollectingResponseSink::new();
    h.assistant
        .run(AiRunRequest::new(Mode::Say), a.clone())
        .await
        .unwrap();
    let b = CollectingResponseSink::new();
    let b_id = h.assistant.run(ask("Next?"), b.clone()).await.unwrap();

    let a_events = tokio::time::timeout(Duration::from_millis(500), a.wait_terminal())
        .await
        .unwrap();
    assert_eq!(a_events.last(), Some(&ResponseEvent::Cancelled));
    assert!(
        b.events().iter().all(|e| !e.is_terminal()),
        "b keeps running"
    );
    h.assistant.cancel(b_id);
    let b_events = tokio::time::timeout(Duration::from_millis(500), b.wait_terminal())
        .await
        .unwrap();
    assert_eq!(b_events.last(), Some(&ResponseEvent::Cancelled));
}

#[tokio::test]
async fn a_follow_up_in_the_same_thread_does_not_cancel() {
    let h = harness(vec![answer(&["First."], None), Script::Hang]);
    let thread = started(&run(&h, ask("Start")).await).3;
    let follow = |text: &str| AiRunRequest {
        thread_id: Some(thread),
        text: Some(text.into()),
        ..AiRunRequest::new(Mode::FollowUp)
    };
    let one = CollectingResponseSink::new();
    let one_id = h.assistant.run(follow("one"), one.clone()).await.unwrap();
    let two = CollectingResponseSink::new();
    let two_id = h.assistant.run(follow("two"), two.clone()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(
        one.events().iter().all(|e| !e.is_terminal()),
        "one still runs"
    );
    assert_eq!(h.assistant.running(), 2);

    // A new, unrelated request cancels the panel's current one.
    let three = CollectingResponseSink::new();
    let three_id = h.assistant.run(ask("other"), three.clone()).await.unwrap();
    let two_events = tokio::time::timeout(Duration::from_millis(500), two.wait_terminal())
        .await
        .unwrap();
    assert_eq!(two_events.last(), Some(&ResponseEvent::Cancelled));
    for id in [one_id, two_id, three_id] {
        h.assistant.cancel(id);
    }
    one.wait_terminal().await;
    three.wait_terminal().await;
}

#[tokio::test]
async fn cancel_stops_within_200_ms_and_is_recorded() {
    let h = harness(vec![Script::Hang]);
    let sink = CollectingResponseSink::new();
    let id = h
        .assistant
        .run(ask("Long one"), sink.clone())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(20)).await;
    let t = std::time::Instant::now();
    h.assistant.cancel(id);
    let events = tokio::time::timeout(Duration::from_millis(200), sink.wait_terminal())
        .await
        .expect("cancelled within 200 ms");
    assert!(t.elapsed() < Duration::from_millis(200));
    assert_eq!(events.last(), Some(&ResponseEvent::Cancelled));
    let rows = h.recorder.wait_for(1).await;
    assert_eq!(rows[0].1.status, ExchangeStatus::Cancelled);
    assert_eq!(h.assistant.running(), 0);
    // Cancelling something finished is harmless.
    h.assistant.cancel(id);
}

// ---------------------------------------------------------------------------------------
// Vision check (CTX-008) and setup prompt (HKY-004)
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn screenshots_need_a_vision_model() {
    let sink = CollectingResponseSink::new();

    // Fast can't see, Smart can: offer to switch.
    let h = harness_with(settings(false, true), vec![answer(&["ok"], None)], "", None);
    let e = h
        .assistant
        .run(AiRunRequest::new(Mode::Assist), sink.clone())
        .await
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::VisionUnsupported);
    assert_eq!(e.action, Some(UserAction::SwitchTier { tier: Tier::Smart }));
    assert!(e.message.contains("fast-model"), "{}", e.message);
    assert!(
        e.message.contains("without the screenshot"),
        "{}",
        e.message
    );
    assert!(h.screen.opts.lock().unwrap().is_empty(), "nothing captured");
    assert!(h.backend.calls().is_empty());

    // The panel's three answers: switch tier, send text only, or cancel (do nothing).
    let events = run(
        &h,
        AiRunRequest {
            tier: Some(Tier::Smart),
            ..AiRunRequest::new(Mode::Assist)
        },
    )
    .await;
    assert_eq!(started(&events).1, Tier::Smart);
    let events = run(
        &h,
        AiRunRequest {
            include_screen: Some(false),
            ..AiRunRequest::new(Mode::Assist)
        },
    )
    .await;
    assert_eq!(started(&events).1, Tier::Fast);
    let calls = h.backend.calls();
    assert_eq!(images_in(&calls[0].1), 1);
    assert_eq!(images_in(&calls[1].1), 0);

    // Neither tier can see: offer text only.
    let h = harness_with(
        settings(false, false),
        vec![answer(&["ok"], None)],
        "",
        None,
    );
    let e = h
        .assistant
        .run(AiRunRequest::new(Mode::Code), sink.clone())
        .await
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::VisionUnsupported);
    assert_eq!(e.action, Some(UserAction::SendWithoutScreenshot));
}

#[tokio::test]
async fn nothing_configured_shows_the_setup_prompt() {
    let sink = CollectingResponseSink::new();
    let h = harness_with(Settings::default(), vec![answer(&["ok"], None)], "", None);
    let e = h
        .assistant
        .run(AiRunRequest::new(Mode::Say), sink.clone())
        .await
        .unwrap_err();
    assert_eq!(e, UserError::not_configured());

    let mut s = settings(true, true);
    s.tiers.smart.model.clear();
    let h = harness_with(s, vec![answer(&["ok"], None)], "", None);
    let e = h
        .assistant
        .run(AiRunRequest::new(Mode::Code), sink.clone())
        .await
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::NotConfigured);
    assert_eq!(
        e.action,
        Some(UserAction::OpenSettings {
            section: Some(SettingsSection::Models)
        })
    );
    assert!(e.message.contains("Smart tier"));
}

// ---------------------------------------------------------------------------------------
// Errors and exchange records (LLM-010)
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn exchanges_are_recorded_with_tokens_and_latencies() {
    let h = harness(vec![
        answer(&["Friday", " works."], Some((500, 3))),
        answer(&["No usage reported."], None),
    ]);
    run(&h, ask("Deadline?")).await;
    run(&h, ask("Again?")).await;
    let rows = h.recorder.wait_for(2).await;

    let (session, ex) = &rows[0];
    assert_eq!(*session, h.session);
    assert_eq!(ex.status, ExchangeStatus::Done);
    assert_eq!((ex.mode, ex.tier), (Mode::Ask, Tier::Fast));
    assert_eq!(
        (ex.provider.as_str(), ex.model.as_str()),
        ("mock", "fast-model")
    );
    assert_eq!(ex.user_text.as_deref(), Some("Deadline?"));
    assert_eq!(ex.response_text, "Friday works.");
    assert_eq!((ex.input_tokens, ex.output_tokens), (Some(500), Some(3)));
    let (first, total) = (ex.first_token_ms.unwrap(), ex.total_ms.unwrap());
    assert!(first <= total);

    // Without provider usage, our estimates are recorded.
    let ex = &rows[1].1;
    assert!(ex.input_tokens.unwrap() > 100);
    assert!((3..=8).contains(&ex.output_tokens.unwrap()));
}

#[tokio::test]
async fn provider_errors_become_error_events_and_records() {
    let refused = UserError::new(ErrorCode::InvalidKey, "Your Mock AI key was rejected.");
    let h = harness(vec![
        Script::Refuse(refused.clone()),
        Script::BreakAfterHello,
    ]);

    let events = run(&h, ask("one")).await;
    assert_eq!(
        events.last(),
        Some(&ResponseEvent::Error {
            code: ErrorCode::InvalidKey,
            message: refused.message.clone()
        })
    );
    let events = run(&h, ask("two")).await;
    assert_eq!(text_of(&events), "Hel");
    assert!(matches!(events.last(), Some(ResponseEvent::Error { .. })));

    let rows = h.recorder.wait_for(2).await;
    assert_eq!(rows[0].1.status, ExchangeStatus::Error);
    assert_eq!(rows[0].1.error_code, Some(ErrorCode::InvalidKey));
    assert_eq!(rows[1].1.response_text, "Hel");
}

#[tokio::test]
async fn no_session_means_nothing_is_recorded() {
    let backend = ScriptedBackend::new(vec![answer(&["ok"], None)]);
    let recorder = Arc::new(Recorder::default());
    let assistant = VeilrAssistant::new(AssistantParts {
        settings: Arc::new(MockSettingsService::new(settings(true, true))),
        backend,
        screen: Arc::new(MockScreenSource),
        transcript: Arc::new(TranscriptStore::new()),
        personal: None,
        recorder: Some(recorder.clone()),
        summaries: None,
    });
    let sink = CollectingResponseSink::new();
    assistant.run(ask("hi"), sink.clone()).await.unwrap();
    sink.wait_terminal().await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(recorder.rows.lock().unwrap().is_empty());
}

// ---------------------------------------------------------------------------------------
// Personal context (PCX-005..007)
// ---------------------------------------------------------------------------------------

fn personal(session_setting: Option<bool>) -> Arc<StaticPersonal> {
    Arc::new(StaticPersonal {
        ctx: PersonalContext {
            profile: Some(CountedText::new("PROFILE-MARKER: I run the billing team.")),
            resume: Some(CountedText::new(
                "RESUME-MARKER: ten years of payments work.",
            )),
            chunks: vec![veilr_context::ReferenceChunk {
                source: "runbook.md".into(),
                text: "CHUNK-MARKER: retry with backoff.".into(),
            }],
        },
        session_setting,
        queries: Mutex::new(Vec::new()),
    })
}

#[tokio::test]
async fn personal_context_goes_to_say_ask_and_assist_only() {
    let p = personal(None);
    let h = harness_with(
        settings(true, true),
        vec![answer(&["ok"], None)],
        "standup.json",
        Some(p.clone()),
    );
    for req in [
        AiRunRequest::new(Mode::Say),
        ask("How do retries work?"),
        AiRunRequest::new(Mode::Assist),
        AiRunRequest::new(Mode::Recap),
        AiRunRequest::new(Mode::Code),
    ] {
        run(&h, req).await;
    }
    let calls = h.backend.calls();
    for (i, want) in [true, true, true, false, false].into_iter().enumerate() {
        let sys = &calls[i].1.system;
        for marker in ["PROFILE-MARKER", "RESUME-MARKER", "CHUNK-MARKER"] {
            assert_eq!(sys.contains(marker), want, "call {i}: {marker}");
        }
    }
    // The chunk query uses the question first, then the transcript.
    let queries = p.queries.lock().unwrap().clone();
    assert_eq!(queries.len(), 3);
    assert_eq!(&queries[1][..2], ["retries", "work"]);
    assert!(
        queries[0].contains(&"payment".to_string()),
        "{:?}",
        queries[0]
    );
}

#[tokio::test]
async fn personal_context_follows_the_global_toggle_and_session_override() {
    let cases = [
        (true, None, true),
        (false, None, false),
        (true, Some(false), false),
        (false, Some(true), true),
    ];
    for (global, session, want) in cases {
        let mut s = settings(true, true);
        s.personal.enabled = global;
        let h = harness_with(
            s,
            vec![answer(&["ok"], None)],
            "standup.json",
            Some(personal(session)),
        );
        run(&h, AiRunRequest::new(Mode::Say)).await;
        let sys = &h.backend.calls()[0].1.system;
        assert_eq!(
            sys.contains("PROFILE-MARKER"),
            want,
            "global {global}, session {session:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------
// B4-08: the Say guard (MOD-001)
// ---------------------------------------------------------------------------------------

fn you_only(store: &TranscriptStore, session: SessionId) {
    for (t, text) in [
        (1_000, "Okay, can everyone hear me?"),
        (5_000, "I'll share my screen in a second."),
    ] {
        store.insert(common::segment(session, t, Channel::You, text));
    }
}

#[tokio::test]
async fn say_with_only_you_speech_says_so_instead_of_guessing() {
    let h = harness_with(
        settings(true, true),
        vec![answer(&["guess"], None)],
        "",
        None,
    );
    // Fill the harness's transcript with "You" lines only.
    let session = h.session;
    let store = Arc::new(TranscriptStore::new());
    store.reset(Some(session));
    you_only(&store, session);
    let assistant = VeilrAssistant::new(AssistantParts {
        settings: Arc::new(MockSettingsService::new(settings(true, true))),
        backend: h.backend.clone(),
        screen: Arc::new(MockScreenSource),
        transcript: store,
        personal: None,
        recorder: Some(h.recorder.clone()),
        summaries: None,
    });

    let sink = CollectingResponseSink::new();
    assistant
        .run(AiRunRequest::new(Mode::Say), sink.clone())
        .await
        .unwrap();
    let events = sink.wait_terminal().await;
    assert!(matches!(
        events[0],
        ResponseEvent::Started {
            mode: Mode::Say,
            ..
        }
    ));
    assert_eq!(text_of(&events), say_guard_message(90, true));
    assert!(text_of(&events).contains("haven't heard the other person"));
    assert!(matches!(events.last(), Some(ResponseEvent::Done { .. })));
    assert!(
        h.backend.calls().is_empty(),
        "the model is not asked to guess"
    );
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(h.recorder.rows.lock().unwrap().is_empty());

    // Ask still works on the same transcript.
    let sink = CollectingResponseSink::new();
    assistant
        .run(ask("What did I say?"), sink.clone())
        .await
        .unwrap();
    assert_eq!(text_of(&sink.wait_terminal().await), "guess");
}

#[tokio::test]
async fn say_guard_covers_an_empty_or_excluded_transcript() {
    let h = harness_with(
        settings(true, true),
        vec![answer(&["guess"], None)],
        "",
        None,
    );
    let events = run(&h, AiRunRequest::new(Mode::Say)).await;
    assert_eq!(text_of(&events), say_guard_message(90, true));

    let h = harness(vec![answer(&["guess"], None)]);
    let events = run(
        &h,
        AiRunRequest {
            include_transcript: Some(false),
            ..AiRunRequest::new(Mode::Say)
        },
    )
    .await;
    assert_eq!(text_of(&events), say_guard_message(90, false));
    assert!(h.backend.calls().is_empty());

    // With "Them" speech in the window, Say asks the model as usual.
    let events = run(&h, AiRunRequest::new(Mode::Say)).await;
    assert_eq!(text_of(&events), "guess");
}

#[tokio::test]
async fn say_guard_ignores_them_speech_outside_the_window() {
    let mut s = settings(true, true);
    s.context.say_window_sec = 10;
    let h = harness_with(s.clone(), vec![answer(&["guess"], None)], "", None);
    let store = Arc::new(TranscriptStore::new());
    store.reset(Some(h.session));
    store.insert(common::segment(
        h.session,
        0,
        Channel::Them,
        "Any questions?",
    ));
    you_only(&store, h.session);
    store.insert(common::segment(
        h.session,
        30_000,
        Channel::You,
        "Still there?",
    ));
    let assistant = VeilrAssistant::new(AssistantParts {
        settings: Arc::new(MockSettingsService::new(s)),
        backend: h.backend.clone(),
        screen: Arc::new(MockScreenSource),
        transcript: store,
        personal: None,
        recorder: None,
        summaries: None,
    });
    let sink = CollectingResponseSink::new();
    assistant
        .run(AiRunRequest::new(Mode::Say), sink.clone())
        .await
        .unwrap();
    assert_eq!(
        text_of(&sink.wait_terminal().await),
        say_guard_message(10, true)
    );
}
