//! [`SttEngine`] over whisper.cpp through `whisper-rs`, on the CPU (STT-001, BLD-002).
//!
//! One stream per channel. The stream buffers audio until the pipeline sends
//! `UtteranceEnd`, then transcribes the utterance and sends a `Final`. While an utterance
//! grows it sends a `Partial` every [`WhisperOptions::partial_every_ms`] of new audio,
//! if the CPU is free (STT-008).
//!
//! - Inference runs on the blocking pool (`spawn_blocking`), never on the async runtime.
//! - Both channels share one loaded model (an `Arc<WhisperContext>`); each stream has its own
//!   `WhisperState`. A semaphore lets one inference run at a time, because each one
//!   already uses every thread it is given (default: physical cores minus one). Finals
//!   wait for their turn; partials are skipped when the other channel is busy.
//! - Finals come first (PER-005): while a final waits for the gate, no partial starts, and
//!   a running partial is aborted through whisper's abort callback.
//! - Partials shrink whisper's encoder window (`audio_ctx`) to the audio they hold instead
//!   of encoding the full 30 s, which is most of their cost (PER-007). Finals keep the full
//!   window, so their accuracy is unchanged.
//! - The model is checked against its SHA-256 before it is loaded (SEC-006).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Once};
use std::time::Instant;

use async_trait::async_trait;
use tokio::sync::{mpsc, Mutex, Semaphore};
use veilr_contract::{
    Channel, ErrorCode, SttConfig, SttEngine, SttEngineId, SttEvent, SttInput, SttStream,
    UserAction, UserError, STT_SAMPLE_RATE_HZ,
};
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

use crate::manifest::DEFAULT_MODEL_ID;
use crate::models::{ModelError, ModelManager};

const SAMPLES_PER_MS: usize = STT_SAMPLE_RATE_HZ as usize / 1000;

/// Queue between the pipeline and a stream: about 25 s of 100 ms frames, so a slow
/// final never blocks capture.
const AUDIO_QUEUE: usize = 256;

/// Tuning for [`WhisperEngine`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhisperOptions {
    /// Send a partial after this much new audio in an open utterance; `None` = finals only.
    pub partial_every_ms: Option<u32>,
    /// Utterances shorter than this are dropped (clicks, coughs).
    pub min_utterance_ms: u32,
    /// Transcribe without waiting for `UtteranceEnd` once this much audio is buffered
    /// (whisper's window is 30 s; passthrough streams never send markers).
    pub max_buffer_ms: u32,
}

impl Default for WhisperOptions {
    fn default() -> Self {
        Self {
            partial_every_ms: Some(2_000),
            min_utterance_ms: 250,
            max_buffer_ms: 28_000,
        }
    }
}

/// Default inference threads: physical cores minus one, at least one (STT-001).
pub fn default_threads() -> u16 {
    let cores = num_cpus::get_physical().saturating_sub(1).max(1);
    u16::try_from(cores).unwrap_or(u16::MAX)
}

/// Local whisper engine, registered under [`SttEngineId::WhisperLocal`].
pub struct WhisperEngine {
    models: Arc<ModelManager>,
    loaded: Mutex<Option<(PathBuf, Arc<WhisperContext>)>>,
    gate: Arc<Semaphore>,
    /// Finals waiting for the gate, across both channels.
    finals_waiting: Arc<AtomicUsize>,
    opts: WhisperOptions,
}

impl WhisperEngine {
    /// An engine that loads models through `models`.
    pub fn new(models: Arc<ModelManager>) -> Self {
        Self::with_options(models, WhisperOptions::default())
    }

    /// An engine with custom tuning.
    pub fn with_options(models: Arc<ModelManager>, opts: WhisperOptions) -> Self {
        install_log_hook();
        Self {
            models,
            loaded: Mutex::new(None),
            gate: Arc::new(Semaphore::new(1)),
            finals_waiting: Arc::new(AtomicUsize::new(0)),
            opts,
        }
    }

