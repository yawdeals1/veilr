//! The Assistant: runs every AI mode end to end (MOD-001..006, CTX-008, LLM-005,
//! LLM-006, LLM-010, HKY-004).
//!
//! [`VeilrAssistant`] implements the contract's `Assistant`. For each request it:
//!
//! 1. **Checks the request** before accepting it, and returns a [`UserError`] the panel
//!    can act on instead of starting a stream:
//!    - Ask and follow-ups need typed text;
//!    - no provider, or the tier has no provider and model → `NotConfigured` with an
//!      "Open settings" action, so an AI hotkey shows the setup prompt (HKY-004);
//!    - a screenshot is wanted but the tier's model isn't marked vision-capable →
//!      `VisionUnsupported` (CTX-008). The message offers all three ways out (switch
//!      tier, send without the screenshot, cancel); the one-click action is "switch
//!      tier" when the other tier can read images, otherwise "send without screenshot".
//!      The panel resends with `tier` or `includeScreen: false` set, or does nothing.
//! 2. **Picks the tier** (LLM-006): the request's override, else the thread's tier for
//!    a follow-up, else the mode's default ([`default_tier`]: Code uses the coding
//!    setting, Smart unless changed (MOD-005); Notes uses Smart (SES-004); everything
//!    else Fast).
//! 3. **Captures a screenshot** through the injected `ScreenSource` when the mode wants
//!    one (Assist, Code) or the request asks for it; Code asks for PNG so text stays
//!    sharp. Screenshots stay in memory (SCR-004).
//! 4. **Applies the one-request rule** (LLM-005): a new request cancels the running one,
//!    unless it is a follow-up in the same thread.
//! 5. **Streams** on a background task: `Started`, then the transcript window, personal
//!    context (profile, résumé and the best reference chunks, when on for the session
//!    and the mode, PCX-005..007) and the thread go through the context builder, the
//!    request goes to the tier's provider, and deltas are forwarded as they arrive.
//!    `Usage` comes just before `Done`.
//! 6. **Remembers the thread** (MOD-006): after a complete answer, the request and the
//!    answer are kept in memory so a follow-up continues with them.
//! 7. **Records the exchange** (LLM-010) when there is a session: tokens, latency to
//!    first token and total latency, and the outcome, including cancelled and failed
//!    requests.
//!
//! Say has a guard (MOD-001): with no "Them" speech in its window it says so instead of
//! asking the model to guess ([`say_guard_message`]).
//!
//! The model is reached through [`ChatBackend`], implemented for
//! [`LlmProviderService`]; tests inject a scripted one.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use async_trait::async_trait;
use futures_util::stream::{BoxStream, StreamExt};
use tokio_util::sync::CancellationToken;
use veilr_contract::{
    AiRunRequest, Assistant, CaptureOpts, CapturedImage, ErrorCode, Exchange, ExchangeStatus,
    ImageFormat, Mode, RequestId, ResponseEvent, ResponseSink, ScreenSource, SessionId, Settings,
    SettingsSection, SettingsService, ThreadId, Tier, TierConfig, UserAction, UserError,
};
use veilr_llm::{ChatDelta, ChatMessage, ChatRequest, ContentPart, LlmError, LlmProviderService};
use veilr_store::DbWriter;

use crate::builder::{
    budget_tokens, build, default_window, fallback_window, uses_personal_context,
    uses_screen_by_default, ContextInput,
};
use crate::personal::{personal_context_on, PersonalSource};
use crate::prompts::PromptVars;
use crate::relevance::query_terms;
use crate::summaries::{plan, RollingSummaries};
use crate::tokens;
use crate::transcript::TranscriptStore;

/// Threads kept in memory for follow-ups; the oldest is forgotten first.
pub const MAX_THREADS: usize = 20;

/// Messages kept per thread (requests and answers); the oldest go first.
pub const MAX_THREAD_MESSAGES: usize = 40;

/// Streams chat answers for a tier. Implemented for [`LlmProviderService`] (the tier's
/// provider and model from settings, its timeouts, and the OpenCode Go fallback).
#[async_trait]
pub trait ChatBackend: Send + Sync {
    /// Starts streaming `req` on `tier`. Errors before streaming (no key, unknown
    /// provider) come back as the outer `Err`; the stream ends with
    /// [`ChatDelta::Done`] or an error.
    async fn stream(
        &self,
        tier: Tier,
        req: ChatRequest,
        cancel: CancellationToken,
    ) -> Result<BoxStream<'static, Result<ChatDelta, LlmError>>, UserError>;
}

