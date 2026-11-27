//! `MockSessionService`: in-memory sessions.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

use async_trait::async_trait;

use crate::{
    ErrorCode, ExportOpts, RecoveryChoice, SessionDetail, SessionId, SessionService, SessionStatus,
    SessionSummary, SttEngineId, UserError,
};

use super::now_rfc3339;

#[derive(Debug)]
struct Entry {
    summary: SessionSummary,
    started: Instant,
    /// Left `active` by a "previous launch" (seeded with `with_interrupted`).
    interrupted: bool,
}

/// In-memory [`SessionService`].
#[derive(Debug, Default)]
pub struct MockSessionService {
    sessions: Mutex<Vec<Entry>>,
}

impl MockSessionService {
    /// An empty service.
    pub fn new() -> Self {
        Self::default()
    }

    /// Seed an interrupted session so the recovery flow can be exercised.
    pub fn with_interrupted(self, title: &str) -> Self {
        if let Ok(mut s) = self.sessions.lock() {
            s.push(Entry {
                summary: summary(
                    title.to_string(),
                    SessionStatus::Active,
                    SttEngineId::WhisperLocal,
                ),
                started: Instant::now(),
                interrupted: true,
            });
        }
        self
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Vec<Entry>>, UserError> {
        self.sessions
            .lock()
            .map_err(|_| UserError::new(ErrorCode::Storage, "Session storage is unavailable."))
    }
}

fn summary(title: String, status: SessionStatus, stt: SttEngineId) -> SessionSummary {
    SessionSummary {
        id: SessionId::new(),
        title,
        status,
        started_at: now_rfc3339(),
        ended_at: None,
        duration_ms: 0,
        stt_engine: stt,
        summary_line: None,
        personal_context_on: true,
    }
}

fn not_found() -> UserError {
    UserError::new(ErrorCode::Storage, "That session no longer exists.")
}

fn refresh(e: &mut Entry) -> SessionSummary {
    if e.summary.status == SessionStatus::Active {
        e.summary.duration_ms = e.started.elapsed().as_millis() as u64;
    }
    e.summary.clone()
}

#[async_trait]
impl SessionService for MockSessionService {
    async fn start(
        &self,
        title: Option<String>,
        stt: SttEngineId,
    ) -> Result<SessionSummary, UserError> {
        let mut s = self.lock()?;
        if let Some(e) = s
            .iter_mut()
            .find(|e| e.summary.status == SessionStatus::Active && !e.interrupted)
        {
            return Ok(refresh(e));
        }
        let n = s.len() + 1;
        let entry = Entry {
            summary: summary(
                title.unwrap_or_else(|| format!("Mock session {n}")),
                SessionStatus::Active,
                stt,
            ),
            started: Instant::now(),
            interrupted: false,
        };
        let out = entry.summary.clone();
        s.push(entry);
        Ok(out)
    }

    async fn end(&self, id: SessionId) -> Result<SessionSummary, UserError> {
        let mut s = self.lock()?;
        let e = s
            .iter_mut()
            .find(|e| e.summary.id == id)
            .ok_or_else(not_found)?;
        refresh(e);
        e.summary.status = SessionStatus::Ended;
        e.summary.ended_at = Some(now_rfc3339());
        e.summary.summary_line = Some("Mock notes: discussed lorem ipsum.".into());
        Ok(e.summary.clone())
    }

    async fn active(&self) -> Option<SessionSummary> {
        let mut s = self.lock().ok()?;
        s.iter_mut()
            .find(|e| e.summary.status == SessionStatus::Active && !e.interrupted)
            .map(refresh)
    }

    async fn pending_recovery(&self) -> Vec<SessionSummary> {
        self.lock()
            .map(|s| {
                s.iter()
                    .filter(|e| e.interrupted)
                    .map(|e| e.summary.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    async fn resolve_recovery(
        &self,
        id: SessionId,
        choice: RecoveryChoice,
    ) -> Result<(), UserError> {
        let mut s = self.lock()?;
        let e = s
            .iter_mut()
            .find(|e| e.summary.id == id)
            .ok_or_else(not_found)?;
        e.interrupted = false;
        match choice {
            RecoveryChoice::Resume => e.started = Instant::now(),
            RecoveryChoice::EndAndGenerateNotes => {
                e.summary.status = SessionStatus::Ended;
                e.summary.ended_at = Some(now_rfc3339());
            }
            RecoveryChoice::KeepAsIs => e.summary.status = SessionStatus::Recovered,
        }
        Ok(())
    }

    async fn list(
        &self,
        query: Option<String>,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<SessionSummary>, UserError> {
        let s = self.lock()?;
        let q = query.map(|q| q.to_lowercase());
        Ok(s.iter()
            .rev()
            .filter(|e| {
                q.as_ref()
                    .is_none_or(|q| e.summary.title.to_lowercase().contains(q))
            })
            .skip(offset as usize)
            .take(limit as usize)
            .map(|e| e.summary.clone())
            .collect())
    }

    async fn get(&self, id: SessionId) -> Result<SessionDetail, UserError> {
        let s = self.lock()?;
        let e = s
            .iter()
            .find(|e| e.summary.id == id)
            .ok_or_else(not_found)?;
        Ok(SessionDetail {
            summary: e.summary.clone(),
            segments: Vec::new(),
            exchanges: Vec::new(),
            notes: None,
        })
    }

    async fn rename(&self, id: SessionId, title: String) -> Result<(), UserError> {
        let mut s = self.lock()?;
        let e = s
            .iter_mut()
            .find(|e| e.summary.id == id)
            .ok_or_else(not_found)?;
        e.summary.title = title;
        Ok(())
    }

    async fn delete(&self, id: SessionId) -> Result<(), UserError> {
        let mut s = self.lock()?;
        let before = s.len();
        s.retain(|e| e.summary.id != id);
        if s.len() == before {
            return Err(not_found());
        }
        Ok(())
    }

    async fn export(&self, id: SessionId, opts: ExportOpts) -> Result<PathBuf, UserError> {
        let s = self.lock()?;
        let e = s
            .iter()
            .find(|e| e.summary.id == id)
            .ok_or_else(not_found)?;
        // The mock doesn't write files; it reports where it would have.
        Ok(opts
            .path
            .unwrap_or_else(|| PathBuf::from(format!("{}.md", e.summary.title))))
    }

    async fn wipe_all(&self, _include_models: bool) -> Result<(), UserError> {
        self.lock()?.clear();
        Ok(())
    }

    async fn regenerate_notes(&self, id: SessionId) -> Result<(), UserError> {
        let mut s = self.lock()?;
        let e = s
            .iter_mut()
            .find(|e| e.summary.id == id)
            .ok_or_else(not_found)?;
        if e.summary.status == SessionStatus::Active {
            return Err(UserError::new(
                ErrorCode::Internal,
                "End the session first; notes are written when it ends.",
            ));
        }
        e.summary.summary_line = Some("Mock notes (regenerated): discussed lorem ipsum.".into());
        Ok(())
    }
}