    /// Loads (or reuses) the context for `path` on the blocking pool.
    async fn context(&self, model_id: &str, path: &Path) -> Result<Arc<WhisperContext>, UserError> {
        let mut loaded = self.loaded.lock().await;
        if let Some((p, ctx)) = loaded.as_ref() {
            if p == path {
                return Ok(ctx.clone());
            }
        }
        // Free the old model before loading another.
        *loaded = None;
        let p = path.to_owned();
        let t0 = Instant::now();
        let ctx = tokio::task::spawn_blocking(move || {
            WhisperContext::new_with_params(&p, WhisperContextParameters::default())
        })
        .await
        .map_err(|_| load_error(model_id))?
        .map_err(|e| {
            tracing::warn!(model = model_id, error = %e, "whisper could not load the model");
            load_error(model_id)
        })?;
        let ctx = Arc::new(ctx);
        tracing::info!(
            model = model_id,
            ms = t0.elapsed().as_millis() as u64,
            "whisper model loaded"
        );
        *loaded = Some((path.to_owned(), ctx.clone()));
        Ok(ctx)
    }
}

#[async_trait]
impl SttEngine for WhisperEngine {
    fn id(&self) -> SttEngineId {
        SttEngineId::WhisperLocal
    }

    async fn start(&self, channel: Channel, cfg: SttConfig) -> Result<SttStream, UserError> {
        let model_id = cfg
            .model
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_MODEL_ID.to_owned());
        let path = self
            .models
            .verified_path(&model_id)
            .await
            .map_err(|e| model_error(&model_id, &e))?;
        let ctx = self.context(&model_id, &path).await?;
        let state = ctx.create_state().map_err(|e| {
            tracing::warn!(error = %e, "whisper could not create a decoder state");
            load_error(&model_id)
        })?;
        let threads = cfg
            .threads
            .filter(|t| *t > 0)
            .unwrap_or_else(default_threads);
        let language = match cfg.language.trim() {
            "" => "en".to_owned(),
            l => l.to_owned(),
        };
        let initial_prompt = vocabulary_prompt(&cfg.vocabulary);

        let (audio_tx, audio_rx) = mpsc::channel(AUDIO_QUEUE);
        let (events_tx, events_rx) = mpsc::channel(64);
        let stream = Stream {
            channel,
            ctx,
            state: Some(state),
            params: Params {
                language,
                threads: i32::from(threads),
                initial_prompt,
            },
            opts: self.opts.clone(),
            gate: self.gate.clone(),
            finals_waiting: self.finals_waiting.clone(),
            events: events_tx,
        };
        tokio::spawn(stream.run(audio_rx));
        tracing::info!(?channel, model = %model_id, threads, "local transcription started");
        Ok(SttStream {
            audio_tx,
            events_rx,
        })
    }
}

#[derive(Clone)]
struct Params {
    language: String,
    threads: i32,
    /// The user's vocabulary as a decoder prompt; finals only.
    initial_prompt: Option<String>,
}

/// Longest vocabulary prompt, in characters. whisper.cpp keeps at most half its
/// 448-token text context for the prompt; this stays well under that.
pub const MAX_PROMPT_CHARS: usize = 600;

/// The user's vocabulary as a whisper initial prompt (`"Vocabulary: A, B."`), adding
/// terms in order while it stays under [`MAX_PROMPT_CHARS`]. `None` when empty.
pub fn vocabulary_prompt(vocabulary: &[String]) -> Option<String> {
    let mut list = String::new();
    for term in vocabulary
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
    {
        let sep = if list.is_empty() { "" } else { ", " };
        if list.len() + sep.len() + term.len() > MAX_PROMPT_CHARS {
            break;
        }
        list.push_str(sep);
        list.push_str(term);
    }
    (!list.is_empty()).then(|| format!("Vocabulary: {list}."))
}

struct Stream {
    channel: Channel,
    ctx: Arc<WhisperContext>,
    state: Option<WhisperState>,
    params: Params,
    opts: WhisperOptions,
    gate: Arc<Semaphore>,
    finals_waiting: Arc<AtomicUsize>,
    events: mpsc::Sender<SttEvent>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Partial,
    Final,
}

