//! B5-01, B5-03..B5-06: the session service over a real SQLite store with a scripted
//! model: lifecycle and heartbeat, rolling summaries on a 60-minute session, notes
//! (including failure and regenerate), library, export, retention and delete all data
//! (SES-001..009, CTX-004, F-MM-01..07). Crash recovery is in `recovery.rs`.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures_util::stream::{self, BoxStream, StreamExt};
use tokio_util::sync::CancellationToken;
use veilr_context::session::KNOWN_KEY_ACCOUNTS;
use veilr_context::summaries::NOTHING_SAID_SUMMARY;
use veilr_context::tokens;
use veilr_context::{
    AssistantParts, ChatBackend, DataPaths, LiveTranscript, SessionParts, SessionTiming,
    TranscriptStore, VeilrAssistant, VeilrSessionService,
};
use veilr_contract::mock::{
    CollectingResponseSink, MockScreenSource, MockSecretsService, MockSettingsService,
    RecordingEventSink,
};
use veilr_contract::{
    AiRunRequest, Assistant, Channel, CoreEvent, ErrorCode, ExportFormat, ExportOpts, Mode,
    ProviderConfig, ProviderKind, SecretsService, Segment, SegmentId, SessionId, SessionService,
    SessionStatus, Settings, SettingsService, SttEngineId, Tier, TranscriptEvent, TranscriptSink,
    UserError,
};
use veilr_llm::{ChatDelta, ChatRequest, ContentPart, LlmError};
use veilr_store::sessions;
use veilr_store::Store;

// ---------------------------------------------------------------------------------------
// Test doubles
// ---------------------------------------------------------------------------------------

/// Answers by the task in the system prompt, and records every request.
#[derive(Default)]
struct PromptBackend {
    fail_notes: AtomicBool,
    calls: Mutex<Vec<(Tier, ChatRequest)>>,
}

impl PromptBackend {
    fn calls(&self) -> Vec<(Tier, ChatRequest)> {
        self.calls.lock().unwrap().clone()
    }

    fn calls_for(&self, task: &str) -> Vec<(Tier, ChatRequest)> {
        self.calls()
            .into_iter()
            .filter(|(_, r)| r.system.contains(task))
            .collect()
    }
}

const SUMMARY_TASK: &str = "Task: summarise one part";
const NOTES_TASK: &str = "Task: write meeting notes";
const TITLE_TASK: &str = "Task: suggest a title";
const RECAP_TASK: &str = "Task: recap the conversation";

const NOTES_MD: &str = "## Summary\nThe team agreed the Q3 budget with Acme.\n\n## Key points\n- Budget agreed\n\n## Decisions\n- Ship Friday\n\n## Action items\n- You: send the summary\n\n## Follow-ups\nNone recorded.";

#[async_trait]
impl ChatBackend for PromptBackend {
    async fn stream(
        &self,
        tier: Tier,
        req: ChatRequest,
        _cancel: CancellationToken,
    ) -> Result<BoxStream<'static, Result<ChatDelta, LlmError>>, UserError> {
        let system = req.system.clone();
        self.calls.lock().unwrap().push((tier, req));
        let text = if system.contains(SUMMARY_TASK) {
            "- They discussed this part of the plan.".to_string()
        } else if system.contains(NOTES_TASK) {
            if self.fail_notes.load(Ordering::SeqCst) {
                return Err(UserError::new(
                    ErrorCode::RateLimited,
                    "Mock AI is rate limiting requests. Wait a minute and try again.",
                ));
            }
            NOTES_MD.to_string()
        } else if system.contains(TITLE_TASK) {
            "\"Q3 budget with Acme.\"".to_string()
        } else {
            "ok".to_string()
        };
        Ok(stream::iter(vec![Ok(ChatDelta::Text(text)), Ok(ChatDelta::Done)]).boxed())
    }
}

