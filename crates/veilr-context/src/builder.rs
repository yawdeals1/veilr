//! The context builder (CTX-001, CTX-002, CTX-003, CTX-005, PER-003).
//!
//! [`build`] turns everything a request can use into a system prompt plus chat
//! messages, inside a token budget:
//!
//! - **System prompt:** the mode's prompt ([`crate::prompts`]), then the personal
//!   context, if any: "About the user" (profile), "The user's résumé" and "Reference
//!   excerpts" (the chunks picked for this request, best first).
//! - **Thread:** earlier messages of a follow-up thread (MOD-006), oldest first.
//! - **Request message:** the transcript window as `[mm:ss] Them: ...` lines (CTX-005),
//!   the user's text (or the mode's default request), then the screenshots.
//!
//! When the estimate is over the budget (CTX-003: Fast 8k, Smart 32k by default), parts
//! are trimmed in this order until it fits:
//!
//! 1. older transcript lines, down to the newest [`KEEP_RECENT_LINES`];
//! 2. reference chunks, lowest ranked first;
//! 3. the résumé (cut from the end, dropped if little would be left);
//! 4. the profile (the same);
//! 5. the remaining transcript lines, oldest first;
//! 6. the oldest thread messages.
//!
//! The system prompt, the user's own text and the screenshots are never trimmed; if
//! they alone exceed the budget, the result says so in [`TrimReport::over_budget`].
//!
//! Transcript token counts come with the lines ([`TranscriptLine`], counted once when
//! each segment arrived), so building stays well under the 50 ms PER-003 allows even
//! for a full three-hour session.

use veilr_contract::{CapturedImage, ContextSettings, Mode, Tier, TierConfig};
use veilr_llm::{ChatMessage, ChatRequest, ContentPart};

use crate::prompts::{system_prompt, PromptKind, PromptVars};
use crate::tokens::{self, CountedText, IMAGE_TOKENS, MESSAGE_OVERHEAD_TOKENS};
use crate::transcript::{TranscriptLine, TranscriptWindow};

/// Transcript lines kept before reference chunks, résumé and profile are trimmed.
pub const KEEP_RECENT_LINES: usize = 8;

/// A trimmed résumé or profile shorter than this many tokens is dropped instead.
pub const MIN_SECTION_TOKENS: usize = 50;

/// Shown in place of transcript lines that were left out.
pub const EARLIER_OMITTED: &str = "(Earlier parts of the conversation are not included.)";

/// Shown when the transcript is included but nothing has been said yet.
pub const NOTHING_SAID: &str = "(Nothing has been transcribed yet.)";

const TRANSCRIPT_HEADING: &str = "# Conversation transcript";
const SUMMARIES_HEADING: &str = "# Earlier parts of the conversation (summarised)";
const REQUEST_HEADING: &str = "# Request";
const PROFILE_HEADING: &str = "# About the user";
const RESUME_HEADING: &str = "# The user's résumé";
const CHUNKS_HEADING: &str = "# Reference excerpts";
/// Heading and lead-in of the glossary section (the user's word corrections).
pub const GLOSSARY_INTRO: &str = "# Spelling of names and terms\n\nSpeech-to-text often \
     mishears these. When the transcript has a word or phrase that looks or sounds like \
     one of them, write it exactly as listed here:";

/// The transcript window a mode uses by default (CTX-002). `None` means the mode
/// doesn't include the transcript unless asked.
pub fn default_window(mode: Mode, cfg: &ContextSettings) -> Option<TranscriptWindow> {
    match mode {
        Mode::Say => Some(TranscriptWindow::LastSecs(cfg.say_window_sec)),
        Mode::Assist => Some(TranscriptWindow::LastSecs(cfg.assist_window_sec)),
        Mode::Ask | Mode::FollowUp => Some(TranscriptWindow::LastSecs(cfg.ask_window_sec)),
        Mode::Recap | Mode::Notes => Some(TranscriptWindow::Full),
        Mode::Code => None,
    }
}

/// The window to use when a mode without a default (Code) is asked to include the
/// transcript.
pub fn fallback_window(cfg: &ContextSettings) -> TranscriptWindow {
    TranscriptWindow::LastSecs(cfg.ask_window_sec)
}

