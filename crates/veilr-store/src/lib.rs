//! SQLite storage, settings, secrets, sessions, recovery and notes for Veilr.
//!
//! **Owner: Track B (Intelligence & Data).** Only Track B (Intelligence & Data) edits this crate (see `AGENTS.md`, ownership rules).
//!
//! - [`db`] opens connections with WAL and foreign keys on; [`migrations`] brings the
//!   file to the v1 schema of SRS §6.2 (including FTS5 tables and their sync triggers).
//! - [`fts`] runs full-text searches.

pub mod clock;
pub mod db;
pub mod error;
pub mod fts;
pub mod migrations;
pub mod segments;

pub use error::{Result, StoreError};