impl Stream {
    async fn run(mut self, mut rx: mpsc::Receiver<SttInput>) {
        let mut buf: Vec<f32> = Vec::new();
        let mut buf_t0 = 0u64;
        let mut since_partial = 0usize;
        let max_buffer = self.opts.max_buffer_ms as usize * SAMPLES_PER_MS;
        let partial_every = self
            .opts
            .partial_every_ms
            .map(|ms| ms as usize * SAMPLES_PER_MS);
        loop {
            match rx.recv().await {
                Some(SttInput::Frame(f)) => {
                    if buf.is_empty() {
                        buf_t0 = f.t_ms;
                    }
                    since_partial += f.samples.len();
                    buf.extend_from_slice(&f.samples);
                    if buf.len() >= max_buffer {
                        let end = buf_t0 + (buf.len() / SAMPLES_PER_MS) as u64;
                        if !self.finalize(&mut buf, buf_t0, end).await {
                            return;
                        }
                        since_partial = 0;
                    } else if partial_every.is_some_and(|n| since_partial >= n) && rx.is_empty() {
                        // Caught up with the pipeline, no final waiting and the CPU is free:
                        // show progress.
                        let permit = if self.finals_waiting.load(Ordering::SeqCst) == 0 {
                            self.gate.clone().try_acquire_owned().ok()
                        } else {
                            None
                        };
                        if let Some(permit) = permit {
                            since_partial = 0;
                            let text = self.infer(buf.clone(), Kind::Partial).await;
                            drop(permit);
                            if let Ok(text) = text {
                                if !text.is_empty() {
                                    let ev = SttEvent::Partial {
                                        channel: self.channel,
                                        text,
                                        t_start_ms: buf_t0,
                                    };
                                    if self.events.send(ev).await.is_err() {
                                        return;
                                    }
                                }
                            }
                        }
                    }
                }
                Some(SttInput::UtteranceEnd { t_end_ms }) => {
                    if !self.finalize(&mut buf, buf_t0, t_end_ms).await {
                        return;
                    }
                    since_partial = 0;
                }
                None => {
                    let end = buf_t0 + (buf.len() / SAMPLES_PER_MS) as u64;
                    let _ = self.finalize(&mut buf, buf_t0, end).await;
                    tracing::info!(channel = ?self.channel, "local transcription stopped");
                    return;
                }
            }
        }
    }

    /// Transcribes and clears the buffer. Returns false if the receiver is gone.
    async fn finalize(&mut self, buf: &mut Vec<f32>, t_start_ms: u64, t_end_ms: u64) -> bool {
        let samples = std::mem::take(buf);
        if samples.len() < self.opts.min_utterance_ms as usize * SAMPLES_PER_MS {
            return true;
        }
        if is_near_silent(&samples) {
            // Whisper invents words ("you", "Thank you.") for silence; don't ask it.
            return true;
        }
        let audio_ms = samples.len() / SAMPLES_PER_MS;
        let t0 = Instant::now();
        // Announce the wait so a running partial stops and no new one starts.
        self.finals_waiting.fetch_add(1, Ordering::SeqCst);
        let permit = self.gate.clone().acquire_owned().await;
        self.finals_waiting.fetch_sub(1, Ordering::SeqCst);
        let result = self.infer(samples, Kind::Final).await;
        drop(permit);
        tracing::debug!(
            channel = ?self.channel,
            audio_ms,
            took_ms = t0.elapsed().as_millis() as u64,
            "whisper final"
        );
        let ev = match result {
            Ok(text) if text.is_empty() => return true,
            Ok(text) => SttEvent::Final {
                channel: self.channel,
                text,
                t_start_ms,
                t_end_ms: t_end_ms.max(t_start_ms + 1),
            },
            Err(e) => SttEvent::Error(e),
        };
        self.events.send(ev).await.is_ok()
    }

    /// Runs whisper on the blocking pool with this stream's state.
    async fn infer(&mut self, samples: Vec<f32>, kind: Kind) -> Result<String, UserError> {
        let mut state = match self.state.take() {
            Some(s) => s,
            None => self.ctx.create_state().map_err(|_| infer_error())?,
        };
        let params = self.params.clone();
        let waiting = self.finals_waiting.clone();
        let joined = tokio::task::spawn_blocking(move || {
            let r = transcribe(&mut state, &samples, &params, kind, waiting);
            (state, r)
        })
        .await;
        match joined {
            Ok((state, r)) => {
                self.state = Some(state);
                r.map_err(|e| {
                    if kind == Kind::Partial {
                        // Most likely aborted for a final; partials are disposable.
                        tracing::debug!(channel = ?self.channel, error = %e, "whisper partial stopped");
                        return infer_error();
                    }
                    tracing::warn!(channel = ?self.channel, error = %e, "whisper inference failed");
                    infer_error()
                })
            }
            // The state is lost with the panicked task; the next call makes a new one.
            Err(_) => Err(infer_error()),
        }
    }
}

