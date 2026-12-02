//! B5-02: crash recovery (SES-003, REL-001, F-MM-03, SRS §10.2 item 3).
//!
//! The test re-runs this test binary as a child process that starts a session and
//! writes transcript segments through the real pipeline (`LiveTranscript` → `DbWriter`)
//! as fast as speech would arrive, printing each segment's end time once it is queued.
//! The parent kills the child mid-write (`TerminateProcess` on Windows, so nothing gets
//! to flush), "relaunches" by opening the service on the same data folder, and checks:
//!
//! - the session is offered for recovery;
//! - at most 5 s of finalised transcript was lost (REL-001);
//! - each recovery choice does what SES-003 says.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures_util::stream::{self, BoxStream, StreamExt};
use tokio_util::sync::CancellationToken;
use veilr_context::{
    ChatBackend, DataPaths, LiveTranscript, SessionParts, SessionTiming, TranscriptStore,
    VeilrSessionService,
};
use veilr_contract::mock::{MockSecretsService, MockSettingsService, RecordingEventSink};
use veilr_contract::{
    Channel, CoreEvent, RecoveryChoice, Segment, SegmentId, SessionId, SessionService,
    SessionStatus, Settings, SttEngineId, Tier, TranscriptEvent, TranscriptSink, UserError,
};
use veilr_llm::{ChatDelta, ChatRequest, LlmError};
use veilr_store::{sessions, Store};

const CHILD_ENV: &str = "VEILR_RECOVERY_CHILD_DIR";
const CHILD_TEST: &str = "child_process_writes_until_killed";

/// How long a transcript loss REL-001 allows, in ms.
const MAX_LOSS_MS: u64 = 5_000;

struct NotesBackend;

#[async_trait]
impl ChatBackend for NotesBackend {
    async fn stream(
        &self,
        _tier: Tier,
        _req: ChatRequest,
        _cancel: CancellationToken,
    ) -> Result<BoxStream<'static, Result<ChatDelta, LlmError>>, UserError> {
        Ok(stream::iter(vec![
            Ok(ChatDelta::Text("## Summary\nRecovered call.".into())),
            Ok(ChatDelta::Done),
        ])
        .boxed())
    }
}

fn settings() -> Settings {
    let mut s = Settings::default();
    for t in [&mut s.tiers.fast, &mut s.tiers.smart] {
        t.provider = Some("mock".into());
        t.model = "mock-model".into();
    }
    s
}

async fn open_service(
    dir: &Path,
    events: Arc<RecordingEventSink>,
) -> (Store, VeilrSessionService, Arc<TranscriptStore>) {
    let store = Store::open(dir, events.clone()).unwrap();
    let transcript = Arc::new(TranscriptStore::new());
    let service = VeilrSessionService::open(SessionParts {
        store: store.clone(),
        settings: Arc::new(MockSettingsService::new(settings())),
        secrets: Arc::new(MockSecretsService::default()),
        backend: Arc::new(NotesBackend),
        events,
        transcript: transcript.clone(),
        paths: DataPaths {
            export_dir: dir.join("exports"),
            ..DataPaths::default()
        },
        timing: SessionTiming {
            heartbeat: Duration::from_millis(200),
            ..SessionTiming::default()
        },
    })
    .await
    .unwrap();
    (store, service, transcript)
}

