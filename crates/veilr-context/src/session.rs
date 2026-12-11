//! The session service: lifecycle, heartbeat, crash recovery, rolling summaries, notes,
//! library, export, retention and "delete all data" (SES-001..009, CTX-004, F-MM-01..07).
//!
//! [`VeilrSessionService`] implements the contract's `SessionService` over the SQLite
//! store, the model backend and the live transcript.
//!
//! **Lifecycle (SES-001, SES-002).** `start` stores an `active` session titled
//! `Session dd Mon yyyy HH:mm` in local time unless a title is given (SES-006), points
//! the live transcript at it and starts two background tasks: a heartbeat that writes
//! `heartbeat_at` every 10 s, and the rolling summariser. Starting while a session runs
//! returns that session. `end` stops the tasks, commits every queued segment, marks the
//! session `ended` and starts the notes in the background; it returns at once.
//!
//! **Recovery (SES-003).** [`VeilrSessionService::open`] treats every session still
//! `active` in the database as interrupted: they are what `pending_recovery` returns.
//! `resolve_recovery` then applies the user's choice: *Resume* makes it the live session
//! again (its transcript and summaries are loaded back, so Recap sees the whole call);
//! *End and generate notes* ends it at its last heartbeat and writes notes; *Keep as is*
//! marks it `recovered`, also ending at the last heartbeat. Segments are committed
//! within about 250 ms of arriving (TRN-002), so a crash loses well under the 5 s
//! REL-001 allows.
//!
//! **Rolling summaries (CTX-004).** Every [`SessionTiming::summary_check`] the
//! summariser checks whether another full 10-minute span of transcript has passed since
//! the last summary; if so it summarises it with the Fast tier, stores it and adds it to
//! [`RollingSummaries`], which the Assistant reads for Recap. A failed summary is
//! retried on the next check. Notes fill in any missing spans themselves.
//!
//! **Notes (SES-004, SES-006).** Generated in the background with the Smart tier: the
//! whole transcript when it fits the budget, otherwise the summaries plus the raw
//! transcript after them. A second short request proposes a title, stored as the
//! notes' `suggested_title` for the user to accept. The user's word corrections
//! (`stt.corrections`, [`crate::corrections`]) are applied to the transcript and
//! summaries before the model reads them, listed in the prompt as a glossary, and
//! applied again to the notes and title. On success `notes://ready` is
//! emitted; on failure the session stays ended, the user gets a plain-English error,
//! and `regenerate_notes` can try again.
//!
//! **Library (SES-005, SES-007).** List (newest first, with full-text search over
//! titles, transcripts and notes), get, rename, delete and export to Markdown or plain
//! text, by default into [`DataPaths::export_dir`].
//!
//! **Retention and wipe (SES-008, SES-009).** `open` deletes finished sessions older
//! than `privacy.retentionDays`. `wipe_all` ends the live session without notes, empties
//! and vacuums the database, deletes the keys of every configured provider and of the
//! cloud STT engines from Credential Manager, resets settings to defaults, and removes
//! the logs and, if asked, the downloaded models.

use std::borrow::Cow;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use async_trait::async_trait;
use rusqlite::Connection;
use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;
use veilr_contract::{
    CoreEvent, ErrorCode, EventSink, ExportFormat, ExportOpts, Mode, NotesReadyEvent,
    RecoveryChoice, SecretsService, SessionDetail, SessionId, SessionNotes, SessionService,
    SessionStatus, SessionSummary, SettingsSection, SettingsService, SttEngineId, Tier, UserAction,
    UserError,
};
use veilr_llm::{ChatMessage, ChatRequest};
use veilr_store::clock::{
    default_session_title, local_offset, ms_between, now_rfc3339, to_rfc3339,
};
use veilr_store::export::{file_name, render, RenderOpts};
use veilr_store::sessions::{self, NewSession, RollingSummary};
use veilr_store::wipe::{remove_dir_contents, RemoveReport};
use veilr_store::Store;

use crate::assistant::{provider_name, ChatBackend};
use crate::builder::{budget_tokens, build, ContextInput};
use crate::corrections::Corrections;
use crate::prompts::{system_prompt, PromptKind, PromptVars};
use crate::summaries::{
    chain, collect_answer, plan, summarise_span, RollingSummaries, RESERVE_TOKENS, SUMMARY_SPAN_MS,
};
use crate::transcript::{TranscriptLine, TranscriptStore};

/// Longest session title accepted, in characters.
pub const MAX_TITLE_CHARS: usize = 200;

/// Longest suggested title kept, in characters (the title prompt asks for 60).
pub const MAX_SUGGESTED_TITLE_CHARS: usize = 80;

