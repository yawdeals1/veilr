//! Full-text search over transcripts, notes and personal-context chunks (SES-005,
//! PCX-005).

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

/// Turns keywords into an FTS5 query that matches any of them: each term is quoted
/// (so FTS operators are taken literally) and joined with `OR`. Terms of four or more
/// characters are prefix-matched, so "invoice" also finds "invoices". Returns `None`
/// if no term has a letter or digit in it.
pub fn to_any_query(terms: &[String]) -> Option<String> {
    let parts: Vec<String> = terms
        .iter()
        .map(|t| t.trim())
        .filter(|t| t.chars().any(char::is_alphanumeric))
        .map(|t| {
            let q = format!("\"{}\"", t.replace('"', "\"\""));
            if t.chars().count() >= 4 {
                q + "*"
            } else {
                q
            }
        })
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" OR "))
    }
}

/// A personal-context chunk returned by [`search_chunks`].
#[derive(Debug, Clone, PartialEq)]
pub struct ChunkHit {
    /// Name of the document the chunk comes from.
    pub doc_name: String,
    /// Position of the chunk in its document, from 0.
    pub ord: u32,
    /// Chunk text.
    pub text: String,
    /// BM25 score; lower is a better match (SQLite's sign convention).
    pub score: f64,
}

/// Reference-document chunks matching any of `terms`, best BM25 match first (PCX-005).
pub fn search_chunks(conn: &Connection, terms: &[String], limit: u32) -> Result<Vec<ChunkHit>> {
    let Some(q) = to_any_query(terms) else {
        return Ok(Vec::new());
    };
    let mut stmt = conn.prepare_cached(
        "SELECT d.name, c.ord, c.text, bm25(fts_chunks) AS score          FROM fts_chunks f          JOIN personal_chunks c ON c.rowid = f.rowid          JOIN personal_docs d ON d.id = c.doc_id          WHERE fts_chunks MATCH ?1          ORDER BY score, d.created_at, c.ord LIMIT ?2",
    )?;
    let rows = stmt.query_map(rusqlite::params![q, limit], |r| {
        Ok(ChunkHit {
            doc_name: r.get(0)?,
            ord: u32::try_from(r.get::<_, i64>(1)?).unwrap_or(u32::MAX),
            text: r.get(2)?,
            score: r.get(3)?,
        })
    })?;
    let mut out = Vec::new();
    for hit in rows {
        out.push(hit?);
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

    #[test]
    fn any_query_ors_terms_and_prefixes_long_ones() {
        let t = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(to_any_query(&t(&[])), None);
        assert_eq!(to_any_query(&t(&["--", " "])), None);
        assert_eq!(
            to_any_query(&t(&["tax", "invoice", "NEAR"])),
            Some("\"tax\" OR \"invoice\"* OR \"NEAR\"*".into())
        );
        assert_eq!(to_any_query(&t(&["a\"b"])), Some("\"a\"\"b\"".into()));
    }
}