fn settings() -> Settings {
    let mut s = Settings::default();
    s.providers.push(ProviderConfig {
        id: "openai_compat:mock".into(),
        kind: ProviderKind::OpenaiCompat,
        name: "Mock AI".into(),
        base_url: Some("http://127.0.0.1:1/v1".into()),
        requires_key: true,
        allow_insecure_http: false,
    });
    for t in [&mut s.tiers.fast, &mut s.tiers.smart] {
        t.provider = Some("openai_compat:mock".into());
    }
    s.tiers.fast.model = "fast-model".into();
    s.tiers.smart.model = "smart-model".into();
    s
}

struct Harness {
    _dir: tempfile::TempDir,
    dir: std::path::PathBuf,
    store: Store,
    service: VeilrSessionService,
    backend: Arc<PromptBackend>,
    events: Arc<RecordingEventSink>,
    settings: Arc<MockSettingsService>,
    secrets: Arc<MockSecretsService>,
    transcript: Arc<TranscriptStore>,
}

fn timing() -> SessionTiming {
    SessionTiming {
        heartbeat: Duration::from_millis(40),
        summary_check: Duration::from_millis(10),
        ..SessionTiming::default()
    }
}

async fn harness_with(s: Settings, prepare: impl FnOnce(&Store)) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_path_buf();
    let events = RecordingEventSink::new();
    let store = Store::open(&path.join("data"), events.clone()).unwrap();
    // `prepare` uses the blocking writer API.
    tokio::task::block_in_place(|| prepare(&store));
    let backend = Arc::new(PromptBackend::default());
    let settings = Arc::new(MockSettingsService::new(s));
    let secrets = Arc::new(MockSecretsService::default());
    let transcript = Arc::new(TranscriptStore::new());
    let service = VeilrSessionService::open(SessionParts {
        store: store.clone(),
        settings: settings.clone(),
        secrets: secrets.clone(),
        backend: backend.clone(),
        events: events.clone(),
        transcript: transcript.clone(),
        paths: DataPaths {
            export_dir: path.join("Documents"),
            logs_dir: Some(path.join("logs")),
            models_dir: Some(path.join("data").join("models")),
        },
        timing: timing(),
    })
    .await
    .unwrap();
    Harness {
        _dir: dir,
        dir: path,
        store,
        service,
        backend,
        events,
        settings,
        secrets,
        transcript,
    }
}

async fn harness() -> Harness {
    harness_with(settings(), |_| {}).await
}