/// Encoder positions per second of audio (whisper: 1500 for its 30 s window).
const AUDIO_CTX_PER_S: usize = 50;
/// Encoder positions added to a partial's window, so words at the end aren't cut.
const AUDIO_CTX_MARGIN: usize = 64;
/// Smallest partial window (about 10 s): tighter windows make whisper repeat itself on
/// short audio.
const AUDIO_CTX_MIN: usize = 512;
/// Whisper's full encoder window.
const AUDIO_CTX_FULL: usize = 1500;

/// Encoder window for a partial over `samples` samples: the audio plus a margin, at most
/// the full window.
pub fn partial_audio_ctx(samples: usize) -> usize {
    let secs = samples.div_ceil(STT_SAMPLE_RATE_HZ as usize);
    (secs * AUDIO_CTX_PER_S + AUDIO_CTX_MARGIN).clamp(AUDIO_CTX_MIN, AUDIO_CTX_FULL)
}

/// Token cap for a partial over `samples` samples: about 3 tokens per second plus a few.
pub fn partial_max_tokens(samples: usize) -> usize {
    samples.div_ceil(STT_SAMPLE_RATE_HZ as usize) * 3 + 8
}

/// whisper.cpp abort callback: stop when a final is waiting. `data` points to the engine's
/// `finals_waiting` counter.
unsafe extern "C" fn abort_if_final_waiting(data: *mut std::ffi::c_void) -> bool {
    // SAFETY: the caller passes a pointer to an `AtomicUsize` that outlives the call.
    let waiting = unsafe { &*data.cast::<AtomicUsize>() };
    waiting.load(Ordering::SeqCst) > 0
}

/// One whisper pass. Pads very short audio to one second, which whisper handles better.
/// A partial uses a window sized to its audio and stops early once a final waits.
fn transcribe(
    state: &mut WhisperState,
    samples: &[f32],
    p: &Params,
    kind: Kind,
    finals_waiting: Arc<AtomicUsize>,
) -> Result<String, whisper_rs::WhisperError> {
    let mut padded: Vec<f32>;
    let mut audio = samples;
    if audio.len() < STT_SAMPLE_RATE_HZ as usize {
        padded = samples.to_vec();
        padded.resize(STT_SAMPLE_RATE_HZ as usize, 0.0);
        audio = &padded;
    }

    let mut fp = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
    fp.set_n_threads(p.threads);
    fp.set_language(Some(p.language.as_str()));
    fp.set_translate(false);
    fp.set_no_context(true);
    fp.set_no_timestamps(true);
    fp.set_single_segment(kind == Kind::Partial);
    if kind == Kind::Partial {
        let ctx = partial_audio_ctx(audio.len());
        fp.set_audio_ctx(i32::try_from(ctx).unwrap_or(0));
        // Speech runs at about 3 tokens a second; the cap stops the repetition a short
        // window can cause.
        fp.set_max_tokens(i32::try_from(partial_max_tokens(audio.len())).unwrap_or(0));
        // `set_abort_callback_safe` (whisper-rs 0.16) casts its boxed closure to the wrong
        // type, so the plain callback is used with a pointer to the counter instead.
        // SAFETY: `abort_if_final_waiting` only reads an `AtomicUsize` through the pointer,
        // and `finals_waiting` (an `Arc` that owns it) outlives `state.full` below.
        unsafe {
            fp.set_abort_callback(Some(abort_if_final_waiting));
            fp.set_abort_callback_user_data(Arc::as_ptr(&finals_waiting).cast_mut().cast());
        }
    }
    // Partials skip the prompt: it adds decoder work and partials are replaced anyway.
    if kind == Kind::Final {
        if let Some(prompt) = &p.initial_prompt {
            fp.set_initial_prompt(prompt);
        }
    }
    fp.set_suppress_blank(true);
    fp.set_suppress_nst(true);
    fp.set_print_special(false);
    fp.set_print_progress(false);
    fp.set_print_realtime(false);
    fp.set_print_timestamps(false);
    state.full(fp, audio)?;

    let mut text = String::new();
    for seg in state.as_iter() {
        let s = seg.to_str_lossy()?;
        let s = s.trim();
        if s.is_empty() || is_non_speech_tag(s) || seg.no_speech_probability() > NO_SPEECH_MAX {
            continue;
        }
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(s);
    }
    Ok(text)
}