/// Credential Manager accounts that hold keys without being a configured LLM provider:
/// the cloud STT engines (`veilr-stt-cloud`'s key ids) and the providers Veilr knows by
/// name. "Delete all data" removes these as well as every configured provider's key.
pub const KNOWN_KEY_ACCOUNTS: [&str; 7] = [
    "deepgram",
    "openai",
    "openai_compat:groq",
    "gemini",
    "anthropic",
    "azure",
    "opencode_go",
];

/// Timings of the background tasks. The defaults follow SES-002 and CTX-004.
#[derive(Debug, Clone)]
pub struct SessionTiming {
    /// How often the heartbeat is written (SES-002: 10 s).
    pub heartbeat: Duration,
    /// How often the summariser checks for a finished span.
    pub summary_check: Duration,
    /// Transcript span per rolling summary, in ms (CTX-004: 10 minutes).
    pub summary_span_ms: u64,
}

impl Default for SessionTiming {
    fn default() -> Self {
        Self {
            heartbeat: Duration::from_secs(10),
            summary_check: Duration::from_secs(30),
            summary_span_ms: SUMMARY_SPAN_MS,
        }
    }
}

/// Folders the service writes to or cleans up.
#[derive(Debug, Clone, Default)]
pub struct DataPaths {
    /// Where exports go when no path is given (the user's Documents folder in the app).
    pub export_dir: PathBuf,
    /// Log folder, emptied by "delete all data"; `None` = nothing to remove.
    pub logs_dir: Option<PathBuf>,
    /// Whisper model folder, emptied by "delete all data" when models are included.
    pub models_dir: Option<PathBuf>,
}

/// What a [`VeilrSessionService`] works with.
pub struct SessionParts {
    /// The database.
    pub store: Store,
    /// Settings (tiers, budgets, retention, personal toggle).
    pub settings: Arc<dyn SettingsService>,
    /// Key storage, for "delete all data".
    pub secrets: Arc<dyn SecretsService>,
    /// The model backend, for summaries, notes and titles.
    pub backend: Arc<dyn ChatBackend>,
    /// Where `state://session`, `notes://ready` and errors go.
    pub events: Arc<dyn EventSink>,
    /// The live transcript the audio pipeline fills (share it with the Assistant).
    pub transcript: Arc<TranscriptStore>,
    /// Folders.
    pub paths: DataPaths,
    /// Background task timings.
    pub timing: SessionTiming,
}

struct Live {
    summary: SessionSummary,
    cancel: CancellationToken,
}

#[derive(Default)]
struct State {
    live: Option<Live>,
    /// Sessions found `active` at launch and not resolved yet.
    pending: Vec<SessionId>,
    /// Sessions whose notes are being written.
    notes_running: HashSet<SessionId>,
}

struct Inner {
    store: Store,
    settings: Arc<dyn SettingsService>,
    secrets: Arc<dyn SecretsService>,
    backend: Arc<dyn ChatBackend>,
    events: Arc<dyn EventSink>,
    transcript: Arc<TranscriptStore>,
    summaries: Arc<RollingSummaries>,
    paths: DataPaths,
    timing: SessionTiming,
    state: Mutex<State>,
    /// Cancels background notes; replaced after a wipe.
    notes_cancel: Mutex<CancellationToken>,
    /// Serialises start, end, recovery and wipe.
    lifecycle: tokio::sync::Mutex<()>,
}

/// The real [`SessionService`].
#[derive(Clone)]
pub struct VeilrSessionService {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for VeilrSessionService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VeilrSessionService")
            .finish_non_exhaustive()
    }
}

fn not_found() -> UserError {
    UserError::new(ErrorCode::Storage, "That session no longer exists.")
}

fn session_active_error(what: &str) -> UserError {
    UserError::new(
        ErrorCode::Internal,
        format!("End the current session before you {what}."),
    )
}

fn clean_title(title: &str) -> Result<String, UserError> {
    let t: String = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() {
        return Err(UserError::new(
            ErrorCode::Internal,
            "Type a title for the session.",
        ));
    }
    Ok(t.chars().take(MAX_TITLE_CHARS).collect())
}

/// Cleans a model's title suggestion: one line, no quotes or final full stop, at most
/// [`MAX_SUGGESTED_TITLE_CHARS`] characters. `None` if nothing is left.
pub fn clean_suggested_title(raw: &str) -> Option<String> {
    let line = raw.lines().map(str::trim).find(|l| !l.is_empty())?;
    let line = line.trim_start_matches(['#', ' ']);
    let line = line.strip_prefix("Title:").unwrap_or(line).trim();
    let line = line
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '“' | '”' | '‘' | '’' | '*' | '`'))
        .trim_end_matches('.')
        .trim();
    if line.is_empty() {
        return None;
    }
    Some(line.chars().take(MAX_SUGGESTED_TITLE_CHARS).collect())
}

