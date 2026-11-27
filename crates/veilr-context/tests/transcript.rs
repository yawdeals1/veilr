//! B4-01: transcript store and `TranscriptSink` (TRN-001, TRN-002, TRN-004, REL-005).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{open_store_with_session, segment};
use veilr_context::{LiveTranscript, SegmentPersister, TranscriptStore, TranscriptWindow};
use veilr_contract::{Channel, SessionId, TranscriptEvent, TranscriptSink};

#[test]
fn finals_are_held_in_memory_and_persisted_partials_are_not() {
    let (_dir, store, session) = open_store_with_session();
    let writer: Arc<dyn SegmentPersister> = Arc::new(store.writer().clone());
    let transcript = Arc::new(TranscriptStore::new());
    let sink = LiveTranscript::new(transcript.clone(), Some(writer));

    sink.push(TranscriptEvent::Partial {
        channel: Channel::Them,
        text: "so what do".into(),
        t_start_ms: 0,
    });
    sink.push(TranscriptEvent::Final(segment(
        session,
        0,
        Channel::Them,
        "So what do you think?",
    )));
    sink.push(TranscriptEvent::Final(segment(
        session,
        2_000,
        Channel::You,
        "I think it works.",
    )));

    let held = transcript.read(TranscriptWindow::Full, None);
    assert_eq!(held.segments.len(), 2);

    store.writer().flush(Duration::from_secs(2)).unwrap();
    let reader = store.reader().unwrap();
    let saved = veilr_store::segments::session_segments(&reader, session).unwrap();
    assert_eq!(saved, held.segments);
}

/// REL-005: three hours of two-sided speech. Memory held by the in-memory window must
/// stop growing once the cap is reached, and the newest speech must still be readable.
#[test]
fn memory_stays_flat_over_a_three_hour_session() {
    let session = SessionId::new();
    let transcript = Arc::new(TranscriptStore::new());
    let sink = LiveTranscript::new(transcript.clone(), None);
    // Different words per side, so echo detection leaves them all in context.
    let line = |channel| match channel {
        Channel::Them => "This is a typical spoken sentence that lasts a couple of seconds.",
        Channel::You => "And here is my answer to that, which takes about as long to say.",
    };

    // One final every 2 s on each channel.
    let per_hour = 3_600 / 2;
    let mut bytes_per_hour = Vec::new();
    let mut t_ms = 0;
    for _hour in 0..3 {
        for i in 0..per_hour {
            for channel in [Channel::Them, Channel::You] {
                let text = format!("{} #{i}", line(channel));
                sink.push(TranscriptEvent::Final(segment(
                    session, t_ms, channel, &text,
                )));
            }
            t_ms += 2_000;
        }
        bytes_per_hour.push(transcript.approx_bytes());
    }

    let cap = veilr_context::TranscriptConfig::default().max_segments;
    assert_eq!(transcript.len(), cap, "window is capped");
    // The cap is reached during hour 2; hour 3 must not use more memory than hour 2.
    let (h2, h3) = (bytes_per_hour[1], bytes_per_hour[2]);
    assert!(h3 <= h2 + h2 / 50, "memory grew from {h2} to {h3} bytes");
    // Far below the REL-005 allowance of 50 MB.
    assert!(h3 < 10 * 1024 * 1024, "{h3} bytes");

    // The newest speech is still there, and a full read says older parts are missing.
    let recent = transcript.read(TranscriptWindow::LastSecs(90), None);
    assert!(!recent.truncated);
    assert_eq!(recent.segments.len(), 2 * 46);
    assert!(transcript.read(TranscriptWindow::Full, None).truncated);
}
