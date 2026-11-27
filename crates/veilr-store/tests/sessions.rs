//! B5: session rows, search, notes, summaries, retention, wipe and export at the store
//! level (SES-002, SES-005, SES-007, SES-008, SES-009, CTX-004).

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use rusqlite::Connection;
use time::macros::datetime;
use time::UtcOffset;
use veilr_contract::{
    Channel, Exchange, ExchangeStatus, ExportFormat, Mode, RequestId, SessionId, SessionNotes,
    SessionStatus, SttEngineId, Tier,
};
use veilr_store::export::{render, RenderOpts};
use veilr_store::segments::insert_segments;
use veilr_store::sessions::{self, NewSession, RollingSummary};

fn db() -> Connection {
    veilr_store::db::open_in_memory().unwrap()
}

fn new_session(conn: &Connection, title: &str, started_at: &str) -> SessionId {
    let id = SessionId::new();
    sessions::insert(
        conn,
        &NewSession {
            id,
            title: title.into(),
            started_at: started_at.into(),
            stt_engine: SttEngineId::Deepgram,
            personal_context_on: true,
        },
    )
    .unwrap();
    id
}

fn add_segments(conn: &mut Connection, id: SessionId, lines: &[(u64, Channel, &str)]) {
    let segs: Vec<_> = lines
        .iter()
        .map(|(t, c, text)| common::segment(id, *t, *c, text))
        .collect();
    let tx = conn.transaction().unwrap();
    insert_segments(&tx, &segs).unwrap();
    tx.commit().unwrap();
}

fn notes(md: &str) -> SessionNotes {
    SessionNotes {
        suggested_title: Some("Q3 budget review".into()),
        markdown: md.into(),
        model: "smart-model".into(),
        created_at: "2026-11-27T10:31:00Z".into(),
    }
}

#[test]
fn lifecycle_heartbeat_and_durations() {
    let conn = db();
    let id = new_session(&conn, "Standup", "2026-11-27T10:00:00Z");
    let s = sessions::summary(&conn, id).unwrap().unwrap();
    assert_eq!(s.status, SessionStatus::Active);
    assert_eq!(s.duration_ms, 0);

    assert!(sessions::heartbeat(&conn, id, "2026-11-27T10:00:10Z").unwrap());
    assert_eq!(
        sessions::heartbeat_at(&conn, id).unwrap().as_deref(),
        Some("2026-11-27T10:00:10Z")
    );
    // An interrupted session's duration runs to its last heartbeat.
    assert_eq!(
        sessions::summary(&conn, id).unwrap().unwrap().duration_ms,
        10_000
    );
    assert_eq!(
        sessions::with_status(&conn, SessionStatus::Active)
            .unwrap()
            .len(),
        1
    );

    assert!(sessions::set_status(
        &conn,
        id,
        SessionStatus::Ended,
        Some("2026-11-27T10:30:00Z")
    )
    .unwrap());
    let s = sessions::summary(&conn, id).unwrap().unwrap();
    assert_eq!(s.status, SessionStatus::Ended);
    assert_eq!(s.duration_ms, 30 * 60_000);
    // Heartbeats only touch active sessions.
    assert!(!sessions::heartbeat(&conn, id, "2026-11-27T11:00:00Z").unwrap());
    assert!(sessions::with_status(&conn, SessionStatus::Active)
        .unwrap()
        .is_empty());

    assert!(sessions::reactivate(&conn, id, "2026-11-27T12:00:00Z").unwrap());
    let s = sessions::summary(&conn, id).unwrap().unwrap();
    assert_eq!(s.status, SessionStatus::Active);
    assert_eq!(s.ended_at, None);

    assert!(!sessions::set_status(&conn, SessionId::new(), SessionStatus::Ended, None).unwrap());
}

#[test]
fn list_searches_titles_transcripts_and_notes_newest_first() {
    let mut conn = db();
    let a = new_session(&conn, "Budget call", "2026-11-25T10:00:00Z");
    let b = new_session(&conn, "Standup", "2026-11-26T10:00:00Z");
    let c = new_session(&conn, "1:1 with Sam", "2026-11-27T10:00:00Z");
    add_segments(
        &mut conn,
        b,
        &[(0, Channel::Them, "The invoices are late again")],
    );
    sessions::upsert_notes(
        &conn,
        c,
        &notes("## Summary\nTalked about hiring a designer."),
    )
    .unwrap();

    let ids =
        |v: Vec<veilr_contract::SessionSummary>| v.into_iter().map(|s| s.id).collect::<Vec<_>>();
    assert_eq!(ids(sessions::list(&conn, None, 10, 0).unwrap()), [c, b, a]);
    assert_eq!(ids(sessions::list(&conn, None, 1, 1).unwrap()), [b]);
    assert_eq!(
        ids(sessions::list(&conn, Some("budget"), 10, 0).unwrap()),
        [a]
    );
    assert_eq!(
        ids(sessions::list(&conn, Some("invoice"), 10, 0).unwrap()),
        [b]
    );
    assert_eq!(
        ids(sessions::list(&conn, Some("designer"), 10, 0).unwrap()),
        [c]
    );
    assert!(sessions::list(&conn, Some("nothing here"), 10, 0)
        .unwrap()
        .is_empty());
    // FTS operators and LIKE wildcards are taken literally.
    assert!(sessions::list(&conn, Some("% NEAR \""), 10, 0)
        .unwrap()
        .is_empty());
    assert_eq!(sessions::list(&conn, Some("   "), 10, 0).unwrap().len(), 3);

    let s = sessions::summary(&conn, c).unwrap().unwrap();
    assert_eq!(
        s.summary_line.as_deref(),
        Some("Talked about hiring a designer.")
    );
}

