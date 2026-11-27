//! Capture errors and their plain-English forms (USA-002).

use veilr_contract::{ErrorCode, UserError, MAX_SHOTS_PER_REQUEST};

/// Something went wrong taking or encoding a screenshot.
#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    /// Windows reported no displays.
    #[error("no monitors found")]
    NoMonitor,
    /// The OS capture call failed. The string is a diagnostic for logs only.
    #[error("capture failed: {0}")]
    Backend(String),
    /// Encoding the image failed.
    #[error("encoding failed: {0}")]
    Encode(String),
    /// The Coding help queue already holds the most shots one request can carry.
    #[error("screenshot queue is full")]
    QueueFull,
    /// The blocking capture task did not finish (runtime shutting down).
    #[error("capture task was cancelled")]
    Cancelled,
}

impl CaptureError {
    /// The message the user sees.
    pub fn to_user_error(&self) -> UserError {
        match self {
            CaptureError::NoMonitor => UserError::new(
                ErrorCode::Device,
                "Veilr couldn't find a display to take a screenshot of. Check that your \
                 monitor is connected, then try again.",
            ),
            CaptureError::Backend(_) | CaptureError::Encode(_) | CaptureError::Cancelled => {
                UserError::new(
                    ErrorCode::Device,
                    "Veilr couldn't take a screenshot. Try again; if it keeps failing, \
                     restart Veilr.",
                )
            }
            CaptureError::QueueFull => UserError::new(
                ErrorCode::Device,
                format!(
                    "You already have {} screenshots queued, the most one coding request can \
                     take with the current screen. Press Coding help to send them.",
                    MAX_SHOTS_PER_REQUEST - 1
                ),
            ),
        }
    }
}

impl From<CaptureError> for UserError {
    fn from(e: CaptureError) -> Self {
        tracing::warn!(error = %e, "screenshot failed");
        e.to_user_error()
    }
}