/// Notes stored for a session in which nothing was transcribed (no model call).
pub const EMPTY_SESSION_NOTES: &str = "## Summary\nNothing was transcribed in this session.\n\n\
     ## Key points\nNone recorded.\n\n## Decisions\nNone recorded.\n\n\
     ## Action items\nNone recorded.\n\n## Follow-ups\nNone recorded.";

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn notes_token(&self) -> CancellationToken {
        self.notes_cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    async fn write<T, F>(&self, f: F) -> Result<T, UserError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> veilr_store::Result<T> + Send + 'static,
    {
        Ok(self.store.writer().call(f).await?)
    }

    async fn read<T, F>(&self, f: F) -> Result<T, UserError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> veilr_store::Result<T> + Send + 'static,
    {
        let store = self.store.clone();
        let r = tokio::task::spawn_blocking(move || {
            let conn = store.reader()?;
            f(&conn)
        })
        .await
        .map_err(|_| UserError::from(veilr_store::StoreError::WriterStopped))?;
        Ok(r?)
    }

    /// The live session's summary with its duration up to now.
    fn live_summary(&self) -> Option<SessionSummary> {
        let s = self.state();
        s.live.as_ref().map(|l| {
            let mut sum = l.summary.clone();
            sum.duration_ms = ms_between(&sum.started_at, &now_rfc3339());
            sum
        })
    }

    fn live_id(&self) -> Option<SessionId> {
        self.state().live.as_ref().map(|l| l.summary.id)
    }

    /// Replaces the live session's row in a list with its live duration.
    fn refresh(&self, mut s: SessionSummary) -> SessionSummary {
        if let Some(live) = self.live_summary() {
            if live.id == s.id {
                s.duration_ms = live.duration_ms;
            }
        }
        s
    }

    fn emit_session(&self) {
        self.events.emit(CoreEvent::Session(self.live_summary()));
    }

    /// Makes `summary` the live session and starts its background tasks.
    fn begin_live(
        self: &Arc<Self>,
        summary: SessionSummary,
        segments: Vec<veilr_contract::Segment>,
        parts: Vec<RollingSummary>,
    ) {
        let id = summary.id;
        self.transcript.load(id, segments);
        self.summaries.reset(Some(id), parts);
        let cancel = CancellationToken::new();
        tokio::spawn(heartbeat_task(
            self.store.writer().clone(),
            id,
            self.timing.heartbeat,
            cancel.clone(),
        ));
        tokio::spawn(Arc::clone(self).summariser_task(id, cancel.clone()));
        self.state().live = Some(Live { summary, cancel });
        self.emit_session();
    }

    /// Stops the live session's tasks and forgets it, if it is `id` (or any, for
    /// `None`). Returns the summary it had.
    fn stop_live(&self, id: Option<SessionId>) -> Option<SessionSummary> {
        let live = {
            let mut s = self.state();
            match (&s.live, id) {
                (Some(l), Some(id)) if l.summary.id != id => return None,
                (None, _) => return None,
                _ => s.live.take(),
            }
        }?;
        live.cancel.cancel();
        self.transcript.reset(None);
        self.summaries.reset(None, Vec::new());
        Some(live.summary)
    }

    async fn summariser_task(self: Arc<Self>, id: SessionId, cancel: CancellationToken) {
        loop {
            tokio::select! {
                () = cancel.cancelled() => return,
                () = tokio::time::sleep(self.timing.summary_check) => {}
            }
            self.catch_up_live(id, &cancel).await;
        }
    }

    /// Summarises every finished span of the live transcript not summarised yet.
    async fn catch_up_live(&self, id: SessionId, cancel: &CancellationToken) {
        let span = self.timing.summary_span_ms.max(1);
        loop {
            if cancel.is_cancelled() || self.transcript.session() != Some(id) {
                return;
            }
            let covered = self.summaries.covered_to(id);
            let latest = self.transcript.latest_ms().unwrap_or(0);
            if latest < covered + span {
                return;
            }
            let settings = self.settings.get().await;
            let fast = settings.tiers.fast.clone();
            if !fast.is_configured() {
                return;
            }
            let segs = self.transcript.range(covered, covered + span);
            let name = provider_name(&settings, &fast);
            match summarise_span(
                self.backend.as_ref(),
                &fast,
                &name,
                covered,
                covered + span,
                &segs,
                cancel.clone(),
            )
            .await
            {
                Ok(part) => {
                    let stored = part.clone();
                    let saved = self
                        .write(move |c| sessions::insert_summary(c, id, &stored))
                        .await;
                    if let Err(e) = saved {
                        tracing::warn!(error = %e.message, "couldn't store a rolling summary");
                        return;
                    }
                    self.summaries.push(id, part);
                    tracing::debug!(to_ms = covered + span, "rolling summary stored");
                }
                Err(e) => {
                    // Retried on the next check.
                    tracing::warn!(error = %e.message, "rolling summary failed");
                    return;
                }
            }
        }
    }

    /// Starts notes for `id` in the background unless they are already being written.
    fn spawn_notes(self: &Arc<Self>, id: SessionId) -> bool {
        if !self.state().notes_running.insert(id) {
            return false;
        }
        let inner = Arc::clone(self);
        let cancel = self.notes_token();
        tokio::spawn(async move {
            let result = inner.write_notes(id, &cancel).await;
            inner.state().notes_running.remove(&id);
            if cancel.is_cancelled() {
                return;
            }
            match result {
                Ok(()) => {
                    inner
                        .events
                        .emit(CoreEvent::NotesReady(NotesReadyEvent { session_id: id }));
                }
                Err(e) => {
                    tracing::warn!(error = %e.message, "session notes failed");
                    let mut err = UserError::new(
                        e.code,
                        format!(
                            "Veilr couldn't write the notes for your session: {} The session \
                             is saved; you can regenerate the notes from the library.",
                            e.message
                        ),
                    );
                    err.action = e.action;
                    inner.events.emit(CoreEvent::UserError(err));
                }
            }
        });
        true
    }

    /// Generates and stores the notes of `id` (SES-004, SES-006, CTX-004).
    async fn write_notes(
        &self,
        id: SessionId,
        cancel: &CancellationToken,
    ) -> Result<(), UserError> {
        let settings = self.settings.get().await;
        let detail = self
            .read(move |c| sessions::detail(c, id))
            .await?
            .ok_or_else(not_found)?;
        let corrections = Corrections::new(&settings.stt.corrections);
        let segments: Vec<_> = detail
            .segments
            .into_iter()
            .filter(|s| !s.is_echo)
            .map(|mut s| {
                if let Cow::Owned(fixed) = corrections.apply(&s.text) {
                    s.text = fixed;
                }
                s
            })
            .collect();
        if segments.is_empty() {
            let notes = SessionNotes {
                suggested_title: None,
                markdown: EMPTY_SESSION_NOTES.to_string(),
                model: "none".into(),
                created_at: now_rfc3339(),
            };
            return self
                .write(move |c| sessions::upsert_notes(c, id, &notes))
                .await;
        }

        let smart = settings.tiers.smart.clone();
        if !smart.is_configured() {
            return Err(UserError::new(
                ErrorCode::NotConfigured,
                "Notes use the Smart tier, which has no provider and model yet. Choose them \
                 in Settings.",
            )
            .with_action(UserAction::OpenSettings {
                section: Some(SettingsSection::Models),
            }));
        }
        let budget = budget_tokens(Tier::Smart, &settings.context);
        let lines = TranscriptLine::from_segments(&segments);
        let raw_tokens: usize = lines.iter().map(|l| l.tokens).sum();

        // CTX-004: a transcript over the budget needs a full chain of summaries.
        let mut parts = self.read(move |c| sessions::summaries(c, id)).await?;
        if raw_tokens > budget.saturating_sub(RESERVE_TOKENS) {
            parts = self.fill_summaries(id, parts, &segments, cancel).await;
        }
        let p = plan(&parts, raw_tokens, true, budget);
        let raw: Vec<TranscriptLine> = segments
            .iter()
            .filter(|s| s.t_start_ms >= p.raw_from_ms)
            .map(TranscriptLine::from_segment)
            .collect();

        let mut input = ContextInput::new(Mode::Notes, budget);
        input.transcript = Some(raw);
        input.summaries = p
            .summaries
            .iter()
            .map(|s| corrections.apply(s).into_owned())
            .collect();
        input.glossary = corrections.glossary().to_vec();
        let req = build(input).into_request(&smart, Some(id.to_string()));
        let name = provider_name(&settings, &smart);
        let (markdown, model) = collect_answer(
            self.backend.as_ref(),
            Tier::Smart,
            &name,
            req,
            cancel.clone(),
        )
        .await?;
        let markdown = corrections.apply_markdown(&markdown);

        let suggested_title = self
            .suggest_title(&markdown, cancel)
            .await
            .map(|t| corrections.apply(&t).into_owned());
        let notes = SessionNotes {
            suggested_title,
            markdown,
            model,
            created_at: now_rfc3339(),
        };
        self.write(move |c| sessions::upsert_notes(c, id, &notes))
            .await
    }

    /// Summarises the spans of an ended session that have no summary yet, up to the
    /// last full span, and returns the summaries. Stops at the first failure.
    async fn fill_summaries(
        &self,
        id: SessionId,
        mut parts: Vec<RollingSummary>,
        segments: &[veilr_contract::Segment],
        cancel: &CancellationToken,
    ) -> Vec<RollingSummary> {
        let settings = self.settings.get().await;
        let fast = settings.tiers.fast.clone();
        if !fast.is_configured() {
            return parts;
        }
        let name = provider_name(&settings, &fast);
        let span = self.timing.summary_span_ms.max(1);
        let latest = segments.iter().map(|s| s.t_end_ms).max().unwrap_or(0);
        loop {
            let (_, covered) = chain(&parts);
            if latest < covered + span || cancel.is_cancelled() {
                return parts;
            }
            let in_span: Vec<_> = segments
                .iter()
                .filter(|s| s.t_start_ms >= covered && s.t_start_ms < covered + span)
                .cloned()
                .collect();
            match summarise_span(
                self.backend.as_ref(),
                &fast,
                &name,
                covered,
                covered + span,
                &in_span,
                cancel.clone(),
            )
            .await
            {
                Ok(part) => {
                    let stored = part.clone();
                    if let Err(e) = self
                        .write(move |c| sessions::insert_summary(c, id, &stored))
                        .await
                    {
                        tracing::warn!(error = %e.message, "couldn't store a rolling summary");
                    }
                    // Drop any stale summary starting at the same point, then add.
                    parts.retain(|p| p.t_from_ms != part.t_from_ms);
                    parts.push(part);
                    parts.sort_by_key(|p| (p.t_from_ms, p.t_to_ms));
                }
                Err(e) => {
                    tracing::warn!(error = %e.message, "rolling summary for notes failed");
                    return parts;
                }
            }
        }
    }

    /// Asks for a better title from the notes (SES-006), on the Fast tier when it is
    /// set up, else the Smart tier. `None` on any failure.
    async fn suggest_title(&self, notes: &str, cancel: &CancellationToken) -> Option<String> {
        let settings = self.settings.get().await;
        let (tier, tc) = if settings.tiers.fast.is_configured() {
            (Tier::Fast, settings.tiers.fast.clone())
        } else {
            (Tier::Smart, settings.tiers.smart.clone())
        };
        let req = ChatRequest {
            model: tc.model.clone(),
            system: system_prompt(PromptKind::Title, &PromptVars::default()),
            messages: vec![ChatMessage::user(format!(
                "# Meeting notes\n\n{}\n\n# Request\n\nSuggest a title for this conversation.",
                notes.trim()
            ))],
            max_output_tokens: 40,
            temperature: Some(tc.temperature),
            conversation_id: None,
        };
        let name = provider_name(&settings, &tc);
        match collect_answer(self.backend.as_ref(), tier, &name, req, cancel.clone()).await {
            Ok((text, _)) => clean_suggested_title(&text),
            Err(e) => {
                tracing::info!(error = %e.message, "no title suggestion");
                None
            }
        }
    }
}