#[test]
fn rename_and_delete_cascade_to_everything() {
    let mut conn = db();
    let id = new_session(&conn, "Old", "2026-11-27T10:00:00Z");
    add_segments(&mut conn, id, &[(0, Channel::You, "unique-word-zebra")]);
    sessions::upsert_notes(&conn, id, &notes("## Summary\nzebra notes")).unwrap();
    sessions::insert_summary(
        &conn,
        id,
        &RollingSummary {
            t_from_ms: 0,
            t_to_ms: 600_000,
            text: "- zebra".into(),
        },
    )
    .unwrap();
    veilr_store::exchanges::insert_exchange(&conn, id, &exchange()).unwrap();

    assert!(sessions::rename(&conn, id, "New").unwrap());
    assert_eq!(sessions::summary(&conn, id).unwrap().unwrap().title, "New");
    assert!(!sessions::rename(&conn, SessionId::new(), "x").unwrap());

    assert!(sessions::delete(&conn, id).unwrap());
    assert!(!sessions::delete(&conn, id).unwrap());
    for table in ["segments", "notes", "rolling_summaries", "exchanges"] {
        let n: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "{table}");
    }
    assert!(veilr_store::fts::search_segments(&conn, "zebra", 10)
        .unwrap()
        .is_empty());
    assert!(veilr_store::fts::search_notes(&conn, "zebra", 10)
        .unwrap()
        .is_empty());
}

#[test]
fn notes_upsert_and_rolling_summaries_in_order() {
    let conn = db();
    let id = new_session(&conn, "T", "2026-11-27T10:00:00Z");
    assert!(sessions::notes(&conn, id).unwrap().is_none());
    sessions::upsert_notes(&conn, id, &notes("first")).unwrap();
    sessions::upsert_notes(&conn, id, &notes("second")).unwrap();
    assert_eq!(
        sessions::notes(&conn, id).unwrap().unwrap().markdown,
        "second"
    );
    assert_eq!(
        veilr_store::fts::search_notes(&conn, "first", 5)
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        veilr_store::fts::search_notes(&conn, "second", 5).unwrap(),
        [id]
    );

    for (from, text) in [(600_000, "b"), (0, "a")] {
        sessions::insert_summary(
            &conn,
            id,
            &RollingSummary {
                t_from_ms: from,
                t_to_ms: from + 600_000,
                text: text.into(),
            },
        )
        .unwrap();
    }
    let s = sessions::summaries(&conn, id).unwrap();
    assert_eq!(
        s.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(),
        ["a", "b"]
    );
}

#[test]
fn retention_deletes_old_finished_sessions_only() {
    let conn = db();
    let old = new_session(&conn, "Old", "2026-10-01T10:00:00Z");
    sessions::set_status(
        &conn,
        old,
        SessionStatus::Ended,
        Some("2026-10-01T11:00:00Z"),
    )
    .unwrap();
    let old_recovered = new_session(&conn, "Old recovered", "2026-10-02T10:00:00Z");
    sessions::set_status(&conn, old_recovered, SessionStatus::Recovered, None).unwrap();
    let old_active = new_session(&conn, "Interrupted", "2026-10-03T10:00:00Z");
    let recent = new_session(&conn, "Recent", "2026-11-26T10:00:00Z");
    sessions::set_status(&conn, recent, SessionStatus::Ended, None).unwrap();

    let n = sessions::delete_finished_before(&conn, datetime!(2026-11-01 00:00 UTC)).unwrap();
    assert_eq!(n, 2);
    let left: Vec<_> = sessions::list(&conn, None, 10, 0)
        .unwrap()
        .into_iter()
        .map(|s| s.id)
        .collect();
    assert_eq!(left, [recent, old_active]);
}

