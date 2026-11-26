//! B1-01: migrations and FTS (SRS §6.2).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{insert_session, segment};
use rusqlite::params;
use veilr_contract::{Channel, SessionId};
use veilr_store::migrations::{self, Migration, LATEST_VERSION};
use veilr_store::segments::{insert_segments, session_segments};
use veilr_store::{db, fts, StoreError};

#[test]
fn fresh_db_migrates_to_v1() {
    let dir = tempfile::tempdir().unwrap();
    let path = db::db_path(dir.path());
    let conn = db::open(&path).unwrap();
    assert_eq!(migrations::current_version(&conn).unwrap(), LATEST_VERSION);
    assert_eq!(LATEST_VERSION, 1);

    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type IN ('table') ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    for t in [
        "schema_migrations",
        "settings",
        "sessions",
        "segments",
        "exchanges",
        "rolling_summaries",
        "notes",
        "personal_docs",
        "personal_chunks",
        "fts_segments",
        "fts_notes",
        "fts_chunks",
    ] {
        assert!(
            tables.iter().any(|x| x == t),
            "missing table {t}: {tables:?}"
        );
    }
    let triggers: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(triggers, 9);
    drop(conn);

    // Re-opening is a no-op.
    let mut conn = db::open(&path).unwrap();
    assert!(migrations::migrate(&mut conn).unwrap().is_empty());
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM schema_migrations", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 1);
}

#[test]
fn newer_schema_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = db::db_path(dir.path());
    let conn = db::open(&path).unwrap();
    conn.execute(
        "INSERT INTO schema_migrations (version, applied_at) VALUES (99, 'x')",
        [],
    )
    .unwrap();
    drop(conn);
    match db::open(&path) {
        Err(StoreError::SchemaTooNew {
            found: 99,
            supported: 1,
        }) => {}
        other => panic!("expected SchemaTooNew, got {other:?}"),
    }
}

#[test]
fn failed_migration_rolls_back() {
    let mut conn = rusqlite::Connection::open_in_memory().unwrap();
    let list = [
        Migration {
            version: 1,
            sql: "CREATE TABLE a (x INTEGER);",
        },
        Migration {
            version: 2,
            sql: "CREATE TABLE b (x INTEGER); THIS IS NOT SQL;",
        },
    ];
    assert!(migrations::migrate_with(&mut conn, &list).is_err());
    assert_eq!(migrations::current_version(&conn).unwrap(), 1);
    let b: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name = 'b'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(b, 0, "table from the failed migration must not exist");
}

#[test]
fn foreign_keys_are_enforced() {
    let mut conn = db::open_in_memory().unwrap();
    let tx = conn.transaction().unwrap();
    let orphan = segment(SessionId::new(), 0, Channel::You, "orphan");
    assert!(insert_segments(&tx, &[orphan]).is_err());
}

#[test]
fn fts_finds_segments_and_notes_and_stays_in_sync() {
    let mut conn = db::open_in_memory().unwrap();
    let s1 = SessionId::new();
    let s2 = SessionId::new();
    insert_session(&conn, s1);
    insert_session(&conn, s2);

    let budget = segment(
        s1,
        1_000,
        Channel::Them,
        "What's the Q3 budget looking like?",
    );
    let other = segment(s1, 3_000, Channel::You, "Let me check the numbers.");
    let later = segment(s2, 0, Channel::Them, "Budgeting starts next week.");
    let tx = conn.transaction().unwrap();
    insert_segments(&tx, &[budget.clone(), other.clone(), later.clone()]).unwrap();
    // Retrying the same batch is a no-op (no duplicate rows, no duplicate FTS entries).
    insert_segments(&tx, std::slice::from_ref(&budget)).unwrap();
    tx.commit().unwrap();

    let hits = fts::search_segments(&conn, "budget", 10).unwrap();
    assert_eq!(
        hits.len(),
        2,
        "prefix match covers 'budget' and 'Budgeting'"
    );
    assert!(hits.contains(&budget.id) && hits.contains(&later.id));
    assert_eq!(
        fts::search_segments(&conn, "q3 budget", 10).unwrap(),
        vec![budget.id]
    );
    // FTS syntax in user input is treated literally, not as an error.
    assert!(fts::search_segments(&conn, "NEAR( \"-", 10)
        .unwrap()
        .is_empty());
    assert!(fts::search_segments(&conn, "   ", 10).unwrap().is_empty());

    assert_eq!(
        session_segments(&conn, s1).unwrap(),
        vec![budget.clone(), other]
    );

    // Notes.
    conn.execute(
        "INSERT INTO notes (session_id, markdown, model, created_at) VALUES (?1, ?2, 'm', 'now')",
        params![s1.to_string(), "## Decisions\n- Approve the hiring plan"],
    )
    .unwrap();
    assert_eq!(fts::search_notes(&conn, "hiring", 10).unwrap(), vec![s1]);

    // Update trigger: old text leaves the index, new text enters it.
    conn.execute(
        "UPDATE notes SET markdown = 'Revised: freeze hiring' WHERE session_id = ?1",
        [s1.to_string()],
    )
    .unwrap();
    assert!(fts::search_notes(&conn, "decisions", 10)
        .unwrap()
        .is_empty());
    assert_eq!(fts::search_notes(&conn, "freeze", 10).unwrap(), vec![s1]);

    // Personal chunks.
    conn.execute(
        "INSERT INTO personal_docs (id, kind, name, text, char_count, created_at) \
         VALUES ('d1', 'resume', 'cv.pdf', 'Rust engineer', 13, 'now')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO personal_chunks (id, doc_id, ord, text) VALUES ('c1', 'd1', 0, 'Five years of Rust')",
        [],
    )
    .unwrap();
    let chunk_hits: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM fts_chunks WHERE fts_chunks MATCH 'rust'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(chunk_hits, 1);

    // Delete trigger, via ON DELETE CASCADE.
    conn.execute("DELETE FROM sessions WHERE id = ?1", [s1.to_string()])
        .unwrap();
    assert_eq!(
        fts::search_segments(&conn, "budget", 10).unwrap(),
        vec![later.id]
    );
    assert!(fts::search_notes(&conn, "freeze", 10).unwrap().is_empty());
    conn.execute("DELETE FROM personal_docs WHERE id = 'd1'", [])
        .unwrap();
    let chunk_hits: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM fts_chunks WHERE fts_chunks MATCH 'rust'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(chunk_hits, 0);

    // Integrity check and rebuild both succeed.
    conn.execute_batch("INSERT INTO fts_segments(fts_segments) VALUES ('integrity-check');")
        .unwrap();
    fts::rebuild_all(&conn).unwrap();
    assert_eq!(
        fts::search_segments(&conn, "budget", 10).unwrap(),
        vec![later.id]
    );
}
