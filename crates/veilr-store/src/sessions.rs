//! Session rows, their notes and rolling summaries (SES-001..009, CTX-004).
//!
//! Plain functions over a [`Connection`]: the session service runs the writes through
//! the [`crate::DbWriter`] and the reads on a reader connection.
//!
//! Durations are worked out from the stored timestamps: `ended_at - started_at` for a
//! finished session, and `heartbeat_at - started_at` for one still marked `active`
//! (the service replaces that with the live duration for the running session). For an
//! interrupted session the heartbeat is the last moment Veilr is known to have been
//! running, at most 10 s before the crash (SES-002).

use rusqlite::{params, Connection, OptionalExtension, Row};
use time::OffsetDateTime;
use uuid::Uuid;
use veilr_contract::{
    SessionDetail, SessionId, SessionNotes, SessionStatus, SessionSummary, SttEngineId,
};

use crate::clock::{ms_between, parse_rfc3339};
use crate::error::Result;
use crate::exchanges::session_exchanges;
use crate::fts::to_match_query;
use crate::segments::{from_wire, session_segments, wire};

/// Longest summary line shown in the library (SES-005), in characters.
pub const SUMMARY_LINE_MAX_CHARS: usize = 200;

/// A session about to be stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSession {
    /// Id (UUID v7).
    pub id: SessionId,
    /// Title.
    pub title: String,
    /// RFC 3339 start time; also the first heartbeat.
    pub started_at: String,
    /// Transcription engine.
    pub stt_engine: SttEngineId,
    /// Personal context on for this session (PCX-007).
    pub personal_context_on: bool,
}

/// One rolling summary: a part of a long session in a few bullets (CTX-004).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollingSummary {
    /// Start of the part, in ms since the session started.
    pub t_from_ms: u64,
    /// End of the part (exclusive).
    pub t_to_ms: u64,
    /// Summary text.
    pub text: String,
}

const SELECT_SUMMARY: &str = "SELECT s.id, s.title, s.status, s.started_at, s.ended_at, \
     s.heartbeat_at, s.stt_engine, s.personal_context_on, n.markdown \
     FROM sessions s LEFT JOIN notes n ON n.session_id = s.id";