#[async_trait]
impl ChatBackend for LlmProviderService {
    async fn stream(
        &self,
        tier: Tier,
        req: ChatRequest,
        cancel: CancellationToken,
    ) -> Result<BoxStream<'static, Result<ChatDelta, LlmError>>, UserError> {
        self.stream_tier(tier, req, cancel).await
    }
}

/// Where exchanges are recorded (LLM-010). Implemented for [`DbWriter`].
pub trait ExchangeRecorder: Send + Sync {
    /// Queues one exchange of `session` for storage. Must not block.
    fn record(&self, session: SessionId, exchange: Exchange);
}

impl ExchangeRecorder for DbWriter {
    fn record(&self, session: SessionId, exchange: Exchange) {
        let queued = self
            .submit(move |conn| veilr_store::exchanges::insert_exchange(conn, session, &exchange));
        if let Err(e) = queued {
            tracing::warn!(error = %e, "couldn't queue an AI exchange for storage");
        }
    }
}

/// The tier a mode uses when the request doesn't say (LLM-006, MOD-005, SES-004).
pub fn default_tier(mode: Mode, settings: &Settings) -> Tier {
    match mode {
        Mode::Code => settings.coding.tier,
        Mode::Notes => Tier::Smart,
        _ => Tier::Fast,
    }
}

fn tier_config(settings: &Settings, tier: Tier) -> &TierConfig {
    match tier {
        Tier::Fast => &settings.tiers.fast,
        Tier::Smart => &settings.tiers.smart,
    }
}

fn tier_name(tier: Tier) -> &'static str {
    match tier {
        Tier::Fast => "Fast",
        Tier::Smart => "Smart",
    }
}

/// How screenshots are captured for a mode: PNG for Code so text stays sharp (SCR-003),
/// the default JPEG otherwise.
pub fn capture_opts(mode: Mode) -> CaptureOpts {
    CaptureOpts {
        format: if mode == Mode::Code {
            ImageFormat::Png
        } else {
            ImageFormat::default()
        },
        ..CaptureOpts::default()
    }
}

/// What Say answers when its window has no "Them" speech (MOD-001): it says so instead
/// of guessing. `window_sec` is the Say window; `transcript_included` is false when the
/// request left the transcript out.
pub fn say_guard_message(window_sec: u32, transcript_included: bool) -> String {
    if transcript_included {
        format!(
            "I haven't heard the other person say anything in the last {window_sec} \
             seconds, so there's nothing to reply to yet. Try again once they've spoken, \
             or use Ask to type a question."
        )
    } else {
        "Say needs the conversation transcript to suggest a reply, and this request left \
         it out. Include the transcript, or use Ask to type a question."
            .to_string()
    }
}

fn not_configured_tier(tier: Tier) -> UserError {
    UserError::new(
        ErrorCode::NotConfigured,
        format!(
            "Choose a provider and model for the {} tier in Settings.",
            tier_name(tier)
        ),
    )
    .with_action(UserAction::OpenSettings {
        section: Some(SettingsSection::Models),
    })
}

/// The CTX-008 warning for a tier whose model can't take images.
fn vision_error(settings: &Settings, tier: Tier) -> UserError {
    let tc = tier_config(settings, tier);
    let other = tier.toggled();
    let oc = tier_config(settings, other);
    let base = format!(
        "The {} tier's model ({}) can't read screenshots.",
        tier_name(tier),
        tc.model
    );
    if oc.is_configured() && oc.vision {
        UserError::new(
            ErrorCode::VisionUnsupported,
            format!(
                "{base} Switch to the {} tier for this request, send it without the \
                 screenshot, or cancel.",
                tier_name(other)
            ),
        )
        .with_action(UserAction::SwitchTier { tier: other })
    } else {
        UserError::new(
            ErrorCode::VisionUnsupported,
            format!(
                "{base} Send it without the screenshot, or cancel and mark a model that can \
                 read images in Settings."
            ),
        )
        .with_action(UserAction::SendWithoutScreenshot)
    }
}

