//! `veilr-dev run <mode>`: runs one AI mode end to end through the real Assistant
//! (B4-09), with a fixture transcript and an image file standing in for the screen.
//!
//! ```text
//! veilr-dev tier set fast --provider openai --model gpt-5-mini --vision
//! veilr-dev run say --transcript crates/veilr-context/tests/fixtures/standup.json
//! veilr-dev run assist --transcript standup.json --image shot.png
//! veilr-dev run ask --transcript standup.json --text "What did we agree?" --follow-up "Who owns it?"
//! veilr-dev run code --image problem.png --tier fast
//! ```
//!
//! The transcript file is a JSON array of `{ "channel": "them" | "you", "startMs",
//! "endMs", "text" }`. Personal context (profile, résumé, reference documents) comes
//! from the dev database (`veilr-dev personal ...`), unless `--no-personal`. Nothing is
//! recorded: the fixture transcript has no session row.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Context};
use async_trait::async_trait;
use clap::ValueEnum;
use tokio::sync::mpsc;
use veilr_context::{
    AssistantParts, PersonalSource, SqlitePersonalService, TranscriptStore, VeilrAssistant,
};
use veilr_contract::{
    AiRunRequest, Assistant, CaptureOpts, CapturedImage, ErrorCode, Mode, ResponseEvent,
    ResponseSink, ScreenSource, Segment, SegmentId, SessionId, SettingsService, SttEngineId,
    ThreadId, UserError,
};

use crate::{image_mime, TierArg};

/// Modes that can be run directly (follow-ups go through `--follow-up`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ModeArg {
    /// "What should I say?"
    Say,
    /// Help with the screen (needs `--image`).
    Assist,
    /// A typed question (needs `--text`).
    Ask,
    /// Summary so far.
    Recap,
    /// Coding help from the screen (needs `--image`).
    Code,
    /// End-of-session notes.
    Notes,
}

impl From<ModeArg> for Mode {
    fn from(m: ModeArg) -> Self {
        match m {
            ModeArg::Say => Mode::Say,
            ModeArg::Assist => Mode::Assist,
            ModeArg::Ask => Mode::Ask,
            ModeArg::Recap => Mode::Recap,
            ModeArg::Code => Mode::Code,
            ModeArg::Notes => Mode::Notes,
        }
    }
}

/// Arguments of `veilr-dev run`.
#[derive(Debug, clap::Args)]
pub struct RunArgs {
    /// Mode to run.
    #[arg(value_enum)]
    pub mode: ModeArg,
    /// Transcript fixture: JSON array of `{ channel, startMs, endMs, text }`.
    #[arg(long, value_name = "FILE")]
    pub transcript: Option<PathBuf>,
    /// Image file used as the screenshot (png, jpg, webp, gif).
    #[arg(long, value_name = "FILE")]
    pub image: Option<PathBuf>,
    /// Typed text (the question for Ask; optional for other modes).
    #[arg(long)]
    pub text: Option<String>,
    /// Tier override [default: the mode's tier].
    #[arg(long, value_enum)]
    pub tier: Option<TierArg>,
    /// Don't attach a screenshot, even for Assist and Code.
    #[arg(long, conflicts_with = "screen")]
    pub no_screen: bool,
    /// Attach the screenshot even for modes that don't by default.
    #[arg(long)]
    pub screen: bool,
    /// Leave the transcript out.
    #[arg(long)]
    pub no_transcript: bool,
    /// Don't use personal context from the dev database.
    #[arg(long)]
    pub no_personal: bool,
    /// Follow-up to send after the answer, in the same thread. Repeatable.
    #[arg(long, value_name = "TEXT")]
    pub follow_up: Vec<String>,
}

/// A `ScreenSource` that returns an image file instead of capturing the screen.
#[derive(Debug, Clone)]
pub struct FileScreenSource {
    path: PathBuf,
}

impl FileScreenSource {
    /// Serves `path` (png, jpg, webp or gif).
    pub fn new(path: PathBuf) -> anyhow::Result<Self> {
        image_mime(&path)?;
        if !path.is_file() {
            bail!("{} doesn't exist", path.display());
        }
        Ok(Self { path })
    }
}