async fn heartbeat_task(
    writer: veilr_store::DbWriter,
    id: SessionId,
    every: Duration,
    cancel: CancellationToken,
) {
    let mut iv = tokio::time::interval(every);
    iv.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // The first tick is immediate; `start` already wrote the first heartbeat.
    iv.tick().await;
    loop {
        tokio::select! {
            () = cancel.cancelled() => return,
            _ = iv.tick() => {}
        }
        let at = now_rfc3339();
        let queued = writer.submit(move |c| sessions::heartbeat(c, id, &at).map(|_| ()));
        if queued.is_err() {
            return;
        }
    }
}

impl VeilrSessionService {
    /// Opens the service at app launch: deletes sessions past the retention period
    /// (SES-008) and collects the sessions left `active` by a previous run, for the
    /// recovery prompt (SES-003). Must be called inside a Tokio runtime.
    pub async fn open(parts: SessionParts) -> Result<Self, UserError> {
        let SessionParts {
            store,
            settings,
            secrets,
            backend,
            events,
            transcript,
            paths,
            timing,
        } = parts;
        let inner = Arc::new(Inner {
            store,
            settings,
            secrets,
            backend,
            events,
            transcript,
            summaries: Arc::new(RollingSummaries::new()),
            paths,
            timing,
            state: Mutex::new(State::default()),
            notes_cancel: Mutex::new(CancellationToken::new()),
            lifecycle: tokio::sync::Mutex::new(()),
        });

        let s = inner.settings.get().await;
        if let Some(days) = s.privacy.retention_days {
            let cutoff = OffsetDateTime::now_utc() - time::Duration::days(i64::from(days));
            let n = inner
                .write(move |c| sessions::delete_finished_before(c, cutoff))
                .await?;
            if n > 0 {
                tracing::info!(
                    deleted = n,
                    days,
                    "deleted sessions past the retention period"
                );
            }
        }

        let interrupted = inner
            .read(|c| sessions::with_status(c, SessionStatus::Active))
            .await?;
        if !interrupted.is_empty() {
            tracing::info!(count = interrupted.len(), "found interrupted sessions");
        }
        inner.state().pending = interrupted.into_iter().map(|s| s.id).collect();
        Ok(Self { inner })
    }

