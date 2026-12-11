//! B4-04: assembled requests for every mode, and build time on a large session
//! (CTX-001, CTX-002, CTX-003, CTX-005, PER-003).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use common::{fixture_segments, segment};
use veilr_context::builder::uses_personal_context;
use veilr_context::tokens::{self, CountedText};
use veilr_context::{
    budget_tokens, build, default_window, BuiltContext, ContextInput, PersonalContext, PromptVars,
    ReferenceChunk, TranscriptStore, TranscriptWindow,
};
use veilr_contract::{CapturedImage, Channel, ContextSettings, Mode, SessionId, Tier};
use veilr_llm::{ChatMessage, ContentPart, Role};

fn personal() -> PersonalContext {
    PersonalContext {
        profile: Some(CountedText::new(
            "I'm a backend engineer at a payments company. I prefer short, plain answers.",
        )),
        resume: Some(CountedText::new(
            "Senior Backend Engineer, 2021 to now: led the billing platform rewrite in Rust; \
             cut payment failures by 30%. Backend Engineer, 2017 to 2021: built the invoicing \
             service.",
        )),
        chunks: vec![ReferenceChunk {
            source: "cutover-runbook.md".into(),
            text: "Retries: use exponential backoff with jitter, at most 5 attempts, and an \
                   idempotency key per payment so a retried charge is never taken twice."
                .into(),
        }],
    }
}

fn screenshot() -> CapturedImage {
    CapturedImage {
        bytes: vec![0xFF, 0xD8, 0xFF, 0xE0],
        mime: "image/png".into(),
        width: 1920,
        height: 1080,
    }
}

/// Builds `mode` the way the Assistant will: default window, default screen use,
/// personal context where the mode uses it, the tier's budget.
fn build_mode(mode: Mode, store: &TranscriptStore) -> BuiltContext {
    let cfg = ContextSettings::default();
    let tier = if mode == Mode::Code {
        Tier::Smart
    } else {
        Tier::Fast
    };
    let mut input = ContextInput::new(mode, budget_tokens(tier, &cfg));
    input.vars = PromptVars {
        coding_language: "Rust".into(),
    };
    if let Some(w) = default_window(mode, &cfg) {
        let read = store.read(w, None);
        input.transcript_truncated = read.truncated;
        input.transcript = Some(read.lines());
    }
    if uses_personal_context(mode) {
        input.personal = Some(personal());
    }
    if veilr_context::builder::uses_screen_by_default(mode) {
        input.images = vec![screenshot()];
    }
    match mode {
        Mode::Ask => input.user_text = Some("What's a safe retry policy here?".into()),
        Mode::FollowUp => {
            input.user_text = Some("Make it shorter.".into());
            input.thread = vec![
                ChatMessage::user("What's a safe retry policy here?"),
                ChatMessage::assistant(
                    "Use exponential backoff with jitter and an idempotency key.",
                ),
            ];
        }
        _ => {}
    }
    build(input)
}

/// A readable dump of an assembled request for snapshots.
fn render(b: &BuiltContext) -> String {
    let mut out = format!("=== system ===\n{}\n", b.system);
    for m in &b.messages {
        let role = match m.role {
            Role::User => "user",
            Role::Assistant => "assistant",
        };
        let _ = writeln!(out, "=== {role} ===");
        for p in &m.parts {
            match p {
                ContentPart::Text(t) => {
                    let _ = writeln!(out, "{t}");
                }
                ContentPart::Image { mime, data } => {
                    let _ = writeln!(out, "[image {mime}, {} bytes]", data.len());
                }
            }
        }
    }
    let _ = write!(out, "=== trim ===\n{:?}", b.report);
    out
}

fn standup_store() -> TranscriptStore {
    let store = TranscriptStore::new();
    for s in fixture_segments("standup.json", SessionId::new()) {
        store.insert(s);
    }
    store
}

#[test]
fn snapshots_of_every_assembled_mode() {
    let store = standup_store();
    for mode in [
        Mode::Say,
        Mode::Assist,
        Mode::Ask,
        Mode::Recap,
        Mode::Code,
        Mode::Notes,
        Mode::FollowUp,
    ] {
        let b = build_mode(mode, &store);
        assert!(
            b.report.is_untouched(),
            "{mode:?} should fit: {:?}",
            b.report
        );
        let name = serde_json::to_value(mode).unwrap();
        insta::assert_snapshot!(format!("assembled_{}", name.as_str().unwrap()), render(&b));
    }
}