/// Display name of the provider a tier uses, for error messages.
pub(crate) fn provider_name(settings: &Settings, tc: &TierConfig) -> String {
    let id = tc.provider.clone().unwrap_or_default();
    settings
        .providers
        .iter()
        .find(|p| p.id == id)
        .map(|p| p.name.trim())
        .filter(|n| !n.is_empty())
        .map_or(id.clone(), str::to_string)
}

fn now_rfc3339() -> String {
    veilr_store::clock::now_rfc3339()
}

fn ms(d: std::time::Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// A conversation kept for follow-ups (MOD-006).
#[derive(Debug, Clone)]
struct Thread {
    tier: Tier,
    messages: Vec<ChatMessage>,
}

#[derive(Debug)]
struct Running {
    cancel: CancellationToken,
    thread: ThreadId,
}

#[derive(Debug, Default)]
struct State {
    running: HashMap<RequestId, Running>,
    /// The panel's latest request (LLM-005).
    current: Option<RequestId>,
    threads: HashMap<ThreadId, Thread>,
    /// Thread ids, least recently used first.
    thread_order: VecDeque<ThreadId>,
}

impl State {
    fn touch(&mut self, id: ThreadId) {
        self.thread_order.retain(|t| *t != id);
        self.thread_order.push_back(id);
        while self.thread_order.len() > MAX_THREADS {
            if let Some(old) = self.thread_order.pop_front() {
                self.threads.remove(&old);
            }
        }
    }
}

/// Removes image parts, for a tier that can't read them.
fn without_images(mut m: ChatMessage) -> ChatMessage {
    m.parts.retain(|p| matches!(p, ContentPart::Text(_)));
    m
}

/// One accepted request, handed to the streaming task.
struct Job {
    id: RequestId,
    thread_id: ThreadId,
    mode: Mode,
    tier: Tier,
    tc: TierConfig,
    settings: Settings,
    user_text: Option<String>,
    images: Vec<CapturedImage>,
    include_transcript: bool,
    session: Option<SessionId>,
    thread: Vec<ChatMessage>,
    accepted: Instant,
    cancel: CancellationToken,
}

/// The real [`Assistant`].
pub struct VeilrAssistant {
    inner: Arc<Inner>,
}

struct Inner {
    settings: Arc<dyn SettingsService>,
    backend: Arc<dyn ChatBackend>,
    screen: Arc<dyn ScreenSource>,
    transcript: Arc<TranscriptStore>,
    personal: Option<Arc<dyn PersonalSource>>,
    recorder: Option<Arc<dyn ExchangeRecorder>>,
    summaries: Option<Arc<RollingSummaries>>,
    state: Mutex<State>,
}

impl std::fmt::Debug for VeilrAssistant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VeilrAssistant").finish_non_exhaustive()
    }
}

/// What a [`VeilrAssistant`] works with.
pub struct AssistantParts {
    /// Settings (tiers, windows, budgets, personal toggle, coding options).
    pub settings: Arc<dyn SettingsService>,
    /// The model backend.
    pub backend: Arc<dyn ChatBackend>,
    /// Screenshots for Assist and Code (Track A's capture, a file in `veilr-dev`).
    pub screen: Arc<dyn ScreenSource>,
    /// The live transcript; its session is the default session of a request.
    pub transcript: Arc<TranscriptStore>,
    /// Profile, résumé and reference chunks; `None` uses no personal context.
    pub personal: Option<Arc<dyn PersonalSource>>,
    /// Where exchanges are stored; `None` stores nothing.
    pub recorder: Option<Arc<dyn ExchangeRecorder>>,
    /// Rolling summaries of the active session, for Recap on long sessions (CTX-004);
    /// share the session service's ([`crate::VeilrSessionService::summaries`]). `None`
    /// always sends the raw transcript.
    pub summaries: Option<Arc<RollingSummaries>>,
}

impl VeilrAssistant {
    /// An assistant over `parts`.
    pub fn new(parts: AssistantParts) -> Self {
        let AssistantParts {
            settings,
            backend,
            screen,
            transcript,
            personal,
            recorder,
            summaries,
        } = parts;
        Self {
            inner: Arc::new(Inner {
                settings,
                backend,
                screen,
                transcript,
                personal,
                recorder,
                summaries,
                state: Mutex::new(State::default()),
            }),
        }
    }