fn to_i64(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn to_u64(v: i64) -> u64 {
    u64::try_from(v).unwrap_or(0)
}

/// Stores a new `active` session.
pub fn insert(conn: &Connection, s: &NewSession) -> Result<()> {
    conn.execute(
        "INSERT INTO sessions (id, title, status, started_at, ended_at, heartbeat_at, \
         stt_engine, personal_context_on) VALUES (?1, ?2, 'active', ?3, NULL, ?3, ?4, ?5)",
        params![
            s.id.to_string(),
            s.title,
            s.started_at,
            wire(&s.stt_engine),
            s.personal_context_on,
        ],
    )?;
    Ok(())
}

/// Updates the heartbeat of an `active` session (SES-002). Returns whether a row was
/// updated.
pub fn heartbeat(conn: &Connection, id: SessionId, at: &str) -> Result<bool> {
    let n = conn.execute(
        "UPDATE sessions SET heartbeat_at = ?2 WHERE id = ?1 AND status = 'active'",
        params![id.to_string(), at],
    )?;
    Ok(n > 0)
}

/// Sets a session's status and end time. Returns whether the session exists.
pub fn set_status(
    conn: &Connection,
    id: SessionId,
    status: SessionStatus,
    ended_at: Option<&str>,
) -> Result<bool> {
    let n = conn.execute(
        "UPDATE sessions SET status = ?2, ended_at = ?3 WHERE id = ?1",
        params![id.to_string(), wire(&status), ended_at],
    )?;
    Ok(n > 0)
}

/// Makes an interrupted session `active` again (resume, SES-003): clears its end time
/// and sets the heartbeat to `at`. Returns whether the session exists.
pub fn reactivate(conn: &Connection, id: SessionId, at: &str) -> Result<bool> {
    let n = conn.execute(
        "UPDATE sessions SET status = 'active', ended_at = NULL, heartbeat_at = ?2 \
         WHERE id = ?1",
        params![id.to_string(), at],
    )?;
    Ok(n > 0)
}

/// Renames a session. Returns whether it exists.
pub fn rename(conn: &Connection, id: SessionId, title: &str) -> Result<bool> {
    let n = conn.execute(
        "UPDATE sessions SET title = ?2 WHERE id = ?1",
        params![id.to_string(), title],
    )?;
    Ok(n > 0)
}

/// Deletes a session and, through `ON DELETE CASCADE`, its segments, exchanges, rolling
/// summaries and notes (the FTS triggers fire for those too). Returns whether it
/// existed.
pub fn delete(conn: &Connection, id: SessionId) -> Result<bool> {
    let n = conn.execute("DELETE FROM sessions WHERE id = ?1", [id.to_string()])?;
    Ok(n > 0)
}

/// The library line for a session: the first line of the notes' "Summary" section, or
/// failing that the first line of prose, cut to [`SUMMARY_LINE_MAX_CHARS`] (SES-005).
pub fn summary_line(notes_markdown: &str) -> Option<String> {
    let lines: Vec<&str> = notes_markdown.lines().map(str::trim).collect();
    let after_summary = lines
        .iter()
        .position(|l| {
            l.trim_start_matches('#')
                .trim()
                .eq_ignore_ascii_case("summary")
                && l.starts_with('#')
        })
        .map_or(0, |i| i + 1);
    let prose = |l: &str| !l.is_empty() && !l.starts_with('#');
    let line = lines[after_summary..]
        .iter()
        .find(|l| prose(l))
        .or_else(|| lines.iter().find(|l| prose(l)))?;
    let line = line.trim_start_matches(['-', '*', ' ']).trim();
    if line.is_empty() {
        return None;
    }
    let mut out: String = line.chars().take(SUMMARY_LINE_MAX_CHARS).collect();
    if line.chars().count() > SUMMARY_LINE_MAX_CHARS {
        out.push('…');
    }
    Some(out)
}

fn row_to_summary(r: &Row<'_>) -> rusqlite::Result<Option<SessionSummary>> {
    let id: String = r.get(0)?;
    let status: String = r.get(2)?;
    let engine: String = r.get(6)?;
    let (Ok(id), Some(status), Some(stt_engine)) = (
        Uuid::parse_str(&id),
        from_wire::<SessionStatus>(&status),
        from_wire::<SttEngineId>(&engine),
    ) else {
        return Ok(None);
    };
    let started_at: String = r.get(3)?;
    let ended_at: Option<String> = r.get(4)?;
    let heartbeat_at: String = r.get(5)?;
    let notes: Option<String> = r.get(8)?;
    let until = ended_at.as_deref().unwrap_or(&heartbeat_at);
    Ok(Some(SessionSummary {
        id: SessionId(id),
        title: r.get(1)?,
        status,
        duration_ms: ms_between(&started_at, until),
        started_at,
        ended_at,
        stt_engine,
        summary_line: notes.as_deref().and_then(summary_line),
        personal_context_on: r.get(7)?,
    }))
}

fn collect(
    rows: impl Iterator<Item = rusqlite::Result<Option<SessionSummary>>>,
) -> Result<Vec<SessionSummary>> {
    let mut out = Vec::new();
    for r in rows {
        if let Some(s) = r? {
            out.push(s);
        }
    }
    Ok(out)
}

/// One session's summary row, if it exists.
pub fn summary(conn: &Connection, id: SessionId) -> Result<Option<SessionSummary>> {
    let mut stmt = conn.prepare_cached(&format!("{SELECT_SUMMARY} WHERE s.id = ?1"))?;
    Ok(stmt
        .query_row([id.to_string()], row_to_summary)
        .optional()?
        .flatten())
}

/// The heartbeat of a session, if it exists.
pub fn heartbeat_at(conn: &Connection, id: SessionId) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT heartbeat_at FROM sessions WHERE id = ?1",
            [id.to_string()],
            |r| r.get(0),
        )
        .optional()?)
}