/// The child: one session, a final segment every 20 ms with `t_end` = real time since
/// the start, until killed. Not a real test; the parent runs it with `--ignored`.
#[test]
#[ignore = "run by crash_mid_write_recovers_with_at_most_5_s_lost as a child process"]
fn child_process_writes_until_killed() {
    let Ok(dir) = std::env::var(CHILD_ENV) else {
        return;
    };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async move {
        let (store, service, transcript) =
            open_service(Path::new(&dir), RecordingEventSink::new()).await;
        let s = service.start(None, SttEngineId::Deepgram).await.unwrap();
        let live = LiveTranscript::new(transcript, Some(Arc::new(store.writer().clone())));
        let started = Instant::now();
        let mut out = std::io::stdout().lock();
        writeln!(out, "session {}", s.id).unwrap();
        // Runs until the parent kills the process.
        let mut i = 0u64;
        loop {
            i += 1;
            let t_end = u64::try_from(started.elapsed().as_millis()).unwrap();
            let channel = if i.is_multiple_of(2) {
                Channel::Them
            } else {
                Channel::You
            };
            live.push(TranscriptEvent::Final(Segment {
                id: SegmentId::new(),
                session_id: s.id,
                channel,
                t_start_ms: t_end.saturating_sub(800),
                t_end_ms: t_end,
                text: format!("utterance {i} from the {channel:?} side"),
                engine: SttEngineId::Deepgram,
                is_echo: false,
            }));
            writeln!(out, "queued {t_end}").unwrap();
            out.flush().unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
}

/// Starts the child, waits until it has written for `run_for`, kills it and returns
/// its session id and the end time of the last segment it queued.
fn run_and_kill_child(dir: &Path, run_for: Duration) -> (SessionId, u64) {
    let exe = std::env::current_exe().unwrap();
    let mut child = Command::new(exe)
        .args([
            CHILD_TEST,
            "--exact",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_ENV, dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stderr = child.stderr.take().unwrap();
    let errors = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut BufReader::new(stderr), &mut s);
        s
    });
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut session = None;
    let mut last = 0;
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut seen = Vec::new();
    for line in lines.by_ref() {
        let line = line.unwrap();
        if seen.len() < 5 {
            seen.push(line.clone());
        }
        // libtest may print "test <name> ... " in front of the first line.
        if let Some((_, id)) = line.split_once("session ") {
            session = Some(SessionId(id.parse().unwrap()));
        } else if let Some(t) = line.strip_prefix("queued ") {
            last = t.parse().unwrap();
            if last >= u64::try_from(run_for.as_millis()).unwrap() {
                break;
            }
        }
        assert!(Instant::now() < deadline, "the child is too slow");
    }
    // Kill mid-write: the writer has a batch open roughly every 250 ms.
    child.kill().unwrap();
    // Anything it queued after our last read is in the pipe still.
    for line in lines {
        let Ok(line) = line else { break };
        if let Some(t) = line.strip_prefix("queued ") {
            last = t.parse().unwrap();
        }
    }
    child.wait().unwrap();
    let errors = errors.join().unwrap_or_default();
    let session =
        session.unwrap_or_else(|| panic!("the child never started a session: {seen:?} {errors}"));
    (session, last)
}

fn max_stored_end(store: &Store, id: SessionId) -> u64 {
    let conn = store.reader().unwrap();
    veilr_store::segments::session_segments(&conn, id)
        .unwrap()
        .iter()
        .map(|s| s.t_end_ms)
        .max()
        .unwrap_or(0)
}

#[tokio::test(flavor = "multi_thread")]
async fn crash_mid_write_recovers_with_at_most_5_s_lost() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");

    // Three crashed runs, one for each recovery choice.
    let mut runs = Vec::new();
    for run_for in [1_500, 2_200, 1_800] {
        runs.push(run_and_kill_child(&data, Duration::from_millis(run_for)));
    }

    // Relaunch.
    let events = RecordingEventSink::new();
    let (store, service, transcript) = open_service(&data, events.clone()).await;
    let pending = service.pending_recovery().await;
    let mut pending_ids: Vec<_> = pending.iter().map(|s| s.id).collect();
    let mut run_ids: Vec<_> = runs.iter().map(|r| r.0).collect();
    pending_ids.sort();
    run_ids.sort();
    assert_eq!(pending_ids, run_ids, "every interrupted session is offered");
    assert!(
        service.active().await.is_none(),
        "nothing resumes by itself"
    );

    for (id, last_queued) in &runs {
        let stored = max_stored_end(&store, *id);
        let lost = last_queued.saturating_sub(stored);
        assert!(
            lost <= MAX_LOSS_MS,
            "lost {lost} ms of transcript (queued up to {last_queued}, stored up to {stored})"
        );
        let s = pending.iter().find(|s| s.id == *id).unwrap();
        assert_eq!(s.status, SessionStatus::Active);
        // Its duration runs to the last heartbeat, at most one interval (200 ms here)
        // before the last stored segment, plus scheduling slack.
        assert!(
            s.duration_ms + 1_000 >= stored,
            "duration {} vs transcript {stored}",
            s.duration_ms
        );
    }

    // Keep as is: recovered, ended at the last heartbeat, no notes.
    let (keep, _) = runs[0];
    service
        .resolve_recovery(keep, RecoveryChoice::KeepAsIs)
        .await
        .unwrap();
    let k = service.get(keep).await.unwrap();
    assert_eq!(k.summary.status, SessionStatus::Recovered);
    let hb = store
        .reader()
        .map(|c| sessions::heartbeat_at(&c, keep).unwrap())
        .unwrap();
    assert_eq!(k.summary.ended_at, hb);
    assert!(k.notes.is_none());

    // End and generate notes.
    let (end, _) = runs[1];
    service
        .resolve_recovery(end, RecoveryChoice::EndAndGenerateNotes)
        .await
        .unwrap();
    for _ in 0..500 {
        if events
            .events()
            .iter()
            .any(|e| matches!(e, CoreEvent::NotesReady(n) if n.session_id == end))
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let e = service.get(end).await.unwrap();
    assert_eq!(e.summary.status, SessionStatus::Ended);
    assert!(e.notes.is_some(), "notes were generated");

    // Resume: live again, with its transcript loaded back.
    let (resume, last) = runs[2];
    service
        .resolve_recovery(resume, RecoveryChoice::Resume)
        .await
        .unwrap();
    let live = service.active().await.unwrap();
    assert_eq!(live.id, resume);
    assert_eq!(transcript.session(), Some(resume));
    assert!(transcript.latest_ms().unwrap() + MAX_LOSS_MS >= last);
    assert!(service.pending_recovery().await.is_empty());

    // A choice can't be applied twice.
    assert!(service
        .resolve_recovery(keep, RecoveryChoice::Resume)
        .await
        .is_err());
    service.end(resume).await.unwrap();
}
