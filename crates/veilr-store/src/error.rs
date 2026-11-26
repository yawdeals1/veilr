//! Error type for the store, and its conversion to [`UserError`] (USA-002).

use veilr_contract::{ErrorCode, SettingsSection, UserAction, UserError};

/// Anything that can go wrong inside `veilr-store`.
///
/// Messages never contain keys, transcript text or personal context: SQLite errors carry
/// SQL and constraint names only, and key values are never passed to an error.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// A SQLite call failed.
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// A file-system call failed (creating the data directory, exporting).
    #[error("file error: {0}")]
    Io(#[from] std::io::Error),
    /// Settings JSON could not be read or written.
    #[error("settings JSON error: {0}")]
    Json(#[from] serde_json::Error),
    /// The database was written by a newer Veilr than this one.
    #[error("database schema v{found} is newer than this build supports (v{supported})")]
    SchemaTooNew {
        /// Version found in `schema_migrations`.
        found: u32,
        /// Highest version this build knows.
        supported: u32,
    },
    /// Settings failed validation. The message is already user-facing.
    #[error("{0}")]
    InvalidSettings(String),
    /// A key or provider id was rejected before reaching Credential Manager. The message
    /// is already user-facing and never contains the key.
    #[error("{0}")]
    InvalidSecret(String),
    /// Credential Manager refused or failed. Holds a description of the failure, never
    /// the key.
    #[error("credential store error: {0}")]
    Credentials(String),
    /// The DB writer thread has stopped (after shutdown, or it panicked).
    #[error("the database writer is not running")]
    WriterStopped,
    /// Waiting for the DB writer took longer than allowed.
    #[error("timed out waiting for the database writer")]
    WriterTimeout,
}

impl From<StoreError> for UserError {
    fn from(e: StoreError) -> Self {
        match e {
            StoreError::InvalidSettings(msg) => UserError::new(ErrorCode::Internal, msg)
                .with_action(UserAction::OpenSettings { section: None }),
            StoreError::InvalidSecret(msg) => UserError::new(ErrorCode::InvalidKey, msg),
            StoreError::Credentials(_) => UserError::new(
                ErrorCode::Storage,
                "Veilr couldn't reach Windows Credential Manager. Restart Veilr and try \
                 again; if it keeps happening, check that you're signed in to Windows \
                 normally (not a temporary profile).",
            )
            .with_action(UserAction::OpenSettings {
                section: Some(SettingsSection::Providers),
            }),
            StoreError::SchemaTooNew { .. } => UserError::new(
                ErrorCode::Storage,
                "Your Veilr data was saved by a newer version of Veilr. Install the latest \
                 version to open it.",
            ),
            StoreError::WriterStopped | StoreError::WriterTimeout => UserError::new(
                ErrorCode::Storage,
                "Veilr's database stopped responding. Restart Veilr; your transcript up to \
                 the last few seconds is saved.",
            )
            .with_action(UserAction::Retry),
            StoreError::Sqlite(_) | StoreError::Io(_) | StoreError::Json(_) => UserError::new(
                ErrorCode::Storage,
                "Veilr couldn't read or write its data file. Check there's free disk space \
                 and try again.",
            )
            .with_action(UserAction::Retry),
        }
    }
}

/// Shorthand for results in this crate.
pub type Result<T, E = StoreError> = std::result::Result<T, E>;