/// Every session with `status`, oldest first.
pub fn with_status(conn: &Connection, status: SessionStatus) -> Result<Vec<SessionSummary>> {
    let mut stmt = conn.prepare_cached(&format!(
        "{SELECT_SUMMARY} WHERE s.status = ?1 ORDER BY s.started_at, s.id"
    ))?;
    let rows = stmt.query_map([wire(&status)], row_to_summary)?;
    collect(rows)
}

/// Escapes `%`, `_` and `\` for a `LIKE ... ESCAPE '\'` pattern.
fn like_pattern(q: &str) -> String {
    let mut out = String::with_capacity(q.len() + 2);
    out.push('%');
    for c in q.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

/// Sessions newest first (SES-005). With a query, only sessions whose title contains
/// it, or whose transcript or notes match it in full-text search (every word must
/// match, as a prefix).
pub fn list(
    conn: &Connection,
    query: Option<&str>,
    limit: u32,
    offset: u32,
) -> Result<Vec<SessionSummary>> {
    let order = "ORDER BY s.started_at DESC, s.id DESC LIMIT ?1 OFFSET ?2";
    let fts = query.and_then(to_match_query);
    match (query.map(str::trim).filter(|q| !q.is_empty()), fts) {
        (Some(q), Some(m)) => {
            let mut stmt = conn.prepare_cached(&format!(
                "{SELECT_SUMMARY} WHERE s.title LIKE ?3 ESCAPE '\\' \
                 OR s.id IN (SELECT g.session_id FROM segments g WHERE g.rowid IN \
                   (SELECT rowid FROM fts_segments WHERE fts_segments MATCH ?4)) \
                 OR s.id IN (SELECT o.session_id FROM notes o WHERE o.rowid IN \
                   (SELECT rowid FROM fts_notes WHERE fts_notes MATCH ?4)) {order}"
            ))?;
            let rows =
                stmt.query_map(params![limit, offset, like_pattern(q), m], row_to_summary)?;
            collect(rows)
        }
        _ => {
            let mut stmt = conn.prepare_cached(&format!("{SELECT_SUMMARY} {order}"))?;
            let rows = stmt.query_map(params![limit, offset], row_to_summary)?;
            collect(rows)
        }
    }
}

/// Stores (or replaces) a session's notes.
pub fn upsert_notes(conn: &Connection, id: SessionId, notes: &SessionNotes) -> Result<()> {
    conn.execute(
        "INSERT INTO notes (session_id, suggested_title, markdown, model, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5) \
         ON CONFLICT(session_id) DO UPDATE SET suggested_title = excluded.suggested_title, \
         markdown = excluded.markdown, model = excluded.model, created_at = excluded.created_at",
        params![
            id.to_string(),
            notes.suggested_title,
            notes.markdown,
            notes.model,
            notes.created_at,
        ],
    )?;
    Ok(())
}

/// A session's notes, if generated.
pub fn notes(conn: &Connection, id: SessionId) -> Result<Option<SessionNotes>> {
    Ok(conn
        .query_row(
            "SELECT suggested_title, markdown, model, created_at FROM notes WHERE session_id = ?1",
            [id.to_string()],
            |r| {
                Ok(SessionNotes {
                    suggested_title: r.get(0)?,
                    markdown: r.get(1)?,
                    model: r.get(2)?,
                    created_at: r.get(3)?,
                })
            },
        )
        .optional()?)
}

/// Everything about one session, if it exists.
pub fn detail(conn: &Connection, id: SessionId) -> Result<Option<SessionDetail>> {
    let Some(summary) = summary(conn, id)? else {
        return Ok(None);
    };
    Ok(Some(SessionDetail {
        summary,
        segments: session_segments(conn, id)?,
        exchanges: session_exchanges(conn, id)?,
        notes: notes(conn, id)?,
    }))
}

/// Stores one rolling summary of a session (CTX-004). Its id is a new UUID v7.
pub fn insert_summary(conn: &Connection, id: SessionId, s: &RollingSummary) -> Result<()> {
    conn.execute(
        "INSERT INTO rolling_summaries (id, session_id, t_from_ms, t_to_ms, text) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            Uuid::now_v7().to_string(),
            id.to_string(),
            to_i64(s.t_from_ms),
            to_i64(s.t_to_ms),
            s.text,
        ],
    )?;
    Ok(())
}