/// Whether a mode attaches a screenshot unless told otherwise (MOD-002, MOD-003,
/// MOD-005).
pub fn uses_screen_by_default(mode: Mode) -> bool {
    matches!(mode, Mode::Assist | Mode::Code)
}

/// Whether a mode includes the profile and résumé when personal context is on
/// (PCX-006). Follow-ups count as Ask.
pub fn uses_personal_context(mode: Mode) -> bool {
    matches!(mode, Mode::Say | Mode::Ask | Mode::Assist | Mode::FollowUp)
}

/// The input budget for a tier (CTX-003).
pub fn budget_tokens(tier: Tier, cfg: &ContextSettings) -> usize {
    let t = match tier {
        Tier::Fast => cfg.fast_budget_tokens,
        Tier::Smart => cfg.smart_budget_tokens,
    };
    usize::try_from(t).unwrap_or(usize::MAX)
}

/// What the request message asks for when the user typed nothing.
pub fn default_request(mode: Mode) -> &'static str {
    match mode {
        Mode::Say => "What should I say next?",
        Mode::Assist => "Help me with what's on my screen.",
        Mode::Ask | Mode::FollowUp => "Answer my question.",
        Mode::Recap => "Recap the conversation so far.",
        Mode::Code => "Help me solve the coding problem on my screen.",
        Mode::Notes => "Write the meeting notes for this conversation.",
    }
}

/// A reference-document excerpt picked for this request (PCX-005).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceChunk {
    /// Document name shown to the model.
    pub source: String,
    /// Excerpt text.
    pub text: String,
}

/// Personal context for one request (PCX-006). Pass `None` in [`ContextInput`] when
/// personal context is off or the mode doesn't use it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PersonalContext {
    /// "About me" text, counted once when loaded.
    pub profile: Option<CountedText>,
    /// Résumé text, counted once when loaded.
    pub resume: Option<CountedText>,
    /// Reference excerpts, best match first.
    pub chunks: Vec<ReferenceChunk>,
}

/// Everything one request can use (CTX-001).
#[derive(Debug, Clone)]
pub struct ContextInput {
    /// Mode being run; picks the system prompt.
    pub mode: Mode,
    /// Placeholder values for the prompt.
    pub vars: PromptVars,
    /// Input token budget ([`budget_tokens`]).
    pub budget_tokens: usize,
    /// The transcript window, oldest first; `None` leaves the transcript out. Echo
    /// lines must already be excluded (the transcript store does this).
    pub transcript: Option<Vec<TranscriptLine>>,
    /// The window already misses its oldest part (memory cap or token cap).
    pub transcript_truncated: bool,
    /// Rolling summaries of the parts before `transcript`, oldest first, each already
    /// formatted with its time range (CTX-004, Recap and Notes on long sessions). Never
    /// trimmed: they are short by design. Only used when `transcript` is `Some`.
    pub summaries: Vec<String>,
    /// Personal context, when on for this mode.
    pub personal: Option<PersonalContext>,
    /// Screenshots, in order (SCR-005 allows up to 4 for Code).
    pub images: Vec<CapturedImage>,
    /// Earlier messages of this thread, oldest first.
    pub thread: Vec<ChatMessage>,
    /// What the user typed (Ask, follow-up).
    pub user_text: Option<String>,
    /// Correct spellings of names and terms the transcript may get wrong
    /// ([`crate::corrections::Corrections::glossary`]). Never trimmed.
    pub glossary: Vec<String>,
}

impl ContextInput {
    /// An input for `mode` with nothing attached.
    pub fn new(mode: Mode, budget_tokens: usize) -> Self {
        Self {
            mode,
            vars: PromptVars::default(),
            budget_tokens,
            transcript: None,
            transcript_truncated: false,
            summaries: Vec::new(),
            personal: None,
            images: Vec::new(),
            thread: Vec::new(),
            user_text: None,
            glossary: Vec::new(),
        }
    }
}