    /// Number of requests streaming now.
    pub fn running(&self) -> usize {
        self.inner.state().running.len()
    }
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        // The state stays consistent even if a holder panicked: recover the guard.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn finish(&self, id: RequestId) {
        let mut s = self.state();
        s.running.remove(&id);
        if s.current == Some(id) {
            s.current = None;
        }
    }

    fn remember(&self, thread_id: ThreadId, tier: Tier, mut messages: Vec<ChatMessage>) {
        let excess = messages.len().saturating_sub(MAX_THREAD_MESSAGES);
        messages.drain(..excess);
        // Keep screenshots only on the newest request, so memory stays bounded.
        let last_user = messages
            .iter()
            .rposition(|m| m.role == veilr_llm::Role::User);
        for (i, m) in messages.iter_mut().enumerate() {
            if Some(i) != last_user && m.has_image() {
                *m = without_images(std::mem::replace(m, ChatMessage::user("")));
            }
        }
        let mut s = self.state();
        s.threads.insert(thread_id, Thread { tier, messages });
        s.touch(thread_id);
    }

    async fn execute(self: Arc<Self>, job: Job, sink: Arc<dyn ResponseSink>) {
        let id = job.id;
        let outcome = self.stream_job(&job, sink.as_ref()).await;
        self.finish(id);
        if let (Some(session), Some(rec)) = (job.session, &self.recorder) {
            if let Some(ex) = outcome {
                rec.record(session, ex);
            }
        }
    }

    /// Streams one request; returns the exchange to record, if any.
    async fn stream_job(&self, job: &Job, sink: &dyn ResponseSink) -> Option<Exchange> {
        let Job {
            id,
            thread_id,
            mode,
            tier,
            tc,
            settings,
            user_text,
            images,
            include_transcript,
            session,
            thread,
            accepted,
            cancel,
        } = job;
        sink.send(ResponseEvent::Started {
            request_id: *id,
            thread_id: *thread_id,
            mode: *mode,
            tier: *tier,
            model: tc.model.clone(),
        });
        let mut ex = Exchange {
            id: *id,
            thread_id: Some(*thread_id),
            mode: *mode,
            tier: *tier,
            provider: tc.provider.clone().unwrap_or_default(),
            model: tc.model.clone(),
            user_text: user_text.clone(),
            response_text: String::new(),
            status: ExchangeStatus::Cancelled,
            error_code: None,
            input_tokens: None,
            output_tokens: None,
            first_token_ms: None,
            total_ms: None,
            created_at: now_rfc3339(),
        };
        let cancelled = |ex: &mut Exchange| {
            sink.send(ResponseEvent::Cancelled);
            ex.status = ExchangeStatus::Cancelled;
            ex.total_ms = Some(ms(accepted.elapsed()));
        };
        if cancel.is_cancelled() {
            cancelled(&mut ex);
            return Some(ex);
        }

        // Transcript window (CTX-002).
        let budget = budget_tokens(*tier, &settings.context);
        let mut summaries = Vec::new();
        let read = include_transcript.then(|| {
            let window = default_window(*mode, &settings.context)
                .unwrap_or_else(|| fallback_window(&settings.context));
            let read = self.transcript.read(window, Some(budget));
            // CTX-004: a long session's Recap or Notes sends the rolling summaries plus
            // the raw transcript after them.
            let parts = match (&self.summaries, session, mode) {
                (Some(rs), Some(s), Mode::Recap | Mode::Notes) => rs.parts(*s),
                _ => Vec::new(),
            };
            let raw_tokens = if read.truncated {
                usize::MAX
            } else {
                read.tokens
            };
            let p = plan(&parts, raw_tokens, true, budget);
            if p.summaries.is_empty() {
                read
            } else {
                summaries = p.summaries;
                self.transcript.read_from(p.raw_from_ms, Some(budget))
            }
        });

        // B4-08: Say with nothing from "Them" says so instead of guessing (MOD-001).
        if *mode == Mode::Say && !read.as_ref().is_some_and(|r| r.has_them()) {
            let text = say_guard_message(settings.context.say_window_sec, *include_transcript);
            let first = ms(accepted.elapsed());
            sink.send(ResponseEvent::Delta { text });
            sink.send(ResponseEvent::Done {
                first_token_ms: first,
                total_ms: ms(accepted.elapsed()),
            });
            // Nothing was asked of a model, so there is no exchange to record.
            return None;
        }

        // Personal context (PCX-005..007).
        let mut personal = None;
        if let (Some(source), true) = (&self.personal, uses_personal_context(*mode)) {
            let session_setting = match session {
                Some(s) => source.session_override(*s).await,
                None => None,
            };
            if personal_context_on(settings.personal.enabled, session_setting) {
                let lines: Vec<&str> = read
                    .as_ref()
                    .map(|r| r.segments.iter().map(|s| s.text.as_str()).collect())
                    .unwrap_or_default();
                let terms = query_terms(user_text.as_deref(), &lines);
                match source.context(&terms).await {
                    Ok(p) => personal = Some(p),
                    // A broken personal-context store shouldn't block the answer.
                    Err(e) => tracing::warn!(error = %e.message, "personal context unavailable"),
                }
            }
        }
        if cancel.is_cancelled() {
            cancelled(&mut ex);
            return Some(ex);
        }

        // Build within the tier's budget (CTX-001, CTX-003).
        let thread_msgs: Vec<ChatMessage> = if tc.vision {
            thread.clone()
        } else {
            thread.iter().cloned().map(without_images).collect()
        };
        let mut input = ContextInput::new(*mode, budget);
        input.vars = PromptVars {
            coding_language: settings.coding.language.clone(),
        };
        if let Some(r) = &read {
            input.transcript = Some(r.lines());
            input.transcript_truncated = r.truncated;
            input.summaries = summaries;
        }
        input.personal = personal;
        input.images = images.clone();
        input.thread = thread_msgs;
        input.user_text = user_text.clone();
        let built = build(input);
        if built.report.over_budget {
            tracing::info!(mode = ?mode, tokens = built.input_tokens, "request is over its token budget");
        }
        let estimated_input = built.input_tokens;
        let request_msg = built.messages.last().cloned();
        let conversation_id = if thread.is_empty() {
            session.map(|s| s.to_string())
        } else {
            Some(thread_id.to_string())
        };
        let req = built.into_request(tc, conversation_id);

        // Stream (LLM-002), with cancel (LLM-004).
        let name = provider_name(settings, tc);
        let mut stream = match self.backend.stream(*tier, req, cancel.clone()).await {
            Ok(s) => s,
            Err(e) => {
                sink.send(ResponseEvent::Error {
                    code: e.code,
                    message: e.message,
                });
                ex.status = ExchangeStatus::Error;
                ex.error_code = Some(e.code);
                ex.total_ms = Some(ms(accepted.elapsed()));
                return Some(ex);
            }
        };
        let mut first_token = None;
        let mut usage = None;
        let mut text = String::new();
        let failure: Option<UserError> = loop {
            let item = tokio::select! {
                biased;
                () = cancel.cancelled() => {
                    // Returning drops the stream, which drops the HTTP request.
                    ex.response_text = text;
                    ex.first_token_ms = first_token;
                    cancelled(&mut ex);
                    return Some(ex);
                }
                item = stream.next() => item,
            };
            match item {
                Some(Ok(ChatDelta::Text(t))) => {
                    if t.is_empty() {
                        continue;
                    }
                    first_token.get_or_insert_with(|| ms(accepted.elapsed()));
                    text.push_str(&t);
                    sink.send(ResponseEvent::Delta { text: t });
                }
                Some(Ok(ChatDelta::Usage {
                    input_tokens,
                    output_tokens,
                })) => usage = Some((input_tokens, output_tokens)),
                Some(Ok(ChatDelta::FellBack { from, to, model })) => {
                    // OCG-008: tell the user, above the answer, without storing it.
                    let notice = veilr_llm::fallback::fallback_notice(&from, &to, &model);
                    sink.send(ResponseEvent::Delta {
                        text: format!("> {notice}\n\n"),
                    });
                    ex.model = model;
                }
                Some(Ok(ChatDelta::Done)) => break None,
                Some(Err(e)) => break Some(e.to_user_error(&name)),
                None if !text.is_empty() => break None,
                None => {
                    break Some(UserError::new(
                        ErrorCode::Server,
                        format!("{name} ended the answer before sending anything. Try again."),
                    ))
                }
            }
        };
        ex.response_text = text;
        ex.first_token_ms = first_token;
        ex.total_ms = Some(ms(accepted.elapsed()));
        if let Some(e) = failure {
            sink.send(ResponseEvent::Error {
                code: e.code,
                message: e.message,
            });
            ex.status = ExchangeStatus::Error;
            ex.error_code = Some(e.code);
            return Some(ex);
        }

        // LLM-010: the provider's counts, or our estimate when it reports none.
        let (input_tokens, output_tokens) = usage.unwrap_or_else(|| {
            (
                u32::try_from(estimated_input).unwrap_or(u32::MAX),
                u32::try_from(tokens::count(&ex.response_text)).unwrap_or(u32::MAX),
            )
        });
        ex.input_tokens = Some(input_tokens);
        ex.output_tokens = Some(output_tokens);
        sink.send(ResponseEvent::Usage {
            input_tokens,
            output_tokens,
        });
        sink.send(ResponseEvent::Done {
            first_token_ms: first_token.unwrap_or_default(),
            total_ms: ms(accepted.elapsed()),
        });
        ex.status = ExchangeStatus::Done;

        // MOD-006: keep the conversation for follow-ups.
        if let Some(req_msg) = request_msg {
            let mut messages = thread.clone();
            messages.push(req_msg);
            messages.push(ChatMessage::assistant(ex.response_text.clone()));
            self.remember(*thread_id, *tier, messages);
        }
        Some(ex)
    }
}