    /// The rolling summaries of the live session; give them to the Assistant
    /// ([`crate::AssistantParts::summaries`]) so Recap uses them (CTX-004).
    pub fn summaries(&self) -> Arc<RollingSummaries> {
        Arc::clone(&self.inner.summaries)
    }

    /// Whether notes for `id` are being written now.
    pub fn notes_in_progress(&self, id: SessionId) -> bool {
        self.inner.state().notes_running.contains(&id)
    }

    /// Writes the next file name in `dir` that doesn't exist yet: `name`, then
    /// `stem (2).ext` and so on.
    fn unique_path(dir: &std::path::Path, name: &str) -> PathBuf {
        let first = dir.join(name);
        if !first.exists() {
            return first;
        }
        let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
        (2..1000)
            .map(|n| dir.join(format!("{stem} ({n}).{ext}")))
            .find(|p| !p.exists())
            .unwrap_or(first)
    }
}

#[async_trait]
impl SessionService for VeilrSessionService {
    async fn start(
        &self,
        title: Option<String>,
        stt: SttEngineId,
    ) -> Result<SessionSummary, UserError> {
        let inner = &self.inner;
        let _guard = inner.lifecycle.lock().await;
        if let Some(live) = inner.live_summary() {
            return Ok(live);
        }
        let settings = inner.settings.get().await;
        let now = OffsetDateTime::now_utc();
        let title = match title.as_deref().map(clean_title) {
            Some(Ok(t)) => t,
            _ => default_session_title(now, local_offset()),
        };
        let new = NewSession {
            id: SessionId::new(),
            title,
            started_at: to_rfc3339(now),
            stt_engine: stt,
            personal_context_on: settings.personal.enabled,
        };
        let stored = new.clone();
        inner.write(move |c| sessions::insert(c, &stored)).await?;
        let summary = SessionSummary {
            id: new.id,
            title: new.title,
            status: SessionStatus::Active,
            started_at: new.started_at,
            ended_at: None,
            duration_ms: 0,
            stt_engine: stt,
            summary_line: None,
            personal_context_on: new.personal_context_on,
        };
        tracing::info!(session = %summary.id, "session started");
        inner.begin_live(summary.clone(), Vec::new(), Vec::new());
        Ok(summary)
    }

