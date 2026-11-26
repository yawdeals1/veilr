//! Schema migration runner (SRS §6.2).
//!
//! Each migration runs in its own transaction together with its `schema_migrations` row,
//! so a crash mid-migration leaves the database at the previous version.

use rusqlite::{params, Connection, OptionalExtension};

use crate::clock::now_rfc3339;
use crate::error::{Result, StoreError};

/// One schema migration.
#[derive(Debug, Clone, Copy)]
pub struct Migration {
    /// Version this migration brings the database to.
    pub version: u32,
    /// SQL to run (several statements).
    pub sql: &'static str,
}

/// Every migration, in order. Append only; never edit a shipped entry.
pub const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    sql: include_str!("../migrations/0001_v1.sql"),
}];

/// The schema version this build writes.
pub const LATEST_VERSION: u32 = 1;

const CREATE_MIGRATIONS_TABLE: &str = "CREATE TABLE IF NOT EXISTS schema_migrations \
     (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);";

/// The highest applied version, or 0 for an empty database.
pub fn current_version(conn: &Connection) -> Result<u32> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if exists.is_none() {
        return Ok(0);
    }
    let v: Option<u32> = conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
        r.get(0)
    })?;
    Ok(v.unwrap_or(0))
}

/// Brings the database up to [`LATEST_VERSION`]. Returns the versions applied now.
///
/// Fails with [`StoreError::SchemaTooNew`] if the file came from a newer build; the
/// database is left untouched in that case.
pub fn migrate(conn: &mut Connection) -> Result<Vec<u32>> {
    migrate_with(conn, MIGRATIONS)
}

/// [`migrate`] with an explicit migration list (used by tests).
pub fn migrate_with(conn: &mut Connection, migrations: &[Migration]) -> Result<Vec<u32>> {
    conn.execute_batch(CREATE_MIGRATIONS_TABLE)?;
    let current = current_version(conn)?;
    let supported = migrations.last().map_or(0, |m| m.version);
    if current > supported {
        return Err(StoreError::SchemaTooNew {
            found: current,
            supported,
        });
    }

    let mut applied = Vec::new();
    for m in migrations.iter().filter(|m| m.version > current) {
        let tx = conn.transaction()?;
        tx.execute_batch(m.sql)?;
        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
            params![m.version, now_rfc3339()],
        )?;
        tx.commit()?;
        tracing::info!(version = m.version, "applied database migration");
        applied.push(m.version);
    }
    Ok(applied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latest_version_matches_list() {
        assert_eq!(MIGRATIONS.last().map(|m| m.version), Some(LATEST_VERSION));
        for w in MIGRATIONS.windows(2) {
            assert_eq!(
                w[1].version,
                w[0].version + 1,
                "migrations must be contiguous"
            );
        }
    }
}