#[test]
fn wipe_removes_every_row_and_leaves_an_empty_database() {
    let dir = tempfile::tempdir().unwrap();
    let path = veilr_store::db::db_path(dir.path());
    let mut conn = veilr_store::db::open(&path).unwrap();
    let id = new_session(&conn, "Secret meeting", "2026-11-27T10:00:00Z");
    add_segments(
        &mut conn,
        id,
        &[(0, Channel::Them, "the launch code is swordfish")],
    );
    sessions::upsert_notes(&conn, id, &notes("swordfish")).unwrap();
    veilr_store::settings::write(&conn, &veilr_contract::Settings::default()).unwrap();
    conn.execute(
        "INSERT INTO personal_docs (id, kind, name, text, char_count, created_at) \
         VALUES ('d', 'profile', 'About me', 'swordfish fan', 13, 'x')",
        [],
    )
    .unwrap();

    sessions::wipe_all_rows(&conn).unwrap();
    for table in [
        "sessions",
        "segments",
        "exchanges",
        "rolling_summaries",
        "notes",
        "personal_docs",
        "personal_chunks",
        "settings",
    ] {
        let n: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "{table}");
    }
    assert!(veilr_store::fts::search_segments(&conn, "swordfish", 5)
        .unwrap()
        .is_empty());
    drop(conn);
    // Nothing of the old text is left anywhere in the file or its WAL.
    for name in ["veilr.db", "veilr.db-wal"] {
        if let Ok(bytes) = std::fs::read(dir.path().join(name)) {
            assert!(
                !bytes.windows(9).any(|w| w == b"swordfish"),
                "{name} still holds deleted text"
            );
        }
    }
}

fn exchange() -> Exchange {
    Exchange {
        id: RequestId::new(),
        thread_id: None,
        mode: Mode::Say,
        tier: Tier::Fast,
        provider: "mock".into(),
        model: "fast-model".into(),
        user_text: None,
        response_text: "Say: **we can ship Friday**.".into(),
        status: ExchangeStatus::Done,
        error_code: None,
        input_tokens: Some(100),
        output_tokens: Some(9),
        first_token_ms: Some(400),
        total_ms: Some(900),
        created_at: "2026-11-27T10:05:00Z".into(),
    }
}

fn export_fixture() -> veilr_contract::SessionDetail {
    let mut conn = db();
    let id = new_session(&conn, "Q3 budget review", "2026-11-27T10:00:00Z");
    add_segments(
        &mut conn,
        id,
        &[
            (2_000, Channel::Them, "Can we close the Q3 budget today?"),
            (6_000, Channel::You, "Yes, if marketing confirms by noon."),
            (
                65_000,
                Channel::Them,
                "Great. Can you send the summary to Priya?",
            ),
        ],
    );
    // One echo line, left out of the export.
    let mut echo = common::segment(id, 3_000, Channel::You, "Can we close the Q3 budget today?");
    echo.is_echo = true;
    let tx = conn.transaction().unwrap();
    insert_segments(&tx, &[echo]).unwrap();
    tx.commit().unwrap();
    veilr_store::exchanges::insert_exchange(&conn, id, &exchange()).unwrap();
    let mut asked = exchange();
    asked.id = RequestId::new();
    asked.mode = Mode::Ask;
    asked.tier = Tier::Smart;
    asked.model = "smart-model".into();
    asked.user_text = Some("What's the deadline?".into());
    asked.response_text = String::new();
    asked.status = ExchangeStatus::Cancelled;
    asked.created_at = "2026-11-27T10:06:00Z".into();
    veilr_store::exchanges::insert_exchange(&conn, id, &asked).unwrap();
    sessions::upsert_notes(
        &conn,
        id,
        &notes(
            "## Summary\nThe Q3 budget closes today if marketing confirms.\n\n\
             ## Key points\n- Marketing must confirm by **noon**.\n\n\
             ## Decisions\nNone recorded.\n\n\
             ## Action items\n- You: send the summary to Priya\n\n\
             ## Follow-ups\nNone recorded.",
        ),
    )
    .unwrap();
    sessions::set_status(
        &conn,
        id,
        SessionStatus::Ended,
        Some("2026-11-27T10:31:05Z"),
    )
    .unwrap();
    sessions::detail(&conn, id).unwrap().unwrap()
}

#[test]
fn export_markdown_matches_snapshot() {
    let d = export_fixture();
    let md = render(
        &d,
        RenderOpts {
            format: ExportFormat::Markdown,
            include_exchanges: true,
            offset: UtcOffset::UTC,
        },
    );
    insta::assert_snapshot!("export_markdown", md);
}

#[test]
fn export_text_without_exchanges_matches_snapshot() {
    let d = export_fixture();
    let txt = render(
        &d,
        RenderOpts {
            format: ExportFormat::Text,
            include_exchanges: false,
            offset: UtcOffset::UTC,
        },
    );
    assert!(!txt.contains("AI exchanges"));
    insta::assert_snapshot!("export_text", txt);
}

#[test]
fn export_without_notes_or_transcript_says_so() {
    let conn = db();
    let id = new_session(&conn, "Empty", "2026-11-27T10:00:00Z");
    let d = sessions::detail(&conn, id).unwrap().unwrap();
    let md = render(
        &d,
        RenderOpts {
            format: ExportFormat::Markdown,
            include_exchanges: true,
            offset: UtcOffset::UTC,
        },
    );
    assert!(md.contains("No notes were generated"));
    assert!(md.contains("No AI requests were made"));
    assert!(md.contains("Nothing was transcribed"));
}