/// Width and height from a PNG header; `(0, 0)` for other formats or a bad header.
fn png_size(bytes: &[u8]) -> (u32, u32) {
    let be = |i: usize| {
        bytes
            .get(i..i + 4)
            .and_then(|b| b.try_into().ok())
            .map_or(0, u32::from_be_bytes)
    };
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.get(12..16) == Some(b"IHDR") {
        (be(16), be(20))
    } else {
        (0, 0)
    }
}

#[async_trait]
impl ScreenSource for FileScreenSource {
    async fn capture(&self, _opts: CaptureOpts) -> Result<CapturedImage, UserError> {
        let mime =
            image_mime(&self.path).map_err(|e| UserError::new(ErrorCode::Device, e.to_string()))?;
        let bytes = tokio::fs::read(&self.path).await.map_err(|e| {
            UserError::new(
                ErrorCode::Device,
                format!("couldn't read {}: {e}", self.path.display()),
            )
        })?;
        let (width, height) = png_size(&bytes);
        Ok(CapturedImage {
            bytes,
            mime: mime.to_string(),
            width,
            height,
        })
    }
}

/// Used when no `--image` is given: every capture fails with a hint.
struct NoScreen;

#[async_trait]
impl ScreenSource for NoScreen {
    async fn capture(&self, _opts: CaptureOpts) -> Result<CapturedImage, UserError> {
        Err(UserError::new(
            ErrorCode::Device,
            "No screenshot available: pass --image <file>, or --no-screen.",
        ))
    }
}

/// Loads a transcript fixture as segments of `session`.
pub fn load_transcript(path: &Path, session: SessionId) -> anyhow::Result<Vec<Segment>> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("couldn't read {}", path.display()))?;
    let items: Vec<serde_json::Value> = serde_json::from_str(&raw)
        .with_context(|| format!("{} is not a JSON array", path.display()))?;
    items
        .into_iter()
        .enumerate()
        .map(|(i, v)| {
            let field = |name: &str| {
                v.get(name)
                    .with_context(|| format!("segment {i} has no \"{name}\""))
            };
            let ms = |name: &str| -> anyhow::Result<u64> {
                field(name)?
                    .as_u64()
                    .with_context(|| format!("segment {i}: \"{name}\" is not a number"))
            };
            Ok(Segment {
                id: SegmentId::new(),
                session_id: session,
                channel: serde_json::from_value(field("channel")?.clone()).with_context(|| {
                    format!("segment {i}: \"channel\" must be \"you\" or \"them\"")
                })?,
                t_start_ms: ms("startMs")?,
                t_end_ms: ms("endMs")?,
                text: field("text")?
                    .as_str()
                    .with_context(|| format!("segment {i}: \"text\" is not a string"))?
                    .to_string(),
                engine: SttEngineId::Deepgram,
                is_echo: false,
            })
        })
        .collect()
}

/// Forwards response events to the printing loop.
struct ChannelSink(mpsc::UnboundedSender<ResponseEvent>);

impl ResponseSink for ChannelSink {
    fn send(&self, ev: ResponseEvent) {
        let _ = self.0.send(ev);
    }
}