/// Segments whisper itself rates as more likely silence than speech are dropped.
const NO_SPEECH_MAX: f32 = 0.6;

/// RMS below this (about −60 dBFS) is treated as silence and never transcribed.
const SILENCE_RMS: f32 = 0.001;

/// True for audio with essentially no signal (fixed windows during silence, a muted mic).
pub fn is_near_silent(samples: &[f32]) -> bool {
    if samples.is_empty() {
        return true;
    }
    let mean_sq = samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32;
    mean_sq.sqrt() < SILENCE_RMS
}

/// Whisper's markers for non-speech, such as `[BLANK_AUDIO]`, `(music)` or `[ Silence ]`.
pub fn is_non_speech_tag(s: &str) -> bool {
    let s = s.trim();
    (s.starts_with('[') && s.ends_with(']')) || (s.starts_with('(') && s.ends_with(')'))
}

fn model_error(model_id: &str, e: &ModelError) -> UserError {
    e.to_user_error(model_id)
}

fn load_error(model_id: &str) -> UserError {
    UserError::new(
        ErrorCode::Storage,
        format!("Veilr couldn't load the transcription model {model_id}. Download it again, or pick another model in Settings → Transcription."),
    )
    .with_action(UserAction::RedownloadModel {
        model_id: model_id.to_owned(),
    })
}

fn infer_error() -> UserError {
    UserError::internal(
        "Local transcription failed on a piece of audio. Veilr keeps listening; if this keeps happening, try a smaller model.",
    )
}

/// Routes whisper.cpp and ggml logs into `tracing` (debug level) instead of stderr.
fn install_log_hook() {
    static ONCE: Once = Once::new();
    ONCE.call_once(whisper_rs::install_logging_hooks);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vocabulary_prompt_lists_terms_under_the_cap() {
        let v = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            vocabulary_prompt(&v(&["Veilr", " ", "Tauri"])).as_deref(),
            Some("Vocabulary: Veilr, Tauri.")
        );
        assert_eq!(vocabulary_prompt(&[]), None);
        let long = v(&["a".repeat(400).as_str(), "b".repeat(400).as_str()]);
        let p = vocabulary_prompt(&long).unwrap();
        assert!(p.len() < MAX_PROMPT_CHARS + 20 && !p.contains("bbb"), "{p}");
    }

    #[test]
    fn non_speech_tags_are_recognised() {
        assert!(is_non_speech_tag("[BLANK_AUDIO]"));
        assert!(is_non_speech_tag(" (music) "));
        assert!(is_non_speech_tag("[ Silence ]"));
        assert!(!is_non_speech_tag("Hello (there)."));
        assert!(!is_non_speech_tag("And so, my fellow Americans"));
    }

    #[test]
    fn near_silence_is_detected() {
        assert!(is_near_silent(&[]));
        assert!(is_near_silent(&vec![0.0; 16_000]));
        assert!(is_near_silent(&vec![0.0005; 16_000]));
        assert!(!is_near_silent(&vec![0.01; 16_000]));
    }

    #[test]
    fn partial_window_fits_the_audio() {
        // 50 positions per second plus the margin, between about 10 s and the full window.
        assert_eq!(partial_audio_ctx(16_000), 512);
        assert_eq!(partial_audio_ctx(12 * 16_000), 664);
        assert_eq!(partial_audio_ctx(12 * 16_000 + 1), 714);
        assert_eq!(partial_audio_ctx(40 * 16_000), 1500);
        assert_eq!(partial_max_tokens(3 * 16_000), 17);
    }

    #[test]
    fn threads_default_to_physical_cores_minus_one() {
        let t = default_threads();
        assert!(t >= 1);
        assert!(usize::from(t) <= num_cpus::get_physical().max(1));
    }

    #[tokio::test]
    async fn a_missing_model_is_a_plain_english_error_with_redownload() {
        let dir = tempfile::tempdir().unwrap();
        let models = Arc::new(ModelManager::new(
            dir.path(),
            Arc::new(veilr_contract::mock::NullEventSink),
        ));
        let engine = WhisperEngine::new(models);
        let err = engine
            .start(Channel::You, SttConfig::default())
            .await
            .unwrap_err();
        assert!(err.message.contains("base.en-q5"), "{}", err.message);
        assert_eq!(
            err.action,
            Some(UserAction::RedownloadModel {
                model_id: "base.en-q5".into()
            })
        );
    }
}