/// Waits up to 5 s for an event matching `f`.
async fn wait_event(events: &RecordingEventSink, f: impl Fn(&CoreEvent) -> bool) -> CoreEvent {
    for _ in 0..500 {
        if let Some(e) = events.events().into_iter().find(|e| f(e)) {
            return e;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("event not emitted; got {:?}", events.events());
}

fn notes_ready(id: SessionId) -> impl Fn(&CoreEvent) -> bool {
    move |e| matches!(e, CoreEvent::NotesReady(n) if n.session_id == id)
}

fn seg(session: SessionId, t_ms: u64, channel: Channel, text: &str) -> Segment {
    Segment {
        id: SegmentId::new(),
        session_id: session,
        channel,
        t_start_ms: t_ms,
        t_end_ms: t_ms + 3_000,
        text: text.into(),
        engine: SttEngineId::Deepgram,
        is_echo: false,
    }
}

/// A dense 60-minute two-person call: a ~40-word line every 4 s.
fn sixty_minutes(session: SessionId) -> Vec<Segment> {
    (0..900u64)
        .map(|i| {
            // The two sides say different things, so echo detection leaves them alone.
            let (ch, text) = if i % 2 == 0 {
                (
                    Channel::Them,
                    format!(
                        "Line {i}: about the rollout plan we covered budget numbers, the \
                         vendor contract, staffing for the next sprint, the open risks on \
                         the data migration, and who follows up with the client on the \
                         revised timeline before the review on Thursday."
                    ),
                )
            } else {
                (
                    Channel::You,
                    format!(
                        "Line {i}: right, I think marketing should own the launch email, \
                         finance can sign off once legal reviews clause seven, and I'll \
                         book a room so engineering demos the dashboard prototype to \
                         everyone early next week."
                    ),
                )
            };
            seg(session, i * 4_000, ch, &text)
        })
        .collect()
}

fn request_text(r: &ChatRequest) -> String {
    r.messages
        .iter()
        .flat_map(|m| m.parts.iter())
        .filter_map(|p| match p {
            ContentPart::Text(t) => Some(t.as_str()),
            ContentPart::Image { .. } => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn estimated_tokens(r: &ChatRequest) -> usize {
    tokens::count(&r.system) + tokens::count(&request_text(r)) + 8 * r.messages.len()
}

// ---------------------------------------------------------------------------------------
// B5-01: lifecycle and heartbeat
// ---------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn lifecycle_default_title_and_heartbeat() {
    let h = harness().await;
    assert!(h.service.active().await.is_none());
    let s = h.service.start(None, SttEngineId::Deepgram).await.unwrap();
    assert_eq!(s.status, SessionStatus::Active);
    // `Session dd Mon yyyy HH:mm` (SES-006).
    let t = s.title.strip_prefix("Session ").unwrap();
    let parts: Vec<&str> = t.split(' ').collect();
    assert_eq!(parts.len(), 4, "{}", s.title);
    assert_eq!(parts[0].len(), 2);
    assert_eq!(parts[1].len(), 3);
    assert_eq!(parts[2].len(), 4);
    assert_eq!(parts[3].len(), 5);
    assert!(s.personal_context_on);

    // Starting again returns the running session.
    let again = h
        .service
        .start(Some("Other".into()), SttEngineId::Groq)
        .await
        .unwrap();
    assert_eq!(again.id, s.id);
    assert_eq!(h.service.active().await.unwrap().id, s.id);
    assert_eq!(h.transcript.session(), Some(s.id));
    wait_event(
        &h.events,
        |e| matches!(e, CoreEvent::Session(Some(x)) if x.id == s.id),
    )
    .await;

    // The heartbeat moves forward while active (SES-002).
    let id = s.id;
    let first = h
        .store
        .reader()
        .map(|c| sessions::heartbeat_at(&c, id).unwrap().unwrap())
        .unwrap();
    tokio::time::sleep(Duration::from_millis(250)).await;
    let later = h
        .store
        .reader()
        .map(|c| sessions::heartbeat_at(&c, id).unwrap().unwrap())
        .unwrap();
    assert!(later > first, "{later} should be after {first}");
    assert!(h.service.active().await.unwrap().duration_ms >= 200);

    let ended = h.service.end(id).await.unwrap();
    assert_eq!(ended.status, SessionStatus::Ended);
    assert!(ended.ended_at.is_some());
    assert!(h.service.active().await.is_none());
    assert_eq!(h.transcript.session(), None);
    wait_event(&h.events, |e| matches!(e, CoreEvent::Session(None))).await;

    // No more heartbeats after the end.
    let at_end = h
        .store
        .reader()
        .map(|c| sessions::heartbeat_at(&c, id).unwrap().unwrap())
        .unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    let after = h
        .store
        .reader()
        .map(|c| sessions::heartbeat_at(&c, id).unwrap().unwrap())
        .unwrap();
    assert_eq!(at_end, after);

    // Ending twice is harmless.
    assert_eq!(
        h.service.end(id).await.unwrap().status,
        SessionStatus::Ended
    );
    // A typed title is used as given (trimmed).
    let named = h
        .service
        .start(Some("  Weekly   sync ".into()), SttEngineId::WhisperLocal)
        .await
        .unwrap();
    assert_eq!(named.title, "Weekly sync");
    assert_eq!(
        h.service.end(SessionId::new()).await.unwrap_err().code,
        ErrorCode::Storage
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn transcript_is_on_disk_when_the_session_ends() {
    let h = harness().await;
    let s = h.service.start(None, SttEngineId::Deepgram).await.unwrap();
    let live = LiveTranscript::new(
        h.transcript.clone(),
        Some(Arc::new(h.store.writer().clone())),
    );
    for i in 0..20 {
        live.push(TranscriptEvent::Final(seg(
            s.id,
            i * 1000,
            Channel::Them,
            "hello there",
        )));
    }
    h.service.end(s.id).await.unwrap();
    let d = h.service.get(s.id).await.unwrap();
    assert_eq!(d.segments.len(), 20);
}

// ---------------------------------------------------------------------------------------
// B5-04: notes
// ---------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn notes_generate_on_end_with_a_suggested_title() {
    let h = harness().await;
    let s = h.service.start(None, SttEngineId::Deepgram).await.unwrap();
    let live = LiveTranscript::new(
        h.transcript.clone(),
        Some(Arc::new(h.store.writer().clone())),
    );
    live.push(TranscriptEvent::Final(seg(
        s.id,
        0,
        Channel::Them,
        "Can we agree the Q3 budget?",
    )));
    live.push(TranscriptEvent::Final(seg(
        s.id,
        4_000,
        Channel::You,
        "Yes, ship Friday.",
    )));
    h.service.end(s.id).await.unwrap();
    wait_event(&h.events, notes_ready(s.id)).await;

    let d = h.service.get(s.id).await.unwrap();
    let notes = d.notes.unwrap();
    assert_eq!(notes.markdown, NOTES_MD);
    assert_eq!(notes.model, "smart-model");
    assert_eq!(
        notes.suggested_title.as_deref(),
        Some("Q3 budget with Acme")
    );
    assert_eq!(
        d.summary.summary_line.as_deref(),
        Some("The team agreed the Q3 budget with Acme.")
    );
    // The default title stays until the user accepts the suggestion.
    assert!(d.summary.title.starts_with("Session "));

    // Notes ran on the Smart tier with the whole transcript; the title on Fast.
    let n = h.backend.calls_for(NOTES_TASK);
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].0, Tier::Smart);
    assert!(request_text(&n[0].1).contains("[00:04] You: Yes, ship Friday."));
    assert_eq!(h.backend.calls_for(TITLE_TASK)[0].0, Tier::Fast);
    assert!(!h.service.notes_in_progress(s.id));
}

#[tokio::test(flavor = "multi_thread")]
async fn notes_apply_word_corrections_to_transcript_notes_and_title() {
    let mut st = settings();
    st.stt.corrections = vec![veilr_contract::WordCorrection {
        correct: "ACME".into(),
        heard_as: vec!["acme".into(), "ack me".into()],
    }];
    let h = harness_with(st, |_| {}).await;
    let s = h.service.start(None, SttEngineId::Deepgram).await.unwrap();
    let live = LiveTranscript::new(
        h.transcript.clone(),
        Some(Arc::new(h.store.writer().clone())),
    );
    live.push(TranscriptEvent::Final(seg(
        s.id,
        0,
        Channel::Them,
        "Can Ack Me agree the Q3 budget?",
    )));
    h.service.end(s.id).await.unwrap();
    wait_event(&h.events, notes_ready(s.id)).await;

    // The model reads the corrected transcript and the glossary.
    let n = h.backend.calls_for(NOTES_TASK);
    assert_eq!(n.len(), 1);
    assert!(
        request_text(&n[0].1).contains("[00:00] Them: Can ACME agree the Q3 budget?"),
        "{}",
        request_text(&n[0].1)
    );
    assert!(n[0].1.system.contains("# Spelling of names and terms"));
    assert!(n[0].1.system.contains(
        "
- ACME"
    ));

    // The model wrote "Acme"; the stored notes and title use the user's spelling.
    let d = h.service.get(s.id).await.unwrap();
    let notes = d.notes.unwrap();
    assert_eq!(notes.markdown, NOTES_MD.replace("Acme", "ACME"));
    assert_eq!(
        notes.suggested_title.as_deref(),
        Some("Q3 budget with ACME")
    );
    // The stored transcript itself is unchanged.
    assert_eq!(d.segments[0].text, "Can Ack Me agree the Q3 budget?");
}

#[tokio::test(flavor = "multi_thread")]
async fn session_still_ends_when_notes_fail_and_regenerate_works() {
    let h = harness().await;
    h.backend.fail_notes.store(true, Ordering::SeqCst);
    let s = h.service.start(None, SttEngineId::Deepgram).await.unwrap();
    let live = LiveTranscript::new(
        h.transcript.clone(),
        Some(Arc::new(h.store.writer().clone())),
    );
    live.push(TranscriptEvent::Final(seg(
        s.id,
        0,
        Channel::Them,
        "Budget?",
    )));

    // Regenerating isn't possible while the session runs.
    assert!(h.service.regenerate_notes(s.id).await.is_err());

    let ended = h.service.end(s.id).await.unwrap();
    assert_eq!(ended.status, SessionStatus::Ended);
    let err = wait_event(&h.events, |e| matches!(e, CoreEvent::UserError(_))).await;
    let CoreEvent::UserError(err) = err else {
        unreachable!()
    };
    assert_eq!(err.code, ErrorCode::RateLimited);
    assert!(
        err.message.contains("regenerate the notes"),
        "{}",
        err.message
    );
    for _ in 0..100 {
        if !h.service.notes_in_progress(s.id) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let d = h.service.get(s.id).await.unwrap();
    assert!(d.notes.is_none());
    assert_eq!(d.summary.status, SessionStatus::Ended);

    h.backend.fail_notes.store(false, Ordering::SeqCst);
    h.service.regenerate_notes(s.id).await.unwrap();
    wait_event(&h.events, notes_ready(s.id)).await;
    assert_eq!(
        h.service.get(s.id).await.unwrap().notes.unwrap().markdown,
        NOTES_MD
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn notes_without_a_smart_tier_say_how_to_fix_it() {
    let mut s = settings();
    s.tiers.smart.provider = None;
    let h = harness_with(s, |_| {}).await;
    let started = h.service.start(None, SttEngineId::Deepgram).await.unwrap();
    let live = LiveTranscript::new(
        h.transcript.clone(),
        Some(Arc::new(h.store.writer().clone())),
    );
    live.push(TranscriptEvent::Final(seg(
        started.id,
        0,
        Channel::Them,
        "Hi",
    )));
    h.service.end(started.id).await.unwrap();
    let e = wait_event(&h.events, |e| matches!(e, CoreEvent::UserError(_))).await;
    let CoreEvent::UserError(e) = e else {
        unreachable!()
    };
    assert_eq!(e.code, ErrorCode::NotConfigured);
    assert!(e.action.is_some());
    assert!(h.backend.calls().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn empty_sessions_get_stock_notes_without_a_model_call() {
    let h = harness().await;
    let s = h.service.start(None, SttEngineId::Deepgram).await.unwrap();
    h.service.end(s.id).await.unwrap();
    wait_event(&h.events, notes_ready(s.id)).await;
    let notes = h.service.get(s.id).await.unwrap().notes.unwrap();
    assert!(notes.markdown.contains("Nothing was transcribed"));
    assert!(h.backend.calls().is_empty());
}

// ---------------------------------------------------------------------------------------
// B5-03: rolling summaries on a 60-minute session
// ---------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn sixty_minute_session_stays_within_budget_for_recap_and_notes() {
    let h = harness().await;
    let s = h.service.start(None, SttEngineId::Deepgram).await.unwrap();
    let live = LiveTranscript::new(
        h.transcript.clone(),
        Some(Arc::new(h.store.writer().clone())),
    );
    let fixture = sixty_minutes(s.id);
    let raw_tokens: usize = fixture
        .iter()
        .map(|g| tokens::count(&veilr_context::format_line(g)) + 1)
        .sum();
    assert!(
        raw_tokens > 32_000,
        "fixture must exceed the Smart budget ({raw_tokens})"
    );
    for g in fixture {
        live.push(TranscriptEvent::Final(g));
    }

    // Five full 10-minute spans have passed (the last ends at 59:59).
    let summaries = h.service.summaries();
    for _ in 0..500 {
        if summaries.covered_to(s.id) >= 50 * 60_000 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(summaries.covered_to(s.id), 50 * 60_000);
    let calls = h.backend.calls_for(SUMMARY_TASK);
    assert_eq!(calls.len(), 5);
    assert!(calls.iter().all(|(t, _)| *t == Tier::Fast));
    let id = s.id;
    let stored = h
        .store
        .reader()
        .map(|c| sessions::summaries(&c, id).unwrap())
        .unwrap();
    assert_eq!(stored.len(), 5);
    assert_eq!(stored[4].t_from_ms, 40 * 60_000);

    // Recap on the Fast tier (8k budget) uses the summaries plus the latest transcript.
    let assistant = VeilrAssistant::new(AssistantParts {
        settings: h.settings.clone(),
        backend: h.backend.clone(),
        screen: Arc::new(MockScreenSource),
        transcript: h.transcript.clone(),
        personal: None,
        recorder: None,
        summaries: Some(h.service.summaries()),
    });
    let sink = CollectingResponseSink::new();
    assistant
        .run(AiRunRequest::new(Mode::Recap), sink.clone())
        .await
        .unwrap();
    sink.wait_terminal().await;
    let recap = h.backend.calls_for(RECAP_TASK);
    assert_eq!(recap.len(), 1);
    let text = request_text(&recap[0].1);
    assert!(text.contains("# Earlier parts of the conversation (summarised)"));
    assert!(text.contains("[00:00–10:00]") && text.contains("[40:00–50:00]"));
    assert!(
        text.contains("Line 899:"),
        "the newest line is included: {}",
        &text[text.len().saturating_sub(600)..]
    );
    assert!(
        !text.contains("Line 0:"),
        "summarised lines are not repeated"
    );
    let used = estimated_tokens(&recap[0].1);
    assert!(used <= 8_000, "Recap used {used} tokens");

    // Notes on end (Smart, 32k) also stay within budget and use the summaries.
    h.service.end(s.id).await.unwrap();
    wait_event(&h.events, notes_ready(s.id)).await;
    let notes = h.backend.calls_for(NOTES_TASK);
    let text = request_text(&notes[0].1);
    assert!(text.contains("[40:00–50:00]"));
    assert!(text.contains("Line 899:"));
    let used = estimated_tokens(&notes[0].1);
    assert!(used <= 32_000, "Notes used {used} tokens");
}

#[tokio::test(flavor = "multi_thread")]
async fn notes_fill_missing_summaries_for_a_long_session() {
    // Summaries were never made live (say Veilr crashed), so notes make them.
    let h = harness().await;
    let s = h.service.start(None, SttEngineId::Deepgram).await.unwrap();
    let mut fixture = sixty_minutes(s.id);
    // Leave 10:00–20:00 silent: that span gets the stock summary without a call.
    fixture.retain(|g| !(600_000..1_200_000).contains(&g.t_start_ms));
    let writer = h.store.writer().clone();
    writer
        .call(move |c| {
            let tx = c.transaction()?;
            veilr_store::segments::insert_segments(&tx, &fixture)?;
            tx.commit()?;
            Ok(())
        })
        .await
        .unwrap();
    h.service.end(s.id).await.unwrap();
    wait_event(&h.events, notes_ready(s.id)).await;
    assert_eq!(h.backend.calls_for(SUMMARY_TASK).len(), 4);
    let id = s.id;
    let stored = h
        .store
        .reader()
        .map(|c| sessions::summaries(&c, id).unwrap())
        .unwrap();
    assert_eq!(stored.len(), 5);
    assert_eq!(stored[1].text, NOTHING_SAID_SUMMARY);
    let notes = h.backend.calls_for(NOTES_TASK);
    assert!(estimated_tokens(&notes[0].1) <= 32_000);
}

// ---------------------------------------------------------------------------------------
// B5-05: library and export
// ---------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn list_search_rename_delete_and_export() {
    let h = harness().await;
    let a = h
        .service
        .start(Some("Budget call".into()), SttEngineId::Deepgram)
        .await
        .unwrap();
    let live = LiveTranscript::new(
        h.transcript.clone(),
        Some(Arc::new(h.store.writer().clone())),
    );
    live.push(TranscriptEvent::Final(seg(
        a.id,
        0,
        Channel::Them,
        "The invoices are late",
    )));
    h.service.end(a.id).await.unwrap();
    wait_event(&h.events, notes_ready(a.id)).await;
    let b = h
        .service
        .start(Some("Standup".into()), SttEngineId::Deepgram)
        .await
        .unwrap();

    let all = h.service.list(None, 10, 0).await.unwrap();
    assert_eq!(all.iter().map(|s| s.id).collect::<Vec<_>>(), [b.id, a.id]);
    assert_eq!(all[0].status, SessionStatus::Active);
    let hits = |q: &str| {
        let svc = h.service.clone();
        let q = q.to_string();
        async move {
            svc.list(Some(q), 10, 0)
                .await
                .unwrap()
                .into_iter()
                .map(|s| s.id)
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(hits("invoices").await, [a.id]);
    assert_eq!(hits("Acme").await, [a.id], "notes are searched");
    assert_eq!(hits("standup").await, [b.id]);

    // Rename (the live session's state event follows).
    h.service
        .rename(b.id, "Daily standup".into())
        .await
        .unwrap();
    assert_eq!(h.service.active().await.unwrap().title, "Daily standup");
    wait_event(
        &h.events,
        |e| matches!(e, CoreEvent::Session(Some(x)) if x.title == "Daily standup"),
    )
    .await;
    assert!(h.service.rename(a.id, "  ".into()).await.is_err());
    assert!(h
        .service
        .rename(SessionId::new(), "x".into())
        .await
        .is_err());

    // Export to the default folder, then again (a new name), then to a given path.
    let p1 = h.service.export(a.id, ExportOpts::default()).await.unwrap();
    assert_eq!(p1, h.dir.join("Documents").join("Budget call.md"));
    let md = std::fs::read_to_string(&p1).unwrap();
    assert!(md.starts_with("# Budget call\n"));
    assert!(md.contains("### Summary"));
    assert!(md.contains("**[00:00] Them:** The invoices are late"));
    let p2 = h.service.export(a.id, ExportOpts::default()).await.unwrap();
    assert_eq!(p2.file_name().unwrap(), "Budget call (2).md");
    let custom = h.dir.join("out").join("call.txt");
    let p3 = h
        .service
        .export(
            a.id,
            ExportOpts {
                format: ExportFormat::Text,
                include_exchanges: true,
                path: Some(custom.clone()),
            },
        )
        .await
        .unwrap();
    assert_eq!(p3, custom);
    let txt = std::fs::read_to_string(&custom).unwrap();
    assert!(txt.contains("AI exchanges") && txt.contains("[00:00] Them: The invoices are late"));

    // Delete: not the live one; the ended one, with everything it had.
    assert!(h.service.delete(b.id).await.is_err());
    h.service.delete(a.id).await.unwrap();
    assert!(h.service.get(a.id).await.is_err());
    assert!(h.service.delete(a.id).await.is_err());
    assert!(hits("invoices").await.is_empty());
}

// ---------------------------------------------------------------------------------------
// B5-06: retention and delete all data
// ---------------------------------------------------------------------------------------

fn old_session(
    conn: &rusqlite::Connection,
    title: &str,
    started: &str,
    status: SessionStatus,
) -> SessionId {
    let id = SessionId::new();
    sessions::insert(
        conn,
        &sessions::NewSession {
            id,
            title: title.into(),
            started_at: started.into(),
            stt_engine: SttEngineId::Deepgram,
            personal_context_on: true,
        },
    )
    .unwrap();
    if status != SessionStatus::Active {
        sessions::set_status(conn, id, status, Some(started)).unwrap();
    }
    id
}

#[tokio::test(flavor = "multi_thread")]
async fn retention_deletes_old_sessions_at_startup() {
    let mut s = settings();
    s.privacy.retention_days = Some(30);
    let ids = Arc::new(Mutex::new(Vec::new()));
    let ids2 = ids.clone();
    let h = harness_with(s, move |store| {
        let ids = ids2.clone();
        store
            .writer()
            .call_blocking(move |c| {
                let mut v = ids.lock().unwrap();
                v.push(old_session(
                    c,
                    "Ancient",
                    "2025-01-01T10:00:00Z",
                    SessionStatus::Ended,
                ));
                v.push(old_session(
                    c,
                    "Ancient recovered",
                    "2025-01-02T10:00:00Z",
                    SessionStatus::Recovered,
                ));
                v.push(old_session(
                    c,
                    "Ancient interrupted",
                    "2025-01-03T10:00:00Z",
                    SessionStatus::Active,
                ));
                v.push(old_session(
                    c,
                    "Fresh",
                    &veilr_store::clock::now_rfc3339(),
                    SessionStatus::Ended,
                ));
                Ok(())
            })
            .unwrap();
    })
    .await;
    let ids = ids.lock().unwrap().clone();
    let left: Vec<_> = h
        .service
        .list(None, 10, 0)
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.id)
        .collect();
    assert_eq!(left, [ids[3], ids[2]]);
    // The interrupted one is kept for the recovery prompt.
    assert_eq!(h.service.pending_recovery().await[0].id, ids[2]);

    // Keep forever (the default) deletes nothing.
    let h2 = harness_with(settings(), |store| {
        store
            .writer()
            .call_blocking(|c| {
                old_session(c, "Ancient", "2020-01-01T10:00:00Z", SessionStatus::Ended);
                Ok(())
            })
            .unwrap();
    })
    .await;
    assert_eq!(h2.service.list(None, 10, 0).await.unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn delete_all_data_removes_database_rows_keys_logs_and_models() {
    let h = harness().await;
    // Data everywhere.
    let s = h
        .service
        .start(Some("Secret plans".into()), SttEngineId::Deepgram)
        .await
        .unwrap();
    let live = LiveTranscript::new(
        h.transcript.clone(),
        Some(Arc::new(h.store.writer().clone())),
    );
    live.push(TranscriptEvent::Final(seg(
        s.id,
        0,
        Channel::Them,
        "codename bluebird",
    )));
    let ended = h
        .service
        .start(Some("Other".into()), SttEngineId::Deepgram)
        .await
        .unwrap();
    assert_eq!(ended.id, s.id);
    for id in [
        "openai_compat:mock",
        "deepgram",
        "openai_compat:groq",
        "anthropic",
    ] {
        h.secrets.set(id, "sk-test-000").await.unwrap();
    }
    let logs = h.dir.join("logs");
    let models = h.dir.join("data").join("models");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::create_dir_all(&models).unwrap();
    std::fs::write(logs.join("veilr.log.2026-11-27"), "log line").unwrap();
    std::fs::write(models.join("ggml-base.en-q5.bin"), "model").unwrap();
    let mut custom = h.settings.get().await;
    custom.overlay.opacity = 0.7;
    h.settings.set(custom).await.unwrap();

    h.service.wipe_all(false).await.unwrap();

    assert!(h.service.active().await.is_none());
    assert!(h.service.list(None, 10, 0).await.unwrap().is_empty());
    assert!(h.service.pending_recovery().await.is_empty());
    let conn = h.store.reader().unwrap();
    for table in [
        "sessions",
        "segments",
        "exchanges",
        "notes",
        "rolling_summaries",
        "personal_docs",
    ] {
        let n: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "{table}");
    }
    for id in [
        "openai_compat:mock",
        "deepgram",
        "openai_compat:groq",
        "anthropic",
    ] {
        assert!(!h.secrets.has(id).await.unwrap(), "{id} key still stored");
    }
    assert_eq!(std::fs::read_dir(&logs).unwrap().count(), 0, "logs removed");
    assert_eq!(
        std::fs::read_dir(&models).unwrap().count(),
        1,
        "models kept unless asked"
    );
    assert_eq!(h.settings.get().await, Settings::default());
    wait_event(&h.events, |e| matches!(e, CoreEvent::Session(None))).await;

    // With models.
    h.service.wipe_all(true).await.unwrap();
    assert_eq!(std::fs::read_dir(&models).unwrap().count(), 0);

    // The service keeps working afterwards.
    let again = h
        .service
        .start(None, SttEngineId::WhisperLocal)
        .await
        .unwrap();
    assert_eq!(h.service.list(None, 10, 0).await.unwrap()[0].id, again.id);
}

#[test]
fn known_key_accounts_cover_every_cloud_stt_engine() {
    for engine in [
        SttEngineId::Deepgram,
        SttEngineId::OpenAi,
        SttEngineId::Groq,
        SttEngineId::Gemini,
    ] {
        let id = veilr_stt_cloud::key_id(engine).unwrap();
        assert!(KNOWN_KEY_ACCOUNTS.contains(&id), "{id}");
    }
}
