//! Shared helpers for integration tests.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use rusqlite::{params, Connection};
use veilr_contract::{Channel, Segment, SegmentId, SessionId, SttEngineId};

/// Inserts a minimal `sessions` row (the session service arrives in a later milestone).
pub fn insert_session(conn: &Connection, id: SessionId) {
    conn.execute(
        "INSERT INTO sessions (id, title, status, started_at, heartbeat_at, stt_engine) \
         VALUES (?1, 'Test', 'active', '2026-11-26T10:00:00Z', '2026-11-26T10:00:00Z', 'deepgram')",
        params![id.to_string()],
    )
    .unwrap();
}

/// A segment with the given text.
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

/// Number of segments in the DB, through a fresh connection.
pub fn segment_count(conn: &Connection) -> i64 {
    conn.query_row("SELECT COUNT(*) FROM segments", [], |r| r.get(0))
        .unwrap()
}
