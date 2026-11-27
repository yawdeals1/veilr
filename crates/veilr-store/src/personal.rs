//! Personal-context documents (PCX-001..003, SRS §6.2 `personal_docs`).
//!
//! Only extracted text is stored, never the original file (PCX-002). There is at most
//! one profile and one résumé: saving a new one replaces the old. Text extraction and
//! the limits on size and count live in `veilr-context`; this module only reads and
//! writes rows. Reference documents are stored with their search chunks (PCX-004),
//! which [`crate::fts::search_chunks`] ranks with BM25 (PCX-005).

use rusqlite::{params, Connection, OptionalExtension, Row};
use uuid::Uuid;
use veilr_contract::{DocId, PersonalDoc, PersonalDocKind, SessionId};

use crate::clock::now_rfc3339;
use crate::error::Result;
use crate::segments::{from_wire, wire};

fn row_to_doc(r: &Row<'_>) -> rusqlite::Result<Option<PersonalDoc>> {
    let id: String = r.get(0)?;
    let kind: String = r.get(1)?;
    let name: String = r.get(2)?;
    let char_count: i64 = r.get(3)?;
    let created_at: String = r.get(4)?;
    let (Ok(id), Some(kind)) = (Uuid::parse_str(&id), from_wire(&kind)) else {
        return Ok(None);
    };
    Ok(Some(PersonalDoc {
        id: DocId(id),
        kind,
        name,
        char_count: u32::try_from(char_count).unwrap_or(u32::MAX),
        created_at,
    }))
}

/// All documents: profile, résumé, then references, oldest first within a kind.
/// Rows that fail to parse are skipped.
pub fn list_docs(conn: &Connection) -> Result<Vec<PersonalDoc>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, kind, name, char_count, created_at FROM personal_docs \
         ORDER BY CASE kind WHEN 'profile' THEN 0 WHEN 'resume' THEN 1 ELSE 2 END, \
                  created_at, id",
    )?;
    let rows = stmt.query_map([], row_to_doc)?;
    let mut out = Vec::new();
    for r in rows {
        if let Some(d) = r? {
            out.push(d);
        }
    }
    Ok(out)
}

/// Number of documents of a kind.
pub fn count_kind(conn: &Connection, kind: PersonalDocKind) -> Result<u32> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM personal_docs WHERE kind = ?1",
        [wire(&kind)],
        |r| r.get(0),
    )?;
    Ok(u32::try_from(n).unwrap_or(u32::MAX))
}

/// Inserts a document and returns its id. For profiles and résumés, any existing
/// document of the same kind is deleted in the same transaction.
pub fn insert_doc(
    conn: &mut Connection,
    kind: PersonalDocKind,
    name: &str,
    text: &str,
) -> Result<DocId> {
    insert_doc_with_chunks(conn, kind, name, text, &[])
}

/// [`insert_doc`] plus the document's search chunks (PCX-004), in one transaction, so a
/// reference document is never stored without them.
pub fn insert_doc_with_chunks(
    conn: &mut Connection,
    kind: PersonalDocKind,
    name: &str,
    text: &str,
    chunks: &[String],
) -> Result<DocId> {
    let id = DocId::new();
    let chars = i64::try_from(text.chars().count()).unwrap_or(i64::MAX);
    let tx = conn.transaction()?;
    if kind != PersonalDocKind::Reference {
        tx.execute("DELETE FROM personal_docs WHERE kind = ?1", [wire(&kind)])?;
    }
    tx.execute(
        "INSERT INTO personal_docs (id, kind, name, text, char_count, created_at)          VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            id.to_string(),
            wire(&kind),
            name,
            text,
            chars,
            now_rfc3339()
        ],
    )?;
    insert_chunks(&tx, id, chunks)?;
    tx.commit()?;
    Ok(id)
}

/// Adds search chunks to a document, numbered from 0 in order. The FTS index follows
/// through the `personal_chunks` triggers.
pub fn insert_chunks(conn: &Connection, doc: DocId, chunks: &[String]) -> Result<()> {
    let mut stmt = conn.prepare_cached(
        "INSERT INTO personal_chunks (id, doc_id, ord, text) VALUES (?1, ?2, ?3, ?4)",
    )?;
    for (ord, text) in chunks.iter().enumerate() {
        let ord = i64::try_from(ord).unwrap_or(i64::MAX);
        stmt.execute(params![
            Uuid::now_v7().to_string(),
            doc.to_string(),
            ord,
            text
        ])?;
    }
    Ok(())
}

/// Reference documents that have no chunks yet (stored before chunking existed), with
/// their text, so they can be chunked once.
pub fn references_without_chunks(conn: &Connection) -> Result<Vec<(DocId, String)>> {
    let mut stmt = conn.prepare_cached(
        "SELECT d.id, d.text FROM personal_docs d          WHERE d.kind = 'reference'            AND NOT EXISTS (SELECT 1 FROM personal_chunks c WHERE c.doc_id = d.id)",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = Vec::new();
    for row in rows {
        let (id, text) = row?;
        if let Ok(u) = Uuid::parse_str(&id) {
            out.push((DocId(u), text));
        }
    }
    Ok(out)
}

/// Number of chunks stored for a document.
pub fn chunk_count(conn: &Connection, doc: DocId) -> Result<u32> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM personal_chunks WHERE doc_id = ?1",
        [doc.to_string()],
        |r| r.get(0),
    )?;
    Ok(u32::try_from(n).unwrap_or(u32::MAX))
}

