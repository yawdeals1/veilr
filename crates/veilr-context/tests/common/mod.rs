//! Shared helpers for integration tests.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use rusqlite::{params, Connection};
use veilr_contract::mock::NullEventSink;
use veilr_contract::{Channel, Segment, SegmentId, SessionId, SttEngineId};
use veilr_store::Store;

/// Inserts a minimal `sessions` row (the session service arrives in B5).
pub fn insert_session(conn: &Connection, id: SessionId) {
    conn.execute(
        "INSERT INTO sessions (id, title, status, started_at, heartbeat_at, stt_engine) \
         VALUES (?1, 'Test', 'active', '2026-11-26T10:00:00Z', '2026-11-26T10:00:00Z', 'deepgram')",
        params![id.to_string()],
    )
    .unwrap();
}

/// A fresh store in a temp dir.
pub fn open_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), Arc::new(NullEventSink)).unwrap();
    (dir, store)
}

/// A fresh store with one session row.
pub fn open_store_with_session() -> (tempfile::TempDir, Store, SessionId) {
    let (dir, store) = open_store();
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

/// Loads `tests/fixtures/<name>`: a JSON array of `{ channel, startMs, endMs, text }`.
pub fn fixture_segments(name: &str, session: SessionId) -> Vec<Segment> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    let raw: Vec<serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    raw.into_iter()
        .map(|v| Segment {
            id: SegmentId::new(),
            session_id: session,
            channel: serde_json::from_value(v["channel"].clone()).unwrap(),
            t_start_ms: v["startMs"].as_u64().unwrap(),
            t_end_ms: v["endMs"].as_u64().unwrap(),
            text: v["text"].as_str().unwrap().to_string(),
            engine: SttEngineId::Deepgram,
            is_echo: false,
        })
        .collect()
}

/// A segment starting at `t_ms` that lasts 1.5 s.
pub fn segment(session: SessionId, t_ms: u64, channel: Channel, text: &str) -> Segment {
    Segment {
        id: SegmentId::new(),
        session_id: session,
        channel,
        t_start_ms: t_ms,
        t_end_ms: t_ms + 1500,
        text: text.into(),
        engine: SttEngineId::Deepgram,
        is_echo: false,
    }
}
