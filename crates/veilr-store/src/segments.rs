//! Reading and writing transcript segments.

use rusqlite::{params, Connection, Row, Transaction};
use serde::de::DeserializeOwned;
use serde::Serialize;
use uuid::Uuid;
use veilr_contract::{Segment, SegmentId, SessionId};

use crate::error::Result;

/// The wire name of a unit enum variant (`Channel::You` → `"you"`), which is also how it
/// is stored in the database, so DB values always match the IPC contract.
pub(crate) fn wire<T: Serialize>(v: &T) -> String {
    match serde_json::to_value(v) {
        Ok(serde_json::Value::String(s)) => s,
        // Unit variants always serialise to strings; anything else is a programming error
        // that a CHECK constraint will reject loudly.
        _ => String::new(),
    }
}

/// Parses a stored wire name back into an enum.
pub(crate) fn from_wire<T: DeserializeOwned>(s: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(s.to_string())).ok()
}

const INSERT_SEGMENT: &str = "INSERT INTO segments \
     (id, session_id, channel, t_start_ms, t_end_ms, text, engine, is_echo) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
     ON CONFLICT(id) DO NOTHING";

/// Inserts segments inside an open transaction. Re-inserting an existing id is a no-op,
/// so a batch can be safely retried.
pub fn insert_segments(tx: &Transaction<'_>, segments: &[Segment]) -> rusqlite::Result<()> {
    let mut stmt = tx.prepare_cached(INSERT_SEGMENT)?;
    for s in segments {
        stmt.execute(params![
            s.id.to_string(),
            s.session_id.to_string(),
            wire(&s.channel),
            i64::try_from(s.t_start_ms).unwrap_or(i64::MAX),
            i64::try_from(s.t_end_ms).unwrap_or(i64::MAX),
            s.text,
            wire(&s.engine),
            s.is_echo,
        ])?;
    }
    Ok(())
}

/// Marks stored segments as probable echoes (STT-011). Unknown ids are ignored.
pub fn mark_echo(conn: &Connection, ids: &[SegmentId]) -> Result<()> {
    let mut stmt = conn.prepare_cached("UPDATE segments SET is_echo = 1 WHERE id = ?1")?;
    for id in ids {
        stmt.execute([id.to_string()])?;
    }
    Ok(())
}

fn row_to_segment(r: &Row<'_>) -> rusqlite::Result<Option<Segment>> {
    let id: String = r.get(0)?;
    let session_id: String = r.get(1)?;
    let channel: String = r.get(2)?;
    let t_start: i64 = r.get(3)?;
    let t_end: i64 = r.get(4)?;
    let text: String = r.get(5)?;
    let engine: String = r.get(6)?;
    let is_echo: bool = r.get(7)?;
    let (Ok(id), Ok(session_id), Some(channel), Some(engine)) = (
        Uuid::parse_str(&id),
        Uuid::parse_str(&session_id),
        from_wire(&channel),
        from_wire(&engine),
    ) else {
        return Ok(None);
    };
    Ok(Some(Segment {
        id: SegmentId(id),
        session_id: SessionId(session_id),
        channel,
        t_start_ms: u64::try_from(t_start).unwrap_or(0),
        t_end_ms: u64::try_from(t_end).unwrap_or(0),
        text,
        engine,
        is_echo,
    }))
}

/// Every segment of a session, in time order. Rows that fail to parse are skipped.
pub fn session_segments(conn: &Connection, session: SessionId) -> Result<Vec<Segment>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, session_id, channel, t_start_ms, t_end_ms, text, engine, is_echo \
         FROM segments WHERE session_id = ?1 ORDER BY t_start_ms, id",
    )?;
    let rows = stmt.query_map([session.to_string()], row_to_segment)?;
    let mut out = Vec::new();
    for r in rows {
        if let Some(s) = r? {
            out.push(s);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use veilr_contract::{Channel, SttEngineId};

    #[test]
    fn wire_names_match_contract() {
        assert_eq!(wire(&Channel::Them), "them");
        assert_eq!(wire(&SttEngineId::OpenAi), "openai");
        assert_eq!(from_wire::<Channel>("you"), Some(Channel::You));
        assert_eq!(from_wire::<Channel>("nobody"), None);
    }
}