/// Runs one request and prints it: the answer on stdout, the chrome (mode, tier,
/// model) and usage on stderr. Returns the thread for follow-ups.
async fn run_one(assistant: &VeilrAssistant, req: AiRunRequest) -> anyhow::Result<ThreadId> {
    use std::io::Write as _;
    let (tx, mut rx) = mpsc::unbounded_channel();
    assistant
        .run(req, Arc::new(ChannelSink(tx)))
        .await
        .map_err(|e| match e.action {
            Some(a) => anyhow::anyhow!("{} (suggested: {a:?})", e.message),
            None => anyhow::anyhow!("{}", e.message),
        })?;
    let mut out = std::io::stdout().lock();
    let mut thread = None;
    let mut usage = String::new();
    while let Some(ev) = rx.recv().await {
        match ev {
            ResponseEvent::Started {
                thread_id,
                mode,
                tier,
                model,
                ..
            } => {
                thread = Some(thread_id);
                eprintln!("[{mode:?} · {tier:?} · {model}]");
            }
            ResponseEvent::Delta { text } => {
                out.write_all(text.as_bytes())?;
                out.flush()?;
            }
            ResponseEvent::Usage {
                input_tokens,
                output_tokens,
            } => usage = format!("{input_tokens} in / {output_tokens} out tokens, "),
            ResponseEvent::Done {
                first_token_ms,
                total_ms,
            } => {
                writeln!(out)?;
                eprintln!("[{usage}first token {first_token_ms} ms, total {total_ms} ms]");
                break;
            }
            ResponseEvent::Cancelled => {
                writeln!(out)?;
                bail!("cancelled");
            }
            ResponseEvent::Error { message, .. } => {
                writeln!(out)?;
                bail!("{message}");
            }
        }
    }
    thread.context("the request ended without starting")
}

/// `veilr-dev run`.
pub async fn run(
    args: &RunArgs,
    settings: Arc<dyn SettingsService>,
    backend: Arc<veilr_llm::LlmProviderService>,
    store: veilr_store::Store,
) -> anyhow::Result<()> {
    let session = SessionId::new();
    let transcript = Arc::new(TranscriptStore::new());
    transcript.reset(Some(session));
    if let Some(path) = &args.transcript {
        for seg in load_transcript(path, session)? {
            transcript.insert(seg);
        }
    }
    let mode = Mode::from(args.mode);
    let screen: Arc<dyn ScreenSource> = match &args.image {
        Some(p) => Arc::new(FileScreenSource::new(p.clone())?),
        None => Arc::new(NoScreen),
    };
    let include_screen = if args.no_screen {
        Some(false)
    } else if args.screen {
        Some(true)
    } else if args.image.is_none() && matches!(mode, Mode::Assist | Mode::Code) {
        eprintln!("[no --image given: sending without a screenshot]");
        Some(false)
    } else {
        None
    };
    let personal: Option<Arc<dyn PersonalSource>> = if args.no_personal {
        None
    } else {
        Some(Arc::new(SqlitePersonalService::new(store)))
    };
    let assistant = VeilrAssistant::new(AssistantParts {
        settings,
        backend,
        screen,
        transcript,
        personal,
        recorder: None,
        summaries: None,
    });

    let req = AiRunRequest {
        tier: args.tier.map(Into::into),
        text: args.text.clone(),
        include_screen,
        include_transcript: args.no_transcript.then_some(false),
        ..AiRunRequest::new(mode)
    };
    let thread = run_one(&assistant, req).await?;
    for text in &args.follow_up {
        eprintln!();
        eprintln!("> {text}");
        let req = AiRunRequest {
            text: Some(text.clone()),
            thread_id: Some(thread),
            include_transcript: args.no_transcript.then_some(false),
            ..AiRunRequest::new(Mode::FollowUp)
        };
        run_one(&assistant, req).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_png_size_and_fixture_transcripts() {
        assert_eq!(png_size(veilr_llm::vision::TEST_IMAGE_PNG), (64, 64));
        assert_eq!(png_size(b"not a png"), (0, 0));

        let dir = std::env::temp_dir().join(format!("veilr-dev-run-{}", SessionId::new()));
        std::fs::create_dir_all(&dir).ok();
        let p = dir.join("t.json");
        std::fs::write(
            &p,
            r#"[{"channel":"them","startMs":0,"endMs":900,"text":"Hi"}]"#,
        )
        .ok();
        let s = SessionId::new();
        let segs = load_transcript(&p, s).ok().unwrap_or_default();
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].channel, veilr_contract::Channel::Them);
        std::fs::write(
            &p,
            r#"[{"channel":"robot","startMs":0,"endMs":1,"text":"x"}]"#,
        )
        .ok();
        assert!(load_transcript(&p, s).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