/// What [`build`] had to cut to fit the budget.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrimReport {
    /// Transcript lines left out.
    pub transcript_lines_dropped: usize,
    /// Reference chunks left out.
    pub chunks_dropped: usize,
    /// The résumé was shortened.
    pub resume_trimmed: bool,
    /// The résumé was left out.
    pub resume_dropped: bool,
    /// The profile was shortened.
    pub profile_trimmed: bool,
    /// The profile was left out.
    pub profile_dropped: bool,
    /// Thread messages left out, oldest first.
    pub thread_messages_dropped: usize,
    /// Still over budget after trimming everything that can be trimmed.
    pub over_budget: bool,
}

impl TrimReport {
    /// Nothing was cut.
    pub fn is_untouched(&self) -> bool {
        *self == TrimReport::default()
    }
}

/// The assembled request.
#[derive(Debug, Clone)]
pub struct BuiltContext {
    /// System prompt, including personal context.
    pub system: String,
    /// Thread messages, then the request message.
    pub messages: Vec<ChatMessage>,
    /// Estimated input tokens (system + messages + images).
    pub input_tokens: usize,
    /// What was trimmed.
    pub report: TrimReport,
}

impl BuiltContext {
    /// A chat request for a tier's model and options.
    pub fn into_request(self, tier: &TierConfig, conversation_id: Option<String>) -> ChatRequest {
        ChatRequest {
            model: tier.model.clone(),
            system: self.system,
            messages: self.messages,
            max_output_tokens: tier.max_output_tokens,
            temperature: Some(tier.temperature),
            conversation_id,
        }
    }
}

/// A Markdown section of the system prompt with its token count.
struct Section {
    heading: &'static str,
    /// The (possibly cut) body.
    body: std::borrow::Cow<'static, str>,
    source: CountedText,
    body_tokens: usize,
}

/// Tokens of a section's heading and separators.
const SECTION_OVERHEAD: usize = 12;

/// Marker appended to a cut section.
const CUT_MARKER: &str = " …";

impl Section {
    fn new(heading: &'static str, text: &CountedText) -> Option<Self> {
        if text.text().trim().is_empty() {
            return None;
        }
        Some(Self {
            heading,
            body: std::borrow::Cow::Borrowed(""),
            source: text.clone(),
            body_tokens: text.tokens(),
        })
    }

    fn tokens(&self) -> usize {
        SECTION_OVERHEAD + self.body_tokens
    }

    /// Shortens the body by at least `by` tokens. Returns `false` when too little
    /// would be left and the section should be dropped instead.
    fn shrink(&mut self, by: usize) -> bool {
        // One token for the cut marker.
        let keep = self.body_tokens.saturating_sub(by + 1);
        if keep < MIN_SECTION_TOKENS {
            return false;
        }
        let (mut cut, est) =
            tokens::truncate_estimated(self.source.text().trim(), self.source.tokens(), keep);
        cut.push_str(CUT_MARKER);
        self.body = std::borrow::Cow::Owned(cut);
        self.body_tokens = est + 1;
        true
    }

    fn render(&self) -> String {
        let body = if self.body.is_empty() {
            self.source.text().trim()
        } else {
            &self.body
        };
        format!("\n\n{}\n\n{}", self.heading, body)
    }
}

fn message_tokens(m: &ChatMessage) -> usize {
    MESSAGE_OVERHEAD_TOKENS
        + m.parts
            .iter()
            .map(|p| match p {
                ContentPart::Text(t) => tokens::count(t),
                ContentPart::Image { .. } => IMAGE_TOKENS,
            })
            .sum::<usize>()
}

/// The parts of a request that can be trimmed, with their token counts.
struct Trimmable {
    lines: Vec<TranscriptLine>,
    /// `lines[lines_from..]` are kept.
    lines_from: usize,
    line_tokens: usize,
    /// `(text, tokens)`, best first.
    chunks: Vec<(String, usize)>,
    resume: Option<Section>,
    profile: Option<Section>,
    thread: Vec<ChatMessage>,
    thread_tokens: Vec<usize>,
    /// `thread[thread_from..]` are kept.
    thread_from: usize,
}

impl Trimmable {
    fn tokens(&self) -> usize {
        let chunks = if self.chunks.is_empty() {
            0
        } else {
            tokens::count(CHUNKS_HEADING) + 4 + self.chunks.iter().map(|c| c.1).sum::<usize>()
        };
        self.line_tokens
            + chunks
            + self.resume.as_ref().map_or(0, Section::tokens)
            + self.profile.as_ref().map_or(0, Section::tokens)
            + self.thread_tokens[self.thread_from..].iter().sum::<usize>()
    }

