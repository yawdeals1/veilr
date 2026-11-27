//! AI exchanges of a session (SRS §6.2 `exchanges`, LLM-010).
//!
//! One row per request: mode, tier, provider, model, the typed question, the response
//! text, the outcome, and token usage plus latency to first token and total latency,
//! kept locally for the user's own reference.

use rusqlite::{params, Connection, Row};
use uuid::Uuid;
use veilr_contract::{Exchange, RequestId, SessionId, ThreadId};

use crate::error::Result;
use crate::segments::{from_wire, wire};

fn opt_u32(v: Option<i64>) -> Option<u32> {
    v.and_then(|n| u32::try_from(n).ok())
}

fn opt_u64(v: Option<i64>) -> Option<u64> {
    v.and_then(|n| u64::try_from(n).ok())
}

fn opt_i64<T: TryInto<i64>>(v: Option<T>) -> Option<i64> {
    v.and_then(|n| n.try_into().ok())
}

/// Stores one exchange of `session`. Storing the same request id again is a no-op.
pub fn insert_exchange(conn: &Connection, session: SessionId, ex: &Exchange) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO exchanges (id, session_id, thread_id, mode, tier, provider, model, \
         user_text, response_text, status, error_code, input_tokens, output_tokens, \
         first_token_ms, total_ms, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16) \
         ON CONFLICT(id) DO NOTHING",
    )?
    .execute(params![
        ex.id.to_string(),
        session.to_string(),
        ex.thread_id.map(|t| t.to_string()),
        wire(&ex.mode),
        wire(&ex.tier),
        ex.provider,
        ex.model,
        ex.user_text,
        ex.response_text,
        wire(&ex.status),
        ex.error_code.as_ref().map(wire),
        opt_i64(ex.input_tokens),
        opt_i64(ex.output_tokens),
        opt_i64(ex.first_token_ms),
        opt_i64(ex.total_ms),
        ex.created_at,
    ])?;
    Ok(())
}

fn row_to_exchange(r: &Row<'_>) -> rusqlite::Result<Option<Exchange>> {
    let id: String = r.get(0)?;
    let thread: Option<String> = r.get(1)?;
    let (Ok(id), Some(mode), Some(tier), Some(status)) = (
        Uuid::parse_str(&id),
        from_wire(&r.get::<_, String>(2)?),
        from_wire(&r.get::<_, String>(3)?),
        from_wire(&r.get::<_, String>(8)?),
    ) else {
        return Ok(None);
    };
    Ok(Some(Exchange {
        id: RequestId(id),
        thread_id: thread.and_then(|t| Uuid::parse_str(&t).ok()).map(ThreadId),
        mode,
        tier,
        provider: r.get(4)?,
        model: r.get(5)?,
        user_text: r.get(6)?,
        response_text: r.get(7)?,
        status,
        error_code: r.get::<_, Option<String>>(9)?.and_then(|c| from_wire(&c)),
        input_tokens: opt_u32(r.get(10)?),
        output_tokens: opt_u32(r.get(11)?),
        first_token_ms: opt_u64(r.get(12)?),
        total_ms: opt_u64(r.get(13)?),
        created_at: r.get(14)?,
    }))
}

/// A session's exchanges, oldest first. Rows that fail to parse are skipped.
pub fn session_exchanges(conn: &Connection, session: SessionId) -> Result<Vec<Exchange>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, thread_id, mode, tier, provider, model, user_text, response_text, \
         status, error_code, input_tokens, output_tokens, first_token_ms, total_ms, \
         created_at FROM exchanges WHERE session_id = ?1 ORDER BY created_at, id",
    )?;
    let rows = stmt.query_map([session.to_string()], row_to_exchange)?;
    let mut out = Vec::new();
    for r in rows {
        if let Some(e) = r? {
            out.push(e);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use veilr_contract::{ErrorCode, ExchangeStatus, Mode, Tier};

    #[test]
    fn round_trip() {
        let mut c = Connection::open_in_memory().unwrap();
        crate::migrations::migrate(&mut c).unwrap();
        c.execute_batch("PRAGMA foreign_keys = ON").unwrap();
        let s = SessionId::new();
        c.execute(
            "INSERT INTO sessions (id, title, status, started_at, heartbeat_at, stt_engine) \
             VALUES (?1, 'T', 'active', 'x', 'x', 'deepgram')",
            [s.to_string()],
        )
        .unwrap();
        let done = Exchange {
            id: RequestId::new(),
            thread_id: Some(ThreadId::new()),
            mode: Mode::FollowUp,
            tier: Tier::Smart,
            provider: "openai".into(),
            model: "gpt-x".into(),
            user_text: Some("and then?".into()),
            response_text: "Then this.".into(),
            status: ExchangeStatus::Done,
            error_code: None,
            input_tokens: Some(120),
            output_tokens: Some(8),
            first_token_ms: Some(350),
            total_ms: Some(900),
            created_at: "2026-11-27T10:00:00.000Z".into(),
        };
        let failed = Exchange {
            id: RequestId::new(),
            thread_id: None,
            mode: Mode::Say,
            status: ExchangeStatus::Error,
            error_code: Some(ErrorCode::RateLimited),
            user_text: None,
            response_text: String::new(),
            input_tokens: None,
            output_tokens: None,
            first_token_ms: None,
            total_ms: Some(40),
            created_at: "2026-11-27T10:01:00.000Z".into(),
            ..done.clone()
        };
        insert_exchange(&c, s, &done).unwrap();
        insert_exchange(&c, s, &done).unwrap();
        insert_exchange(&c, s, &failed).unwrap();
        assert_eq!(session_exchanges(&c, s).unwrap(), [done, failed]);
        assert!(
            insert_exchange(
                &c,
                SessionId::new(),
                &Exchange {
                    id: RequestId::new(),
                    ..session_exchanges(&c, s).unwrap()[0].clone()
                }
            )
            .is_err(),
            "unknown sessions are rejected by the foreign key"
        );
    }
}
