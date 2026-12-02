//! SQLite storage, settings, secrets, sessions, recovery and notes for Veilr.
//!
//! **Owner: Track B (Intelligence & Data).** Only Track B (Intelligence & Data) edits this crate (see `AGENTS.md`, ownership rules).
//!
//! - [`db`] opens connections with WAL and foreign keys on; [`migrations`] brings the
//!   file to the v1 schema of SRS §6.2 (including FTS5 tables and their sync triggers).
//! - [`writer::DbWriter`] is the single writer: one thread owns the read-write
//!   connection and commits transcript segments in batches within 2 s (TRN-002).
//! - [`settings::SqliteSettingsService`] and [`secrets::KeyringSecretsService`] implement
//!   the contract's `SettingsService` and `SecretsService`.
//! - [`fts`] runs full-text searches.
//! - [`personal`] reads and writes personal-context documents (text only) and their
//!   search chunks.
//! - [`exchanges`] stores each AI request with its usage and latencies (LLM-010).
//! - [`sessions`] stores session rows, notes and rolling summaries, lists and searches
//!   them, and handles retention and "delete all data" for the database (SES-001..009,
//!   CTX-004). The session service itself (`VeilrSessionService`) lives in
//!   `veilr-context`, because notes and summaries need the model.
//! - [`export`] renders a session as Markdown or plain text (SES-007).
//! - [`wipe`] removes logs and models for "delete all data" (SES-009).
//!
//! [`Store::open`] wires the database part together for an app data directory.

pub mod clock;
pub mod db;
pub mod error;
pub mod exchanges;
pub mod export;
pub mod fts;
pub mod migrations;
pub mod personal;
pub mod secrets;
pub mod segments;
pub mod sessions;
pub mod settings;
pub mod wipe;
pub mod writer;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rusqlite::Connection;
use veilr_contract::EventSink;

pub use error::{Result, StoreError};
pub use secrets::KeyringSecretsService;
pub use settings::SqliteSettingsService;
pub use writer::{DbWriter, WriterConfig};

/// The database of one app data directory: its path plus the running writer.
#[derive(Debug, Clone)]
pub struct Store {
    path: PathBuf,
    writer: DbWriter,
}

impl Store {
    /// Creates `app_data_dir` if needed, opens and migrates `veilr.db` in it, and
    /// starts the writer. `events` receives the persistent warning if writes fail.
    pub fn open(app_data_dir: &Path, events: Arc<dyn EventSink>) -> Result<Self> {
        Self::open_with(app_data_dir, events, WriterConfig::default())
    }

    /// [`Store::open`] with custom writer tuning (tests).
    pub fn open_with(
        app_data_dir: &Path,
        events: Arc<dyn EventSink>,
        cfg: WriterConfig,
    ) -> Result<Self> {
        std::fs::create_dir_all(app_data_dir)?;
        let path = db::db_path(app_data_dir);
        let writer = DbWriter::open(&path, events, cfg)?;
        Ok(Self { path, writer })
    }

    /// Path of the database file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The writer handle.
    pub fn writer(&self) -> &DbWriter {
        &self.writer
    }

    /// A new read-only connection, for queries that shouldn't queue behind writes.
    pub fn reader(&self) -> Result<Connection> {
        db::open_reader(&self.path)
    }
}