    fn kept_lines(&self) -> usize {
        self.lines.len() - self.lines_from
    }

    fn drop_oldest_line(&mut self) {
        self.line_tokens -= self.lines[self.lines_from].tokens;
        self.lines_from += 1;
    }
}

/// Shrinks or drops one personal section; returns `(trimmed, dropped)`.
fn trim_section(section: &mut Option<Section>, by: usize) -> (bool, bool) {
    if by == 0 {
        return (false, false);
    }
    let Some(s) = section.as_mut() else {
        return (false, false);
    };
    if s.shrink(by) {
        (true, false)
    } else {
        *section = None;
        (false, true)
    }
}

/// Assembles a request within its budget (CTX-001, CTX-003).
pub fn build(input: ContextInput) -> BuiltContext {
    let ContextInput {
        mode,
        vars,
        budget_tokens: budget,
        transcript,
        transcript_truncated,
        summaries,
        personal,
        images,
        thread,
        user_text,
        glossary,
    } = input;
    let mut report = TrimReport::default();
    let include_transcript = transcript.is_some();
    let summaries: Vec<String> = if include_transcript {
        summaries
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    } else {
        Vec::new()
    };

    // Fixed parts: never trimmed.
    let mut system_base = system_prompt(PromptKind::Mode(mode), &vars);
    let glossary: Vec<&str> = glossary
        .iter()
        .map(|g| g.trim())
        .filter(|g| !g.is_empty())
        .collect();
    if !glossary.is_empty() {
        system_base.push_str("\n\n");
        system_base.push_str(GLOSSARY_INTRO);
        system_base.push('\n');
        for g in &glossary {
            system_base.push_str("\n- ");
            system_base.push_str(g);
        }
    }
    let request_text = user_text
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or(default_request(mode))
        .to_string();
    let mut fixed = tokens::count(&system_base)
        + MESSAGE_OVERHEAD_TOKENS
        + tokens::count(REQUEST_HEADING)
        + tokens::count(&request_text)
        + 4
        + images.len() * IMAGE_TOKENS;
    if include_transcript {
        // Heading plus the "earlier parts" note, which trimming may add.
        fixed += tokens::count(TRANSCRIPT_HEADING) + tokens::count(EARLIER_OMITTED) + 4;
    }
    if !summaries.is_empty() {
        fixed += tokens::count(SUMMARIES_HEADING)
            + 4
            + summaries
                .iter()
                .map(|s| tokens::count(s) + 2)
                .sum::<usize>();
    }
    if !images.is_empty() {
        fixed += 8; // "(N screenshots attached.)"
    }

    let (profile, resume, chunks) = match personal {
        Some(p) => (
            p.profile
                .as_ref()
                .and_then(|t| Section::new(PROFILE_HEADING, t)),
            p.resume
                .as_ref()
                .and_then(|t| Section::new(RESUME_HEADING, t)),
            p.chunks
                .iter()
                .filter(|c| !c.text.trim().is_empty())
                .map(|c| {
                    let text = format!("From \"{}\":\n\n{}", c.source.trim(), c.text.trim());
                    let tokens = tokens::count(&text) + 2;
                    (text, tokens)
                })
                .collect(),
        ),
        None => (None, None, Vec::new()),
    };
    let lines = transcript.unwrap_or_default();
    let thread_tokens = thread.iter().map(message_tokens).collect();
    let mut t = Trimmable {
        line_tokens: lines.iter().map(|l| l.tokens).sum(),
        lines,
        lines_from: 0,
        chunks,
        resume,
        profile,
        thread,
        thread_tokens,
        thread_from: 0,
    };
    let over = |t: &Trimmable| (fixed + t.tokens()).saturating_sub(budget);

    // 1. Older transcript, keeping the newest lines.
    while over(&t) > 0 && t.kept_lines() > KEEP_RECENT_LINES {
        t.drop_oldest_line();
    }
    // 2. Reference chunks, lowest ranked first.
    while over(&t) > 0 && t.chunks.pop().is_some() {
        report.chunks_dropped += 1;
    }
    // 3. Résumé, then 4. profile.
    let by = over(&t);
    (report.resume_trimmed, report.resume_dropped) = trim_section(&mut t.resume, by);
    let by = over(&t);
    (report.profile_trimmed, report.profile_dropped) = trim_section(&mut t.profile, by);
    // 5. The rest of the transcript.
    while over(&t) > 0 && t.kept_lines() > 0 {
        t.drop_oldest_line();
    }
    // 6. The oldest thread messages.
    while over(&t) > 0 && t.thread_from < t.thread.len() {
        t.thread_from += 1;
    }
    report.transcript_lines_dropped = t.lines_from;
    report.thread_messages_dropped = t.thread_from;
    let input_tokens = fixed + t.tokens();
    report.over_budget = input_tokens > budget;

    // System prompt with personal context.
    let mut system = system_base;
    for s in [&t.profile, &t.resume].into_iter().flatten() {
        system.push_str(&s.render());
    }
    if !t.chunks.is_empty() {
        system.push_str("\n\n");
        system.push_str(CHUNKS_HEADING);
        for (text, _) in &t.chunks {
            system.push_str("\n\n");
            system.push_str(text);
        }
    }

    // Request message: transcript, request, screenshots.
    let mut text = String::new();
    if !summaries.is_empty() {
        text.push_str(SUMMARIES_HEADING);
        text.push_str("\n\n");
        for s in &summaries {
            text.push_str(s);
            text.push_str("\n\n");
        }
    }
    if include_transcript {
        text.push_str(TRANSCRIPT_HEADING);
        text.push_str("\n\n");
        let omitted = transcript_truncated || t.lines_from > 0;
        let kept = &t.lines[t.lines_from..];
        if omitted {
            text.push_str(EARLIER_OMITTED);
            text.push('\n');
        } else if kept.is_empty() && summaries.is_empty() {
            text.push_str(NOTHING_SAID);
            text.push('\n');
        }
        for l in kept {
            text.push_str(&l.text);
            text.push('\n');
        }
        text.push('\n');
    }
    text.push_str(REQUEST_HEADING);
    text.push_str("\n\n");
    text.push_str(&request_text);
    if !images.is_empty() {
        let n = images.len();
        let s = if n == 1 { "" } else { "s" };
        text.push_str(&format!("\n\n({n} screenshot{s} attached.)"));
    }

    let mut request = ChatMessage::user(text);
    for img in images {
        request = request.with_part(ContentPart::image(img.mime, img.bytes));
    }
    let thread_from = t.thread_from;
    let mut messages: Vec<ChatMessage> = t.thread.into_iter().skip(thread_from).collect();
    messages.push(request);

    BuiltContext {
        system,
        messages,
        input_tokens,
        report,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(i: usize) -> TranscriptLine {
        let who = if i.is_multiple_of(2) { "Them" } else { "You" };
        let text = format!(
            "[{:02}:{:02}] {who}: sentence number {i} of the talk",
            i / 60,
            i % 60
        );
        TranscriptLine {
            tokens: tokens::count(&text) + 1,
            text,
        }
    }

    fn words(n: usize) -> String {
        (0..n)
            .map(|i| format!("word{i}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn input(budget: usize) -> ContextInput {
        let mut i = ContextInput::new(Mode::Say, budget);
        i.transcript = Some((0..200).map(line).collect());
        i.personal = Some(PersonalContext {
            profile: Some(CountedText::new(format!("Profile: {}", words(300)))),
            resume: Some(CountedText::new(format!("Resume: {}", words(600)))),
            chunks: vec![
                ReferenceChunk {
                    source: "best.md".into(),
                    text: words(200),
                },
                ReferenceChunk {
                    source: "worst.md".into(),
                    text: words(200),
                },
            ],
        });
        i
    }

    fn request_text(b: &BuiltContext) -> String {
        match b.messages.last().map(|m| &m.parts[0]) {
            Some(ContentPart::Text(t)) => t.clone(),
            _ => String::new(),
        }
    }

    #[test]
    fn fits_without_trimming_when_under_budget() {
        let b = build(input(usize::MAX));
        assert!(b.report.is_untouched());
        let msg = request_text(&b);
        assert!(msg.contains("[00:00] Them: sentence number 0"));
        assert!(!msg.contains(EARLIER_OMITTED));
        assert!(b.system.contains(PROFILE_HEADING));
        assert!(b.system.contains(RESUME_HEADING));
        assert!(b.system.contains("From \"worst.md\""));
    }

    #[test]
    fn trims_older_transcript_first() {
        let full = build(input(usize::MAX)).input_tokens;
        let b = build(input(full - 50));
        assert!(b.report.transcript_lines_dropped > 0);
        assert_eq!(b.report.chunks_dropped, 0);
        assert!(!b.report.resume_trimmed && !b.report.profile_trimmed);
        assert!(b.input_tokens <= full - 50);
        let msg = request_text(&b);
        assert!(msg.contains(EARLIER_OMITTED));
        assert!(!msg.contains("sentence number 0 "));
        assert!(msg.contains("sentence number 199 "));
    }

    #[test]
    fn then_chunks_lowest_ranked_first() {
        let full = build(input(usize::MAX)).input_tokens;
        let droppable: usize = (0..200 - KEEP_RECENT_LINES).map(|i| line(i).tokens).sum();
        // Over by a little more than the droppable transcript: one chunk must go.
        let b = build(input(full - droppable - 20));
        assert_eq!(b.report.transcript_lines_dropped, 200 - KEEP_RECENT_LINES);
        assert_eq!(b.report.chunks_dropped, 1);
        assert!(b.system.contains("From \"best.md\""));
        assert!(!b.system.contains("From \"worst.md\""));
        assert!(!b.report.resume_trimmed && !b.report.resume_dropped);
    }

    #[test]
    fn then_resume_then_profile_then_the_rest_of_the_transcript() {
        let fixed_only = {
            let mut i = input(usize::MAX);
            i.personal = None;
            i.transcript = Some(Vec::new());
            build(i).input_tokens
        };
        let recent: usize = (200 - KEEP_RECENT_LINES..200).map(|i| line(i).tokens).sum();

        // Room for the fixed parts, the newest lines and part of the profile.
        let budget = fixed_only + recent + 120;
        let b = build(input(budget));
        assert_eq!(b.report.chunks_dropped, 2);
        assert!(b.report.resume_dropped);
        assert!(b.report.profile_trimmed && !b.report.profile_dropped);
        assert_eq!(b.report.transcript_lines_dropped, 200 - KEEP_RECENT_LINES);
        assert!(!b.report.over_budget);
        assert!(b.input_tokens <= budget, "{} > {budget}", b.input_tokens);
        assert!(b.system.contains(PROFILE_HEADING));
        assert!(!b.system.contains(RESUME_HEADING));

        // Not even room for the newest lines: the profile goes, then those lines.
        let budget = fixed_only + recent / 2;
        let b = build(input(budget));
        assert!(b.report.profile_dropped);
        assert!(b.report.transcript_lines_dropped > 200 - KEEP_RECENT_LINES);
        assert!(!b.report.over_budget);
        assert!(b.input_tokens <= budget);
    }

    #[test]
    fn resume_is_shortened_before_the_profile_is_touched() {
        let without_chunks = |budget| {
            let mut i = input(budget);
            if let Some(p) = i.personal.as_mut() {
                p.chunks.clear();
            }
            i
        };
        let full = build(without_chunks(usize::MAX)).input_tokens;
        let droppable: usize = (0..200 - KEEP_RECENT_LINES).map(|i| line(i).tokens).sum();
        let b = build(without_chunks(full - droppable - 300));
        assert!(b.report.resume_trimmed && !b.report.resume_dropped);
        assert!(!b.report.profile_trimmed && !b.report.profile_dropped);
        assert_eq!(b.report.transcript_lines_dropped, 200 - KEEP_RECENT_LINES);
        assert!(b.system.contains(" …"));
    }

    #[test]
    fn oldest_thread_messages_go_last() {
        let mut i = input(usize::MAX);
        i.mode = Mode::FollowUp;
        i.personal = None;
        i.transcript = None;
        i.user_text = Some("And the second point?".into());
        i.thread = vec![
            ChatMessage::user(words(400)),
            ChatMessage::assistant(words(400)),
            ChatMessage::user("short"),
            ChatMessage::assistant("short answer"),
        ];
        let full = build(i.clone()).input_tokens;
        i.budget_tokens = full - 100;
        let b = build(i);
        assert_eq!(b.report.thread_messages_dropped, 1);
        assert_eq!(b.messages.len(), 4);
    }

    #[test]
    fn reports_over_budget_when_the_fixed_parts_do_not_fit() {
        let b = build(input(10));
        assert!(b.report.over_budget);
        assert!(b.report.profile_dropped && b.report.resume_dropped);
        assert_eq!(b.report.transcript_lines_dropped, 200);
    }

    #[test]
    fn empty_and_missing_transcripts() {
        let mut i = ContextInput::new(Mode::Say, usize::MAX);
        i.transcript = Some(Vec::new());
        assert!(request_text(&build(i.clone())).contains(NOTHING_SAID));
        i.transcript = None;
        let msg = request_text(&build(i));
        assert!(!msg.contains(TRANSCRIPT_HEADING));
        assert!(msg.contains("What should I say next?"));
    }

    #[test]
    fn summaries_come_before_the_transcript_and_are_never_trimmed() {
        let mut i = ContextInput::new(Mode::Recap, usize::MAX);
        i.transcript = Some((0..20).map(line).collect());
        i.summaries = vec![
            "[00:00–10:00]\n- They agreed the budget.".into(),
            "  ".into(),
        ];
        let full = build(i.clone());
        let msg = request_text(&full);
        let s = msg.find(SUMMARIES_HEADING).unwrap();
        let t = msg.find(TRANSCRIPT_HEADING).unwrap();
        assert!(s < t);
        assert!(msg.contains("- They agreed the budget."));
        assert!(!msg.contains(EARLIER_OMITTED));

        i.budget_tokens = full.input_tokens - 30;
        let b = build(i.clone());
        assert!(b.report.transcript_lines_dropped > 0);
        assert!(request_text(&b).contains("- They agreed the budget."));

        // Without a transcript, summaries are left out too.
        i.transcript = None;
        assert!(!request_text(&build(i)).contains(SUMMARIES_HEADING));
    }

    #[test]
    fn images_become_parts_after_the_text() {
        let mut i = ContextInput::new(Mode::Assist, usize::MAX);
        i.images = vec![CapturedImage {
            bytes: vec![1, 2, 3],
            mime: "image/jpeg".into(),
            width: 1,
            height: 1,
        }];
        let b = build(i);
        let parts = &b.messages[0].parts;
        assert_eq!(parts.len(), 2);
        assert!(matches!(&parts[1], ContentPart::Image { mime, .. } if mime == "image/jpeg"));
        assert!(request_text(&b).contains("(1 screenshot attached.)"));
        assert!(b.input_tokens > IMAGE_TOKENS);
    }

    #[test]
    fn default_windows_and_budgets_follow_ctx_002_and_ctx_003() {
        let c = ContextSettings::default();
        assert_eq!(
            default_window(Mode::Say, &c),
            Some(TranscriptWindow::LastSecs(90))
        );
        assert_eq!(
            default_window(Mode::Assist, &c),
            Some(TranscriptWindow::LastSecs(120))
        );
        assert_eq!(
            default_window(Mode::Ask, &c),
            Some(TranscriptWindow::LastSecs(120))
        );
        assert_eq!(
            default_window(Mode::Recap, &c),
            Some(TranscriptWindow::Full)
        );
        assert_eq!(
            default_window(Mode::Notes, &c),
            Some(TranscriptWindow::Full)
        );
        assert_eq!(default_window(Mode::Code, &c), None);
        assert_eq!(budget_tokens(Tier::Fast, &c), 8_000);
        assert_eq!(budget_tokens(Tier::Smart, &c), 32_000);
        assert!(uses_screen_by_default(Mode::Assist) && uses_screen_by_default(Mode::Code));
        assert!(!uses_screen_by_default(Mode::Ask));
        assert!(uses_personal_context(Mode::Say) && !uses_personal_context(Mode::Recap));
    }
}
