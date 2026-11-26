//! B1-02: the single DB writer (TRN-002, REL-001, SRS §8 "DB write failure").

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{insert_session, segment, segment_count};
use veilr_contract::mock::{NullEventSink, RecordingEventSink};
use veilr_contract::{Channel, CoreEvent, ErrorCode, SessionId};
use veilr_store::{Store, StoreError, WriterConfig};

fn fast_retries() -> WriterConfig {
    WriterConfig {
        retry_delays: vec![Duration::from_millis(5); 3],
        ..WriterConfig::default()
    }
}

fn open_with_session(
    events: Arc<dyn veilr_contract::EventSink>,
) -> (tempfile::TempDir, Store, SessionId) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_with(dir.path(), events, fast_retries()).unwrap();
    let session = SessionId::new();
    store
        .writer()
        .call_blocking(move |conn| {
            insert_session(conn, session);
            Ok(())
        })
        .unwrap();
    (dir, store, session)
}

#[test]
fn segments_are_committed_within_two_seconds_without_a_flush() {
    let (_dir, store, session) = open_with_session(Arc::new(NullEventSink));
    let reader = store.reader().unwrap();

    let start = Instant::now();
    store
        .writer()
        .write_segment(segment(session, 0, Channel::Them, "hello there"))
        .unwrap();
    while segment_count(&reader) == 0 {
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "segment not committed within 2 s"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    // Default batch window is 250 ms; leave headroom for slow CI disks.
    assert!(
        start.elapsed() < Duration::from_millis(1500),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn many_segments_batch_and_flush() {
    let (_dir, store, session) = open_with_session(Arc::new(NullEventSink));
    for i in 0..1000u64 {
        store
            .writer()
            .write_segment(segment(
                session,
                i * 100,
                Channel::You,
                &format!("line {i}"),
            ))
            .unwrap();
    }
    store.writer().flush(Duration::from_secs(5)).unwrap();
    assert_eq!(segment_count(&store.reader().unwrap()), 1000);
}

#[test]
fn write_failure_falls_back_to_memory_then_recovers() {
    let events = RecordingEventSink::new();
    let (_dir, store, session) = open_with_session(events.clone());
    let w = store.writer();

    // Simulate a write failure with a trigger, added from a separate connection.
    let admin = rusqlite::Connection::open(store.path()).unwrap();
    admin
        .execute_batch(
            "CREATE TRIGGER fail_segments BEFORE INSERT ON segments \
             BEGIN SELECT RAISE(ABORT, 'simulated disk failure'); END;",
        )
        .unwrap();

    let first = segment(session, 0, Channel::Them, "first");
    w.write_segment(first.clone()).unwrap();
    assert!(w.flush(Duration::from_secs(5)).is_err());
    assert!(w.is_degraded());
    assert_eq!(w.unsaved_segments(), vec![first.clone()]);

    let second = segment(session, 2_000, Channel::You, "second");
    w.write_segment(second.clone()).unwrap();
    assert!(w.flush(Duration::from_secs(5)).is_err());
    assert_eq!(w.unsaved_segments(), vec![first.clone(), second.clone()]);
    let md = w.unsaved_transcript_markdown();
    assert!(md.contains("**[00:00] Them:** first"), "{md}");
    assert!(md.contains("**[00:02] You:** second"), "{md}");

    // The persistent warning is sent exactly once, with a Storage code.
    let warnings: Vec<_> = events
        .events()
        .into_iter()
        .filter_map(|e| match e {
            CoreEvent::UserError(u) => Some(u),
            _ => None,
        })
        .collect();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0].code, ErrorCode::Storage);
    assert!(warnings[0].message.contains("export"));
    assert!(
        !warnings[0].message.contains("first"),
        "no transcript in errors"
    );

    // Storage comes back: the backlog and new segments are written.
    admin.execute_batch("DROP TRIGGER fail_segments;").unwrap();
    w.write_segment(segment(session, 4_000, Channel::Them, "third"))
        .unwrap();
    w.flush(Duration::from_secs(5)).unwrap();
    assert!(!w.is_degraded());
    assert!(w.unsaved_segments().is_empty());
    assert_eq!(segment_count(&store.reader().unwrap()), 3);
}

#[test]
fn jobs_run_in_order_and_a_panicking_job_does_not_kill_the_writer() {
    let (_dir, store, session) = open_with_session(Arc::new(NullEventSink));
    let w = store.writer();
    w.write_segment(segment(session, 0, Channel::You, "before job"))
        .unwrap();
    // The job sees the segment queued before it.
    let n = w.call_blocking(|conn| Ok(segment_count(conn))).unwrap();
    assert_eq!(n, 1);

    let r: Result<(), _> = w.call_blocking(|_| panic!("boom"));
    assert!(matches!(r, Err(StoreError::WriterStopped)));
    assert_eq!(w.call_blocking(|conn| Ok(segment_count(conn))).unwrap(), 1);
}

#[test]
fn shutdown_commits_pending_and_stops() {
    let (_dir, store, session) = open_with_session(Arc::new(NullEventSink));
    let w = store.writer().clone();
    w.write_segment(segment(session, 0, Channel::You, "last words"))
        .unwrap();
    w.shutdown(Duration::from_secs(5)).unwrap();
    assert_eq!(segment_count(&store.reader().unwrap()), 1);
    assert!(matches!(
        store
            .writer()
            .write_segment(segment(session, 1, Channel::You, "late")),
        Err(StoreError::WriterStopped)
    ));
}

#[tokio::test]
async fn async_call_and_flush() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), Arc::new(NullEventSink)).unwrap();
    let session = SessionId::new();
    store
        .writer()
        .call(move |conn| {
            insert_session(conn, session);
            Ok(())
        })
        .await
        .unwrap();
    store
        .writer()
        .write_segment(segment(session, 0, Channel::Them, "async"))
        .unwrap();
    store.writer().flush_async().await.unwrap();
    let n = store
        .writer()
        .call(|conn| Ok(segment_count(conn)))
        .await
        .unwrap();
    assert_eq!(n, 1);
}