#[test]
fn transcript_lines_follow_ctx_005_and_echoes_are_left_out() {
    let session = SessionId::new();
    let store = TranscriptStore::new();
    store.insert(segment(session, 65_000, Channel::Them, "How was the trip?"));
    let mut echo = segment(session, 65_100, Channel::You, "How was the trip?");
    echo.is_echo = true;
    store.insert(echo);
    store.insert(segment(session, 70_000, Channel::You, "Great, thanks."));
    let b = build_mode(Mode::Say, &store);
    let ContentPart::Text(msg) = &b.messages[0].parts[0] else {
        panic!("text first");
    };
    assert!(msg.contains("[01:05] Them: How was the trip?\n[01:10] You: Great, thanks.\n"));
}

/// PER-003: context building takes 50 ms or less. Measured on a three-hour session
/// (Recap reads the whole in-memory window) and a Say request with a long résumé
/// that has to be trimmed, after the tokenizer is warmed up as the app does at start.
#[test]
fn build_takes_under_50_ms_on_a_large_session() {
    tokens::warm_up();
    let session = SessionId::new();
    let store = TranscriptStore::new();
    let mut t = 0;
    for i in 0..5_400u64 {
        let channel = if i.is_multiple_of(2) {
            Channel::Them
        } else {
            Channel::You
        };
        let text = format!(
            "Line {i}: we talked about the roadmap, the budget for next quarter and who owns the launch."
        );
        store.insert(segment(session, t, channel, &text));
        t += 2_000;
    }
    // Personal context is counted once when it's loaded (the personal service caches
    // it), not per request, so it's prepared outside the timed part.
    let long_resume =
        CountedText::new("Led teams, shipped products, wrote Rust and TypeScript. ".repeat(1_500));
    assert!(long_resume.tokens() > 8_000);

    let cfg = ContextSettings::default();
    let mut worst = Duration::ZERO;
    for _ in 0..5 {
        // Recap: the whole in-memory window into the Smart budget.
        let start = Instant::now();
        let read = store.read(TranscriptWindow::Full, None);
        let mut input = ContextInput::new(Mode::Recap, budget_tokens(Tier::Smart, &cfg));
        input.transcript_truncated = read.truncated;
        input.transcript = Some(read.lines());
        let recap = build(input);
        worst = worst.max(start.elapsed());
        assert!(recap.report.transcript_lines_dropped > 0);
        assert!(recap.input_tokens <= 32_000);

        // Say: a résumé far over the Fast budget has to be cut.
        let personal = PersonalContext {
            resume: Some(long_resume.clone()),
            ..personal()
        };
        let start = Instant::now();
        let read = store.read(default_window(Mode::Say, &cfg).unwrap(), None);
        let mut input = ContextInput::new(Mode::Say, budget_tokens(Tier::Fast, &cfg));
        input.transcript = Some(read.lines());
        input.personal = Some(personal);
        let say = build(input);
        worst = worst.max(start.elapsed());
        assert!(say.report.resume_trimmed);
        assert!(say.input_tokens <= 8_000);
        assert!(tokens::count(&say.system) < 8_000);
    }
    assert!(
        worst < Duration::from_millis(50),
        "slowest build took {worst:?}"
    );
}

#[test]
fn notes_with_word_corrections() {
    use veilr_context::{Corrections, TranscriptLine};
    use veilr_contract::WordCorrection;

    let session = SessionId::new();
    let corrections = Corrections::new(&[
        WordCorrection {
            correct: "Veilr".into(),
            heard_as: vec!["veiler".into(), "vailer".into()],
        },
        WordCorrection {
            correct: "Kubernetes".into(),
            heard_as: vec!["cooper netties".into()],
        },
    ]);
    let mut segs = vec![
        segment(
            session,
            2_000,
            Channel::Them,
            "Is veiler running on cooper netties yet?",
        ),
        segment(session, 6_000, Channel::You, "Vailer ships next week."),
    ];
    for s in &mut segs {
        s.text = corrections.apply(&s.text).into_owned();
    }
    let mut input = ContextInput::new(
        Mode::Notes,
        budget_tokens(Tier::Smart, &ContextSettings::default()),
    );
    input.transcript = Some(TranscriptLine::from_segments(&segs));
    input.glossary = corrections.glossary().to_vec();
    let b = build(input);
    assert!(b.system.contains("- Veilr\n- Kubernetes"), "{}", b.system);
    let text = render(&b);
    assert!(!text.to_lowercase().contains("veiler"), "{text}");
    insta::assert_snapshot!("assembled_notes_with_corrections", text);
}
