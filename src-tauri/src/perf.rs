//! Performance marks for the perf harness (A5-05, SRS §7.1 and §10.1).
//!
//! The harness (`pnpm perf`, see `src-tauri/perf/`) builds a release app with the `perf`
//! cargo feature and starts it with `VEILR_PERF=1`. Only then:
//!
//! - every mark below is logged on the `veilr::perf` tracing target and appended as one
//!   JSON line to the file named by `VEILR_PERF_OUT`, which the harness reads back;
//! - the mock settings are seeded like the E2E suite's (a mock provider on both tiers, a
//!   cloud STT engine so no whisper model loads, PER-006 and PER-007). With
//!   `VEILR_PERF_STT=local` the default local whisper engine is kept instead (PER-005, the
//!   local half of PER-007, the A3 soak run);
//! - the assistant streams a long answer of [`LONG_ANSWER_TOKENS`] tokens, for PER-009.
//!
//! Shipped builds don't have the feature, so every function here is a no-op for them.
//! Marks hold timings, sizes and action names only: never transcript, answer text or
//! pixels (SCR-004, SET-003).
//!
//! | Mark | Requirement | What it measures |
//! |---|---|---|
//! | `PER-001` | Cold start | Process creation to the overlay UI attaching its channel (`ai_attach`). |
//! | `hotkey` | PER-002 | Wall-clock time (ms since the Unix epoch) the Core saw a hotkey; the harness pairs it with the paint it observes in the page. |
//! | `PER-008` | Screenshot | Capture plus encode of one screenshot, as the assistant gets it. |
//! | `PER-005` | Final segment | End of an utterance (its `t_end_ms`) to the final segment leaving the pipeline, with the channel and the engine. |

use std::collections::HashMap;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;
use veilr_contract::{
    AiRunRequest, Assistant, Channel, HotkeyAction, RequestId, ResponseEvent, ResponseSink,
    SttEngineId, Tier, UserError,
};

/// Env var that turns the marks on (with the `perf` feature).
pub const PERF_ENV: &str = "VEILR_PERF";
/// Env var naming the JSON-lines file marks are appended to.
pub const PERF_OUT_ENV: &str = "VEILR_PERF_OUT";
/// Tokens in the long answer streamed in perf mode (PER-009: "up to 2,000 tokens").
pub const LONG_ANSWER_TOKENS: usize = 2_000;

/// When [`launched`] was called, the fallback start time where the OS can't say when the
/// process was created.
static LAUNCH: OnceLock<Instant> = OnceLock::new();
/// The cold-start mark is taken once per process.
static READY_MARKED: AtomicBool = AtomicBool::new(false);
/// When the running session started, on the same footing as segment times (STT-007).
static SESSION_T0: Mutex<Option<Instant>> = Mutex::new(None);
/// The open marks file, if any.
static OUT: OnceLock<Option<Mutex<std::fs::File>>> = OnceLock::new();

/// Whether this build and launch record marks: the `perf` feature and `VEILR_PERF=1`.
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| cfg!(feature = "perf") && std::env::var(PERF_ENV).is_ok_and(|v| v == "1"))
}

/// Env var that keeps local whisper in perf mode (`local`).
pub const PERF_STT_ENV: &str = "VEILR_PERF_STT";

/// Whether perf mode keeps the local whisper engine instead of the cloud mock.
pub fn local_stt() -> bool {
    std::env::var(PERF_STT_ENV).is_ok_and(|v| v == "local")
}

/// A new session's audio clock starts now (segment times count from here).
pub fn session_started() {
    if !enabled() {
        return;
    }
    if let Ok(mut t0) = SESSION_T0.lock() {
        *t0 = Some(Instant::now());
    }
}

/// PER-005: a final segment for `channel` whose audio ended at `t_end_ms` (ms since the
/// session started) leaves the pipeline now. `chars` is its length, never its text.
pub fn final_segment(channel: Channel, engine: SttEngineId, t_end_ms: u64, chars: usize) {
    if !enabled() {
        return;
    }
    let Some(t0) = SESSION_T0.lock().ok().and_then(|t| *t) else {
        return;
    };
    let lag = t0.elapsed().saturating_sub(Duration::from_millis(t_end_ms));
    mark(
        "PER-005",
        ms_f64(lag),
        &[
            ("channel", format!("{channel:?}").into()),
            ("engine", format!("{engine:?}").into()),
            ("chars", chars.into()),
        ],
    );
}

/// Call first thing in `run()`.
pub fn launched() {
    LAUNCH.get_or_init(Instant::now);
}

/// PER-001: the overlay UI is up. Only the first call per process counts (the overlay
/// attaches again after a reload).
pub fn overlay_ready() {
    if !enabled() || READY_MARKED.swap(true, Ordering::SeqCst) {
        return;
    }
    let (ms, from) = match os::process_age() {
        Some(age) => (age, "process_created"),
        None => (
            LAUNCH.get().map(Instant::elapsed).unwrap_or_default(),
            "run_called",
        ),
    };
    mark("PER-001", ms_f64(ms), &[("from", from.into())]);
}