#[async_trait]
impl Assistant for VeilrAssistant {
    async fn run(
        &self,
        req: AiRunRequest,
        sink: Arc<dyn ResponseSink>,
    ) -> Result<RequestId, UserError> {
        let accepted = Instant::now();
        let inner = &self.inner;
        let settings = inner.settings.get().await;

        // A follow-up continues a known thread; an unknown one starts over (the app
        // was restarted, or the thread was forgotten) but keeps its id.
        let known = req
            .thread_id
            .and_then(|t| inner.state().threads.get(&t).cloned());
        let mode = match (&known, req.mode) {
            (Some(_), _) => Mode::FollowUp,
            (None, Mode::FollowUp) => Mode::Ask,
            (None, m) => m,
        };
        let user_text = req
            .text
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string);
        if user_text.is_none() && matches!(mode, Mode::Ask | Mode::FollowUp) {
            return Err(UserError::new(
                ErrorCode::Internal,
                "Type a question first, then press Enter.",
            ));
        }

        // HKY-004: nothing configured → the setup prompt, never a silent failure.
        if settings.providers.is_empty() {
            return Err(UserError::not_configured());
        }
        let tier = req
            .tier
            .or(known.as_ref().map(|t| t.tier))
            .unwrap_or_else(|| default_tier(mode, &settings));
        let tc = tier_config(&settings, tier).clone();
        if !tc.is_configured() {
            return Err(not_configured_tier(tier));
        }