/// Whether personal context is on for a session (PCX-007), or `None` if the session
/// doesn't exist.
pub fn session_personal_context(conn: &Connection, session: SessionId) -> Result<Option<bool>> {
    Ok(conn
        .query_row(
            "SELECT personal_context_on FROM sessions WHERE id = ?1",
            [session.to_string()],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .map(|v| v != 0))
}

/// Sets the per-session personal-context override (PCX-007). Returns whether the
/// session exists.
pub fn set_session_personal_context(
    conn: &Connection,
    session: SessionId,
    on: bool,
) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE sessions SET personal_context_on = ?2 WHERE id = ?1",
        params![session.to_string(), i64::from(on)],
    )? > 0)
}

/// Deletes every document of a kind (an emptied profile). Returns how many went.
pub fn delete_kind(conn: &Connection, kind: PersonalDocKind) -> Result<usize> {
    Ok(conn.execute("DELETE FROM personal_docs WHERE kind = ?1", [wire(&kind)])?)
}

/// Deletes one document (and its chunks, by cascade). Returns whether it existed.
pub fn delete_doc(conn: &Connection, id: DocId) -> Result<bool> {
    Ok(conn.execute("DELETE FROM personal_docs WHERE id = ?1", [id.to_string()])? > 0)
}

/// The text of the newest document of a kind (the profile or the résumé).
pub fn latest_text(conn: &Connection, kind: PersonalDocKind) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT text FROM personal_docs WHERE kind = ?1 \
             ORDER BY created_at DESC, id DESC LIMIT 1",
            [wire(&kind)],
            |r| r.get(0),
        )
        .optional()?)
}

/// The text of one document.
pub fn doc_text(conn: &Connection, id: DocId) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT text FROM personal_docs WHERE id = ?1",
            [id.to_string()],
            |r| r.get(0),
        )
        .optional()?)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn conn() -> Connection {
        let mut c = Connection::open_in_memory().unwrap();
        crate::migrations::migrate(&mut c).unwrap();
        c.execute_batch("PRAGMA foreign_keys = ON").unwrap();
        c
    }

    #[test]
    fn profile_and_resume_replace_references_accumulate() {
        let mut c = conn();
        insert_doc(&mut c, PersonalDocKind::Profile, "About me", "v1").unwrap();
        insert_doc(&mut c, PersonalDocKind::Profile, "About me", "v2").unwrap();
        insert_doc(&mut c, PersonalDocKind::Resume, "cv.pdf", "résumé").unwrap();
        insert_doc(&mut c, PersonalDocKind::Reference, "a.md", "a").unwrap();
        let b = insert_doc(&mut c, PersonalDocKind::Reference, "b.md", "b").unwrap();

        let docs = list_docs(&c).unwrap();
        let kinds: Vec<_> = docs.iter().map(|d| d.kind).collect();
        assert_eq!(
            kinds,
            [
                PersonalDocKind::Profile,
                PersonalDocKind::Resume,
                PersonalDocKind::Reference,
                PersonalDocKind::Reference
            ]
        );
        assert_eq!(docs[1].char_count, 6, "counts characters, not bytes");
        assert_eq!(
            latest_text(&c, PersonalDocKind::Profile)
                .unwrap()
                .as_deref(),
            Some("v2")
        );
        assert_eq!(count_kind(&c, PersonalDocKind::Reference).unwrap(), 2);

        assert!(delete_doc(&c, b).unwrap());
        assert!(!delete_doc(&c, b).unwrap());
        assert_eq!(doc_text(&c, b).unwrap(), None);
        assert_eq!(delete_kind(&c, PersonalDocKind::Profile).unwrap(), 1);
        assert_eq!(latest_text(&c, PersonalDocKind::Profile).unwrap(), None);
    }

    #[test]
    fn chunks_are_stored_searched_and_cascade_on_delete() {
        let mut c = conn();
        let chunks = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let a = insert_doc_with_chunks(
            &mut c,
            PersonalDocKind::Reference,
            "billing.md",
            "whole text",
            &chunks(&[
                "Invoices in euros need the VAT field mapped to tax_code.",
                "Payment retries use exponential backoff with jitter.",
            ]),
        )
        .unwrap();
        insert_doc(
            &mut c,
            PersonalDocKind::Reference,
            "old.md",
            "no chunks yet",
        )
        .unwrap();
        assert_eq!(chunk_count(&c, a).unwrap(), 2);
        let missing = references_without_chunks(&c).unwrap();
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].1, "no chunks yet");

        let terms = chunks(&["retries", "timeout", "payment"]);
        let hits = crate::fts::search_chunks(&c, &terms, 3).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].doc_name.as_str(), hits[0].ord), ("billing.md", 1));

        assert!(delete_doc(&c, a).unwrap());
        assert_eq!(chunk_count(&c, a).unwrap(), 0);
        assert!(crate::fts::search_chunks(&c, &terms, 3).unwrap().is_empty());
    }

    #[test]
    fn session_personal_context_override() {
        let c = conn();
        let s = SessionId::new();
        assert_eq!(session_personal_context(&c, s).unwrap(), None);
        assert!(!set_session_personal_context(&c, s, false).unwrap());
        c.execute(
            "INSERT INTO sessions (id, title, status, started_at, heartbeat_at, stt_engine)              VALUES (?1, 'T', 'active', 'x', 'x', 'deepgram')",
            [s.to_string()],
        )
        .unwrap();
        assert_eq!(session_personal_context(&c, s).unwrap(), Some(true));
        assert!(set_session_personal_context(&c, s, false).unwrap());
        assert_eq!(session_personal_context(&c, s).unwrap(), Some(false));
    }
}