/// PER-002: the Core received `action`'s hotkey now.
pub fn hotkey(action: HotkeyAction) {
    if !enabled() {
        return;
    }
    let epoch_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(ms_f64)
        .unwrap_or_default();
    mark(
        "hotkey",
        0.0,
        &[
            ("action", format!("{action:?}").into()),
            ("epochMs", epoch_ms.into()),
        ],
    );
}

/// PER-008: `count` screenshots totalling `bytes` were captured and encoded in `took`.
pub fn screenshot(took: Duration, count: usize, bytes: usize) {
    if !enabled() {
        return;
    }
    mark(
        "PER-008",
        ms_f64(took),
        &[("count", count.into()), ("bytes", bytes.into())],
    );
}

fn ms_f64(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// Logs one mark and appends it to the marks file.
fn mark(metric: &str, ms: f64, extra: &[(&str, serde_json::Value)]) {
    tracing::info!(target: "veilr::perf", metric, ms, "perf mark");
    let mut line = serde_json::json!({
        "metric": metric,
        "ms": ms,
        "pid": std::process::id(),
    });
    if let Some(obj) = line.as_object_mut() {
        for (k, v) in extra {
            obj.insert((*k).to_string(), v.clone());
        }
    }
    let out = OUT.get_or_init(|| {
        let path = std::env::var_os(PERF_OUT_ENV)?;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map(Mutex::new)
            .map_err(|e| tracing::warn!(error = %e, "could not open the perf marks file"))
            .ok()
    });
    if let Some(Ok(mut f)) = out.as_ref().map(Mutex::lock) {
        let _ = writeln!(f, "{line}");
    }
}

#[cfg(target_os = "windows")]
mod os {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

    /// 100 ns ticks between 1601-01-01 (FILETIME epoch) and 1970-01-01.
    const EPOCH_DIFF_TICKS: u64 = 116_444_736_000_000_000;

    /// How long ago the OS created this process.
    pub fn process_age() -> Option<Duration> {
        let (mut created, mut exited, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        // SAFETY: the pseudo-handle of the current process is always valid, and every
        // out-pointer refers to a live local.
        unsafe {
            GetProcessTimes(
                GetCurrentProcess(),
                &mut created,
                &mut exited,
                &mut kernel,
                &mut user,
            )
        }
        .ok()?;
        let ticks = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
        let since_epoch = Duration::from_nanos(ticks.checked_sub(EPOCH_DIFF_TICKS)? * 100);
        SystemTime::now()
            .duration_since(UNIX_EPOCH + since_epoch)
            .ok()
    }
}

#[cfg(not(target_os = "windows"))]
mod os {
    use std::time::Duration;

    /// Not known here; the caller falls back to the time `run()` was called.
    pub fn process_age() -> Option<Duration> {
        None
    }
}

/// The text of the long answer: `tokens` space-separated words in Markdown with
/// paragraphs, lists and a code block now and then, so rendering does real work.
pub fn long_answer(tokens: usize) -> Vec<String> {
    const WORDS: [&str; 12] = [
        "latency", "budget", "overlay", "stream", "token", "render", "frame", "panel", "context",
        "answer", "screen", "voice",
    ];
    let mut out = Vec::with_capacity(tokens + 1);
    out.push("**Suggested reply:** ".to_string());
    for i in 0..tokens {
        let word = WORDS[i % WORDS.len()];
        let piece = match i % 120 {
            0 if i > 0 => format!("\n\n## Part {}\n\n{word} ", i / 120),
            40 => format!("\n\n- {word} "),
            50 => format!("\n- {word} "),
            60 => format!("\n- {word}\n\n"),
            90 => format!("\n\n```rust\nfn {word}_{i}() -> u32 {{ {i} }}\n```\n\n"),
            _ => format!("{word} "),
        };
        out.push(piece);
    }
    out
}

/// Perf-mode assistant: streams [`long_answer`] at about a fast model's speed (four
/// tokens per 16 ms tick, roughly 250 tokens/s), honouring cancel and replacing the
/// previous request like the real one (LLM-005). Used instead of the contract mock only
/// when [`enabled`]; goes away with the mocks at the join.
pub struct LongAnswerAssistant {
    tokens: usize,
    tick: Duration,
    running: Arc<Mutex<HashMap<RequestId, CancellationToken>>>,
    current: Mutex<Option<RequestId>>,
}

impl Default for LongAnswerAssistant {
    fn default() -> Self {
        Self::new(LONG_ANSWER_TOKENS, Duration::from_millis(16))
    }
}

impl LongAnswerAssistant {
    /// Streams `tokens` tokens, four per `tick`.
    pub fn new(tokens: usize, tick: Duration) -> Self {
        Self {
            tokens,
            tick,
            running: Arc::default(),
            current: Mutex::default(),
        }
    }
}

#[async_trait]
impl Assistant for LongAnswerAssistant {
    async fn run(
        &self,
        req: AiRunRequest,
        sink: Arc<dyn ResponseSink>,
    ) -> Result<RequestId, UserError> {
        let id = RequestId::new();
        let token = CancellationToken::new();
        {
            let mut running = self
                .running
                .lock()
                .map_err(|_| UserError::internal("The perf assistant is unavailable."))?;
            if let Ok(mut cur) = self.current.lock() {
                if let (Some(prev), None) = (cur.take(), req.thread_id) {
                    if let Some(t) = running.get(&prev) {
                        t.cancel();
                    }
                }
                *cur = Some(id);
            }
            running.insert(id, token.clone());
        }
        let running = Arc::clone(&self.running);
        let tier = req.tier.unwrap_or(Tier::Fast);
        let (tokens, tick) = (self.tokens, self.tick);
        tokio::spawn(async move {
            stream_long(id, req, tier, (tokens, tick), &token, sink.as_ref()).await;
            if let Ok(mut r) = running.lock() {
                r.remove(&id);
            }
        });
        Ok(id)
    }

    fn cancel(&self, id: RequestId) {
        if let Ok(r) = self.running.lock() {
            if let Some(t) = r.get(&id) {
                t.cancel();
            }
        }
    }
}

async fn stream_long(
    id: RequestId,
    req: AiRunRequest,
    tier: Tier,
    (tokens, tick): (usize, Duration),
    token: &CancellationToken,
    sink: &dyn ResponseSink,
) {
    let start = Instant::now();
    sink.send(ResponseEvent::Started {
        request_id: id,
        thread_id: req.thread_id.unwrap_or_default(),
        mode: req.mode,
        tier,
        model: "perf-long".into(),
    });
    let pieces = long_answer(tokens);
    let mut tick = tokio::time::interval(tick);
    let mut first_token_ms = None;
    for chunk in pieces.chunks(4) {
        tokio::select! {
            _ = token.cancelled() => { sink.send(ResponseEvent::Cancelled); return; }
            _ = tick.tick() => {}
        }
        first_token_ms.get_or_insert_with(|| start.elapsed().as_millis() as u64);
        sink.send(ResponseEvent::Delta {
            text: chunk.concat(),
        });
    }
    sink.send(ResponseEvent::Usage {
        input_tokens: 512,
        output_tokens: u32::try_from(tokens).unwrap_or(u32::MAX),
    });
    sink.send(ResponseEvent::Done {
        first_token_ms: first_token_ms.unwrap_or_default(),
        total_ms: start.elapsed().as_millis() as u64,
    });
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use veilr_contract::Mode;

    use super::*;

    #[test]
    fn long_answer_has_the_token_count_and_markdown() {
        let a = long_answer(LONG_ANSWER_TOKENS);
        // The lead-in plus one piece per token.
        assert_eq!(a.len(), LONG_ANSWER_TOKENS + 1);
        let text = a.concat();
        assert!(text.starts_with("**Suggested reply:**"));
        assert!(text.contains("\n- "), "a list");
        assert!(text.contains("```rust"), "a code block");
        assert!(text.contains("## Part 1"), "headings");
    }

    #[test]
    fn marks_are_off_without_the_feature_or_env() {
        // Tests run without VEILR_PERF, so nothing is recorded.
        assert!(!enabled());
        overlay_ready();
        assert!(!READY_MARKED.load(Ordering::SeqCst));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn process_age_is_known_and_small() {
        let age = os::process_age().unwrap();
        assert!(age < Duration::from_secs(3600), "{age:?}");
    }

    #[tokio::test]
    async fn long_answer_streams_to_done() {
        #[derive(Default)]
        struct Collect(Mutex<Vec<ResponseEvent>>);
        impl ResponseSink for Collect {
            fn send(&self, ev: ResponseEvent) {
                self.0.lock().unwrap().push(ev);
            }
        }
        let sink = Arc::new(Collect::default());
        let a = LongAnswerAssistant::new(40, Duration::from_millis(1));
        a.run(AiRunRequest::new(Mode::Say), sink.clone())
            .await
            .unwrap();
        for _ in 0..200 {
            let done = matches!(
                sink.0.lock().unwrap().last(),
                Some(ResponseEvent::Done { .. })
            );
            if done {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let evs = sink.0.lock().unwrap();
        assert!(matches!(evs.first(), Some(ResponseEvent::Started { .. })));
        assert!(matches!(evs.last(), Some(ResponseEvent::Done { .. })));
        let deltas = evs
            .iter()
            .filter(|e| matches!(e, ResponseEvent::Delta { .. }))
            .count();
        assert_eq!(deltas, 41_usize.div_ceil(4));
    }
}