    async fn end(&self, id: SessionId) -> Result<SessionSummary, UserError> {
        let inner = &self.inner;
        let _guard = inner.lifecycle.lock().await;
        if inner.stop_live(Some(id)).is_some() {
            // Every queued segment is on disk before the session is marked ended.
            if let Err(e) = inner.store.writer().flush_async().await {
                tracing::warn!(error = %e, "flushing the transcript at session end failed");
            }
            let at = now_rfc3339();
            inner
                .write(move |c| sessions::set_status(c, id, SessionStatus::Ended, Some(&at)))
                .await?;
            inner.emit_session();
            inner.spawn_notes(id);
            tracing::info!(session = %id, "session ended");
        } else {
            let current = inner
                .read(move |c| sessions::summary(c, id))
                .await?
                .ok_or_else(not_found)?;
            if current.status == SessionStatus::Active {
                // An interrupted session: end it at its last heartbeat, with notes.
                {
                    let mut s = inner.state();
                    if !s.pending.contains(&id) {
                        s.pending.push(id);
                    }
                }
                drop(_guard);
                self.resolve_recovery(id, RecoveryChoice::EndAndGenerateNotes)
                    .await?;
            }
        }
        inner
            .read(move |c| sessions::summary(c, id))
            .await?
            .ok_or_else(not_found)
    }

    async fn active(&self) -> Option<SessionSummary> {
        self.inner.live_summary()
    }