        // CTX-008: images only go to vision-capable models.
        let include_screen = req.include_screen.unwrap_or(uses_screen_by_default(mode));
        if include_screen && !tc.vision {
            return Err(vision_error(&settings, tier));
        }
        let images = if include_screen {
            vec![inner.screen.capture(capture_opts(mode)).await?]
        } else {
            Vec::new()
        };
        let include_transcript = req
            .include_transcript
            .unwrap_or(default_window(mode, &settings.context).is_some());

        // LLM-005: one request per panel; a follow-up in the same thread may overlap.
        let id = RequestId::new();
        let thread_id = req.thread_id.unwrap_or_default();
        let cancel = CancellationToken::new();
        {
            let mut s = inner.state();
            if let Some(prev) = s.current.take() {
                if let Some(r) = s.running.get(&prev) {
                    let same_thread = known.is_some() && r.thread == thread_id;
                    if !same_thread {
                        r.cancel.cancel();
                    }
                }
            }
            s.current = Some(id);
            s.running.insert(
                id,
                Running {
                    cancel: cancel.clone(),
                    thread: thread_id,
                },
            );
        }
        let session = req.session_id.or_else(|| inner.transcript.session());
        tracing::info!(mode = ?mode, tier = ?tier, images = images.len(), "AI request accepted");

        let job = Job {
            id,
            thread_id,
            mode,
            tier,
            tc,
            settings,
            user_text,
            images,
            include_transcript,
            session,
            thread: known.map(|t| t.messages).unwrap_or_default(),
            accepted,
            cancel,
        };
        tokio::spawn(Arc::clone(inner).execute(job, sink));
        Ok(id)
    }

    fn cancel(&self, id: RequestId) {
        if let Some(r) = self.inner.state().running.get(&id) {
            r.cancel.cancel();
        }
    }
}
