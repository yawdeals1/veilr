//! Personal-context documents (PCX-001..003, SRS §6.2 `personal_docs`).
//!
//! Only extracted text is stored, never the original file (PCX-002). There is at most
//! one profile and one résumé: saving a new one replaces the old. Text extraction and
//! the limits on size and count live in `veilr-context`; this module only reads and
//! writes rows.

use rusqlite::{params, Connection, OptionalExtension, Row};
use uuid::Uuid;
use veilr_contract::{DocId, PersonalDoc, PersonalDocKind};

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
    let id = DocId::new();
    let chars = i64::try_from(text.chars().count()).unwrap_or(i64::MAX);
    let tx = conn.transaction()?;
    if kind != PersonalDocKind::Reference {
        tx.execute("DELETE FROM personal_docs WHERE kind = ?1", [wire(&kind)])?;
    }
    tx.execute(
        "INSERT INTO personal_docs (id, kind, name, text, char_count, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            id.to_string(),
            wire(&kind),
            name,
            text,
            chars,
            now_rfc3339()
        ],
    )?;
    tx.commit()?;
    Ok(id)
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
}