    async fn pending_recovery(&self) -> Vec<SessionSummary> {
        let ids = self.inner.state().pending.clone();
        let mut out = Vec::new();
        for id in ids {
            match self.inner.read(move |c| sessions::summary(c, id)).await {
                Ok(Some(s)) if s.status == SessionStatus::Active => out.push(s),
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(error = %e.message, "couldn't read an interrupted session")
                }
            }
        }
        out
    }

    async fn resolve_recovery(
        &self,
        id: SessionId,
        choice: RecoveryChoice,
    ) -> Result<(), UserError> {
        let inner = &self.inner;
        let _guard = inner.lifecycle.lock().await;
        let pending = inner.state().pending.contains(&id);
        let current = inner
            .read(move |c| sessions::summary(c, id))
            .await?
            .ok_or_else(not_found)?;
        if current.status != SessionStatus::Active || !pending || inner.live_id() == Some(id) {
            inner.state().pending.retain(|p| *p != id);
            return Err(UserError::new(
                ErrorCode::Internal,
                "That session doesn't need recovering any more.",
            ));
        }
        let heartbeat = inner
            .read(move |c| sessions::heartbeat_at(c, id))
            .await?
            .unwrap_or_else(now_rfc3339);
        match choice {
            RecoveryChoice::Resume => {
                if inner.live_id().is_some() {
                    return Err(session_active_error("resume another one"));
                }
                let at = now_rfc3339();
                inner
                    .write(move |c| sessions::reactivate(c, id, &at))
                    .await?;
                let (segments, parts) = inner
                    .read(move |c| {
                        Ok((
                            veilr_store::segments::session_segments(c, id)?,
                            sessions::summaries(c, id)?,
                        ))
                    })
                    .await?;
                let mut summary = current;
                summary.ended_at = None;
                inner.begin_live(summary, segments, parts);
                tracing::info!(session = %id, "interrupted session resumed");
            }
            RecoveryChoice::EndAndGenerateNotes => {
                inner
                    .write(move |c| {
                        sessions::set_status(c, id, SessionStatus::Ended, Some(&heartbeat))
                    })
                    .await?;
                inner.spawn_notes(id);
                tracing::info!(session = %id, "interrupted session ended");
            }
            RecoveryChoice::KeepAsIs => {
                inner
                    .write(move |c| {
                        sessions::set_status(c, id, SessionStatus::Recovered, Some(&heartbeat))
                    })
                    .await?;
                tracing::info!(session = %id, "interrupted session kept as is");
            }
        }
        inner.state().pending.retain(|p| *p != id);
        Ok(())
    }

    async fn list(
        &self,
        query: Option<String>,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<SessionSummary>, UserError> {
        let rows = self
            .inner
            .read(move |c| sessions::list(c, query.as_deref(), limit, offset))
            .await?;
        Ok(rows.into_iter().map(|s| self.inner.refresh(s)).collect())
    }

    async fn get(&self, id: SessionId) -> Result<SessionDetail, UserError> {
        let mut d = self
            .inner
            .read(move |c| sessions::detail(c, id))
            .await?
            .ok_or_else(not_found)?;
        d.summary = self.inner.refresh(d.summary);
        Ok(d)
    }

    async fn rename(&self, id: SessionId, title: String) -> Result<(), UserError> {
        let title = clean_title(&title)?;
        let stored = title.clone();
        if !self
            .inner
            .write(move |c| sessions::rename(c, id, &stored))
            .await?
        {
            return Err(not_found());
        }
        let renamed_live = {
            let mut s = self.inner.state();
            match s.live.as_mut() {
                Some(l) if l.summary.id == id => {
                    l.summary.title = title;
                    true
                }
                _ => false,
            }
        };
        if renamed_live {
            self.inner.emit_session();
        }
        Ok(())
    }

    async fn delete(&self, id: SessionId) -> Result<(), UserError> {
        if self.inner.live_id() == Some(id) {
            return Err(session_active_error("delete it"));
        }
        if !self.inner.write(move |c| sessions::delete(c, id)).await? {
            return Err(not_found());
        }
        self.inner.state().pending.retain(|p| *p != id);
        tracing::info!(session = %id, "session deleted");
        Ok(())
    }

    async fn export(&self, id: SessionId, opts: ExportOpts) -> Result<PathBuf, UserError> {
        let d = self.get(id).await?;
        let text = render(
            &d,
            RenderOpts {
                format: opts.format,
                include_exchanges: opts.include_exchanges,
                offset: local_offset(),
            },
        );
        let export_dir = self.inner.paths.export_dir.clone();
        let format: ExportFormat = opts.format;
        let title = d.summary.title.clone();
        let path = opts.path;
        let written = tokio::task::spawn_blocking(move || -> std::io::Result<PathBuf> {
            let path = match path {
                Some(p) => p,
                None => {
                    std::fs::create_dir_all(&export_dir)?;
                    Self::unique_path(&export_dir, &file_name(&title, format))
                }
            };
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&path, text)?;
            Ok(path)
        })
        .await
        .map_err(|_| {
            UserError::new(
                ErrorCode::Storage,
                "Exporting the session failed. Try again.",
            )
        })?;
        written.map_err(|e| {
            tracing::warn!(error = %e, "export failed");
            UserError::new(
                ErrorCode::Storage,
                "Veilr couldn't save the export. Check the folder exists and you can write to \
                 it, then try again.",
            )
            .with_action(UserAction::Retry)
        })
    }

    async fn wipe_all(&self, include_models: bool) -> Result<(), UserError> {
        let inner = &self.inner;
        let _guard = inner.lifecycle.lock().await;

        // Stop everything that could write: the live session (no notes) and notes.
        inner.stop_live(None);
        {
            let mut t = inner.notes_cancel.lock().unwrap_or_else(|e| e.into_inner());
            t.cancel();
            *t = CancellationToken::new();
        }
        inner.state().pending.clear();
        let settings = inner.settings.get().await;
        let _ = inner.store.writer().flush_async().await;

        // The database.
        inner.write(|c| sessions::wipe_all_rows(c)).await?;

        // Keys of every provider and STT engine (SES-009).
        let mut accounts: Vec<String> = settings.providers.iter().map(|p| p.id.clone()).collect();
        accounts.extend(KNOWN_KEY_ACCOUNTS.iter().map(|s| s.to_string()));
        accounts.sort();
        accounts.dedup();
        let mut key_failures = 0;
        for a in &accounts {
            if let Err(e) = inner.secrets.delete(a).await {
                tracing::warn!(error = %e.message, "couldn't delete a key during delete all data");
                key_failures += 1;
            }
        }

        // Settings back to defaults (in memory and in the emptied database).
        if let Err(e) = inner
            .settings
            .set(veilr_contract::Settings::default())
            .await
        {
            tracing::warn!(error = %e.message, "couldn't reset settings after delete all data");
        }

        // Files.
        let paths = inner.paths.clone();
        let report = tokio::task::spawn_blocking(move || {
            let mut r = RemoveReport::default();
            if let Some(logs) = &paths.logs_dir {
                r.merge(remove_dir_contents(logs));
            }
            if include_models {
                if let Some(models) = &paths.models_dir {
                    r.merge(remove_dir_contents(models));
                }
            }
            r
        })
        .await
        .unwrap_or_default();
        inner.emit_session();
        tracing::info!(
            files = report.removed,
            keys = accounts.len(),
            "deleted all data"
        );

        if key_failures > 0 {
            return Err(UserError::new(
                ErrorCode::Storage,
                "Veilr deleted your sessions and settings, but couldn't remove every API key \
                 from Windows Credential Manager. Remove the entries named \"veilr\" there by \
                 hand.",
            ));
        }
        if !report.failed.is_empty() {
            return Err(UserError::new(
                ErrorCode::Storage,
                format!(
                    "Veilr deleted your sessions, settings and keys, but {} file(s) were in use \
                     and couldn't be removed. Close Veilr and delete the remaining files in its \
                     logs and models folders.",
                    report.failed.len()
                ),
            ));
        }
        Ok(())
    }

    async fn regenerate_notes(&self, id: SessionId) -> Result<(), UserError> {
        let s = self
            .inner
            .read(move |c| sessions::summary(c, id))
            .await?
            .ok_or_else(not_found)?;
        if s.status == SessionStatus::Active {
            return Err(UserError::new(
                ErrorCode::Internal,
                "End the session first; notes are written when it ends.",
            ));
        }
        if !self.inner.spawn_notes(id) {
            return Err(UserError::new(
                ErrorCode::Internal,
                "Notes for this session are already being written.",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggested_titles_are_cleaned() {
        assert_eq!(
            clean_suggested_title("\n\"Q3 budget with Acme.\"\nextra").as_deref(),
            Some("Q3 budget with Acme")
        );
        assert_eq!(
            clean_suggested_title("Title: Hiring plan").as_deref(),
            Some("Hiring plan")
        );
        assert_eq!(clean_suggested_title("  \n ").as_deref(), None);
        assert_eq!(
            clean_suggested_title(&"x".repeat(200))
                .unwrap()
                .chars()
                .count(),
            MAX_SUGGESTED_TITLE_CHARS
        );
    }

    #[test]
    fn titles_are_trimmed_and_capped() {
        assert_eq!(clean_title("  Weekly   sync ").unwrap(), "Weekly sync");
        assert!(clean_title("   ").is_err());
        assert_eq!(
            clean_title(&"y".repeat(300)).unwrap().chars().count(),
            MAX_TITLE_CHARS
        );
    }
}
