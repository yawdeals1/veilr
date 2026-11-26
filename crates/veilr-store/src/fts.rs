//! Full-text search over transcripts, notes and personal-context chunks (SES-005).

use rusqlite::Connection;
use uuid::Uuid;
use veilr_contract::{SegmentId, SessionId};

use crate::error::Result;

/// Turns free text typed by the user into a safe FTS5 query: each word is quoted (so
/// FTS operators like `AND`, `NEAR`, `-` or `"` are taken literally) and prefix-matched,
/// and all words must match. Returns `None` if there are no words.
pub fn to_match_query(input: &str) -> Option<String> {
    let terms: Vec<String> = input
        .split_whitespace()
        .map(|w| format!("\"{}\"*", w.replace('"', "\"\"")))
        .collect();
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" "))
    }
}

fn parse_uuid(s: &str) -> Option<Uuid> {
    Uuid::parse_str(s).ok()
}

/// Segment ids whose text matches `query`, best match first.
pub fn search_segments(conn: &Connection, query: &str, limit: u32) -> Result<Vec<SegmentId>> {
    let Some(q) = to_match_query(query) else {
        return Ok(Vec::new());
    };
    let mut stmt = conn.prepare_cached(
        "SELECT s.id FROM fts_segments f JOIN segments s ON s.rowid = f.rowid \
         WHERE fts_segments MATCH ?1 ORDER BY f.rank LIMIT ?2",
    )?;
    let rows = stmt.query_map(rusqlite::params![q, limit], |r| r.get::<_, String>(0))?;
    let mut out = Vec::new();
    for id in rows {
        if let Some(u) = parse_uuid(&id?) {
            out.push(SegmentId(u));
        }
    }
    Ok(out)
}

/// Session ids whose notes match `query`, best match first.
pub fn search_notes(conn: &Connection, query: &str, limit: u32) -> Result<Vec<SessionId>> {
    let Some(q) = to_match_query(query) else {
        return Ok(Vec::new());
    };
    let mut stmt = conn.prepare_cached(
        "SELECT n.session_id FROM fts_notes f JOIN notes n ON n.rowid = f.rowid \
         WHERE fts_notes MATCH ?1 ORDER BY f.rank LIMIT ?2",
    )?;
    let rows = stmt.query_map(rusqlite::params![q, limit], |r| r.get::<_, String>(0))?;
    let mut out = Vec::new();
    for id in rows {
        if let Some(u) = parse_uuid(&id?) {
            out.push(SessionId(u));
        }
    }
    Ok(out)
}

/// Rebuilds every FTS index from its content table. Run after `VACUUM`, which may
/// renumber the implicit rowids the indexes point at.
pub fn rebuild_all(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "INSERT INTO fts_segments(fts_segments) VALUES ('rebuild');
         INSERT INTO fts_notes(fts_notes) VALUES ('rebuild');
         INSERT INTO fts_chunks(fts_chunks) VALUES ('rebuild');",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_query_quotes_and_prefixes() {
        assert_eq!(to_match_query("  "), None);
        assert_eq!(
            to_match_query("budget NEAR q3"),
            Some("\"budget\"* \"NEAR\"* \"q3\"*".into())
        );
        assert_eq!(
            to_match_query("say \"hi\""),
            Some("\"say\"* \"\"\"hi\"\"\"*".into())
        );
    }
}