/// A session's rolling summaries, in time order.
pub fn summaries(conn: &Connection, id: SessionId) -> Result<Vec<RollingSummary>> {
    let mut stmt = conn.prepare_cached(
        "SELECT t_from_ms, t_to_ms, text FROM rolling_summaries WHERE session_id = ?1 \
         ORDER BY t_from_ms, t_to_ms",
    )?;
    let rows = stmt.query_map([id.to_string()], |r| {
        Ok(RollingSummary {
            t_from_ms: to_u64(r.get(0)?),
            t_to_ms: to_u64(r.get(1)?),
            text: r.get(2)?,
        })
    })?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

/// Deletes finished sessions (`ended` or `recovered`) that started before `cutoff`
/// (SES-008). Sessions still `active` are left for the recovery prompt. Returns how
/// many were deleted.
pub fn delete_finished_before(conn: &Connection, cutoff: OffsetDateTime) -> Result<usize> {
    let old: Vec<String> = {
        let mut stmt =
            conn.prepare_cached("SELECT id, started_at FROM sessions WHERE status != 'active'")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Vec::new();
        for r in rows {
            let (id, started) = r?;
            if parse_rfc3339(&started).is_some_and(|t| t < cutoff) {
                out.push(id);
            }
        }
        out
    };
    let tx = conn.unchecked_transaction()?;
    {
        let mut del = tx.prepare_cached("DELETE FROM sessions WHERE id = ?1")?;
        for id in &old {
            del.execute([id])?;
        }
    }
    tx.commit()?;
    Ok(old.len())
}

/// Deletes every row Veilr stored: sessions (with their transcripts, exchanges,
/// summaries and notes), exchanges without a session, personal-context documents and
/// settings. Then rebuilds the full-text indexes, compacts the file with `VACUUM` so
/// freed pages holding old text are gone, and truncates the WAL (SES-009). Must not
/// run inside a transaction.
pub fn wipe_all_rows(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "BEGIN;
         DELETE FROM sessions;
         DELETE FROM exchanges;
         DELETE FROM personal_docs;
         DELETE FROM settings;
         COMMIT;",
    )?;
    // Rebuild first: the FTS indexes may still hold terms of deleted rows until they
    // are merged, and VACUUM must not copy those. With every table empty, the rowid
    // renumbering VACUUM may do doesn't matter.
    crate::fts::rebuild_all(conn)?;
    conn.execute_batch("VACUUM;")?;
    let _: (i64, i64, i64) = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_line_prefers_the_summary_section() {
        let md = "## Summary\nWe agreed the Q3 budget.\nMore.\n\n## Key points\n- x";
        assert_eq!(
            summary_line(md).as_deref(),
            Some("We agreed the Q3 budget.")
        );
        assert_eq!(
            summary_line("# Notes\n\n- first bullet\n").as_deref(),
            Some("first bullet")
        );
        assert_eq!(summary_line("## Summary\n\n"), None);
        let long = format!("## Summary\n{}", "a".repeat(300));
        let line = summary_line(&long).unwrap();
        assert_eq!(line.chars().count(), SUMMARY_LINE_MAX_CHARS + 1);
        assert!(line.ends_with('…'));
    }

    #[test]
    fn like_patterns_escape_wildcards() {
        assert_eq!(like_pattern("50%_a\\"), "%50\\%\\_a\\\\%");
    }
}
