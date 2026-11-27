//! B4-02: echo detection through the live sink and the database (STT-011).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{open_store_with_session, segment};
use veilr_context::{LiveTranscript, SegmentPersister, TranscriptStore, TranscriptWindow};
use veilr_contract::{Channel, TranscriptEvent, TranscriptSink};

const LINE: &str = "Let's move the launch to the second week of March.";

#[test]
fn echoes_are_stored_flagged_and_left_out_of_context_in_either_order() {
    let (_dir, store, session) = open_store_with_session();
    let writer: Arc<dyn SegmentPersister> = Arc::new(store.writer().clone());
    let transcript = Arc::new(TranscriptStore::new());
    let sink = LiveTranscript::new(transcript.clone(), Some(writer));

    // Them first, then the echo on the mic.
    sink.push(TranscriptEvent::Final(segment(
        session,
        1_000,
        Channel::Them,
        LINE,
    )));
    let echo_after = segment(session, 1_200, Channel::You, LINE);
    sink.push(TranscriptEvent::Final(echo_after.clone()));

    // The mic transcribes faster this time: echo first, then Them.
    let echo_before = segment(
        session,
        20_200,
        Channel::You,
        "Sounds good, I'll update the plan.",
    );
    sink.push(TranscriptEvent::Final(echo_before.clone()));
    sink.push(TranscriptEvent::Final(segment(
        session,
        20_000,
        Channel::Them,
        "Sounds good. I'll update the plan.",
    )));

    // A real reply from the user.
    sink.push(TranscriptEvent::Final(segment(
        session,
        30_000,
        Channel::You,
        "Thanks, that works for me.",
    )));

    let context = transcript.read(TranscriptWindow::Full, None);
    let channels: Vec<Channel> = context.segments.iter().map(|s| s.channel).collect();
    assert_eq!(channels, [Channel::Them, Channel::Them, Channel::You]);

    store.writer().flush(Duration::from_secs(2)).unwrap();
    // The echo update is a queued job behind the flush; a second flush waits for it.
    store.writer().flush(Duration::from_secs(2)).unwrap();
    let reader = store.reader().unwrap();
    let saved = veilr_store::segments::session_segments(&reader, session).unwrap();
    assert_eq!(saved.len(), 5, "echoes are kept, just flagged");
    let echo_ids: Vec<_> = saved.iter().filter(|s| s.is_echo).map(|s| s.id).collect();
    assert_eq!(echo_ids.len(), 2);
    assert!(echo_ids.contains(&echo_after.id));
    assert!(echo_ids.contains(&echo_before.id));
}
