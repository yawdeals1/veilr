//! The utterance path shared by OpenAI, Groq and Gemini (STT-005, STT-006).
//!
//! Frames are buffered until the VAD sends [`SttInput::UtteranceEnd`] (or 15 s of
//! continuous audio pile up, VAD-002, or the stream ends). Each utterance is encoded
//! as an in-memory WAV and handed to a [`Transcriber`]; the text comes back as
//! [`SttEvent::Final`]. Utterance engines never emit partials.
//!
//! Utterances are transcribed one at a time, in order, on a worker task, so audio input
//! never waits on the network. When a request fails, the error is reported once per
//! failure streak with the "switch to local" action and the request is retried after
//! 1, 2, 4, 8 ... 30 s (STT-009). An utterance is dropped after
//! [`UtteranceOptions::max_attempts`] tries so a long outage doesn't build an
//! ever-growing queue; the backoff carries over to the next utterance.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::mpsc;
use veilr_contract::{
    Channel, ErrorCode, SttConfig, SttEngine, SttEngineId, SttEvent, SttInput, SttStream, UserError,
};

use crate::audio::{samples_to_ms, wav_16k_mono, SAMPLES_PER_MS};
use crate::{Backoff, SttError};

/// Turns one utterance into text.
#[async_trait]
pub trait Transcriber: Send + Sync + 'static {
    /// Engine id.
    fn engine_id(&self) -> SttEngineId;
    /// Display name for error messages.
    fn name(&self) -> &'static str;
    /// Checks the settings (model id, language) before a stream starts.
    fn check(&self, cfg: &SttConfig) -> Result<(), SttError>;
    /// Transcribes a 16 kHz mono 16-bit WAV. Returns the text (may be empty for silence).
    async fn transcribe(&self, wav: Vec<u8>, cfg: &SttConfig) -> Result<String, SttError>;
}

/// Tuning for [`UtteranceEngine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UtteranceOptions {
    /// Cut an utterance after this much audio even without a VAD marker (VAD-002).
    pub max_utterance: Duration,
    /// Utterances shorter than this are skipped (clicks, VAD blips).
    pub min_utterance: Duration,
    /// Tries per utterance before it is dropped.
    pub max_attempts: u32,
    /// Utterances waiting for the network before new ones are dropped.
    pub max_queue: usize,
}

impl Default for UtteranceOptions {
    fn default() -> Self {
        Self {
            max_utterance: Duration::from_secs(15),
            min_utterance: Duration::from_millis(150),
            max_attempts: 5,
            max_queue: 32,
        }
    }
}

/// An [`SttEngine`] over a [`Transcriber`].
pub struct UtteranceEngine<T> {
    inner: Arc<T>,
    opts: UtteranceOptions,
}

impl<T> std::fmt::Debug for UtteranceEngine<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UtteranceEngine")
            .field("opts", &self.opts)
            .finish_non_exhaustive()
    }
}

impl<T: Transcriber> UtteranceEngine<T> {
    /// Wraps a transcriber with default options.
    pub fn new(inner: T) -> Self {
        Self::with_options(inner, UtteranceOptions::default())
    }

    /// Wraps a transcriber with custom options.
    pub fn with_options(inner: T, opts: UtteranceOptions) -> Self {
        Self {
            inner: Arc::new(inner),
            opts,
        }
    }
}

/// One utterance waiting to be transcribed.
struct Job {
    samples: Vec<f32>,
    t_start_ms: u64,
    t_end_ms: u64,
}

#[async_trait]
impl<T: Transcriber> SttEngine for UtteranceEngine<T> {
    fn id(&self) -> SttEngineId {
        self.inner.engine_id()
    }

    async fn start(&self, channel: Channel, cfg: SttConfig) -> Result<SttStream, UserError> {
        self.inner
            .check(&cfg)
            .map_err(|e| e.to_user_error(self.inner.name(), None))?;
        let (audio_tx, audio_rx) = mpsc::channel(256);
        let (events_tx, events_rx) = mpsc::channel(64);
        let (jobs_tx, jobs_rx) = mpsc::channel(self.opts.max_queue.max(1));
        tokio::spawn(collect(audio_rx, jobs_tx, self.opts));
        tokio::spawn(work(
            Arc::clone(&self.inner),
            channel,
            cfg,
            jobs_rx,
            events_tx,
            self.opts,
        ));
        Ok(SttStream {
            audio_tx,
            events_rx,
        })
    }
}

/// Cuts the input into utterances.
async fn collect(
    mut audio_rx: mpsc::Receiver<SttInput>,
    jobs_tx: mpsc::Sender<Job>,
    opts: UtteranceOptions,
) {
    let max_samples = (opts.max_utterance.as_millis() as u64 * SAMPLES_PER_MS) as usize;
    let min_samples = (opts.min_utterance.as_millis() as u64 * SAMPLES_PER_MS) as usize;
    let mut buf: Vec<f32> = Vec::new();
    let mut t_start_ms = 0u64;

    let cut = |buf: &mut Vec<f32>, t_start_ms: u64, t_end_ms: Option<u64>| {
        if buf.len() < min_samples.max(1) {
            buf.clear();
            return;
        }
        let audio_end = t_start_ms + samples_to_ms(buf.len());
        let t_end_ms = t_end_ms.filter(|&t| t > t_start_ms).unwrap_or(audio_end);
        let job = Job {
            samples: std::mem::take(buf),
            t_start_ms,
            t_end_ms,
        };
        if jobs_tx.try_send(job).is_err() {
            tracing::warn!("cloud STT is behind; dropped one utterance");
        }
    };

    while let Some(input) = audio_rx.recv().await {
        match input {
            SttInput::Frame(f) => {
                if buf.is_empty() {
                    t_start_ms = f.t_ms;
                }
                buf.extend_from_slice(&f.samples);
                if buf.len() >= max_samples {
                    cut(&mut buf, t_start_ms, None);
                }
            }
            SttInput::UtteranceEnd { t_end_ms } => cut(&mut buf, t_start_ms, Some(t_end_ms)),
        }
    }
    cut(&mut buf, t_start_ms, None);
}

/// Transcribes utterances in order, with backoff on failure.
async fn work<T: Transcriber>(
    inner: Arc<T>,
    channel: Channel,
    cfg: SttConfig,
    mut jobs_rx: mpsc::Receiver<Job>,
    events_tx: mpsc::Sender<SttEvent>,
    opts: UtteranceOptions,
) {
    let mut backoff = Backoff::new();
    let mut reported: Option<ErrorCode> = None;
    let mut wait: Option<Duration> = None;

    while let Some(job) = jobs_rx.recv().await {
        let wav = wav_16k_mono(&job.samples);
        drop(job.samples);
        let mut attempts = 0u32;
        loop {
            if let Some(d) = wait.take() {
                tokio::select! {
                    () = tokio::time::sleep(d) => {}
                    () = events_tx.closed() => return,
                }
            }
            attempts += 1;
            let result = tokio::select! {
                r = inner.transcribe(wav.clone(), &cfg) => r,
                () = events_tx.closed() => return,
            };
            match result {
                Ok(text) => {
                    backoff.reset();
                    reported = None;
                    let text = text.trim();
                    if !text.is_empty() {
                        let ev = SttEvent::Final {
                            channel,
                            text: text.to_owned(),
                            t_start_ms: job.t_start_ms,
                            t_end_ms: job.t_end_ms,
                        };
                        if events_tx.send(ev).await.is_err() {
                            return;
                        }
                    }
                    break;
                }
                Err(e) => {
                    let delay = backoff.next_delay();
                    tracing::warn!(
                        engine = inner.name(),
                        error = %e,
                        retry_in_s = delay.as_secs(),
                        "cloud transcription failed"
                    );
                    if reported != Some(e.code()) {
                        reported = Some(e.code());
                        let ev = SttEvent::Error(e.to_user_error(inner.name(), Some(delay)));
                        if events_tx.send(ev).await.is_err() {
                            return;
                        }
                    }
                    wait = Some(delay);
                    if attempts >= opts.max_attempts {
                        tracing::warn!(
                            engine = inner.name(),
                            "dropped one utterance after retries"
                        );
                        break;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Mutex;
    use tokio::time::Instant;
    use veilr_contract::AudioFrame;

    /// Fails the first `fail` calls with a network error, then returns "hello N".
    struct Flaky {
        fail: u32,
        calls: AtomicU32,
        at: Mutex<Vec<Instant>>,
        sizes: Mutex<Vec<usize>>,
    }

    impl Flaky {
        fn new(fail: u32) -> Self {
            Self {
                fail,
                calls: AtomicU32::new(0),
                at: Mutex::new(Vec::new()),
                sizes: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl Transcriber for Arc<Flaky> {
        fn engine_id(&self) -> SttEngineId {
            SttEngineId::OpenAi
        }
        fn name(&self) -> &'static str {
            "Test"
        }
        fn check(&self, _cfg: &SttConfig) -> Result<(), SttError> {
            Ok(())
        }
        async fn transcribe(&self, wav: Vec<u8>, _cfg: &SttConfig) -> Result<String, SttError> {
            self.at.lock().unwrap().push(Instant::now());
            self.sizes.lock().unwrap().push(wav.len());
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            if n < self.fail {
                Err(SttError::Network("down".into()))
            } else {
                Ok(format!("hello {n}"))
            }
        }
    }

    fn frame(t_ms: u64, ms: u64) -> SttInput {
        SttInput::Frame(AudioFrame {
            samples: vec![0.1; (ms * SAMPLES_PER_MS) as usize],
            t_ms,
        })
    }

    #[tokio::test(start_paused = true)]
    async fn long_speech_is_cut_and_blips_skipped() {
        let flaky = Arc::new(Flaky::new(0));
        let engine = UtteranceEngine::new(Arc::clone(&flaky));
        let mut s = engine
            .start(Channel::You, SttConfig::default())
            .await
            .unwrap();
        // A 50 ms blip, then 16 s without a VAD marker.
        s.audio_tx.send(frame(0, 50)).await.unwrap();
        s.audio_tx
            .send(SttInput::UtteranceEnd { t_end_ms: 50 })
            .await
            .unwrap();
        for i in 0..160 {
            s.audio_tx.send(frame(1000 + i * 100, 100)).await.unwrap();
        }
        drop(s.audio_tx);
        let mut finals = Vec::new();
        while let Some(ev) = s.events_rx.recv().await {
            if let SttEvent::Final {
                t_start_ms,
                t_end_ms,
                ..
            } = ev
            {
                finals.push((t_start_ms, t_end_ms));
            }
        }
        assert_eq!(finals, [(1000, 16_000), (16_000, 17_000)]);
    }
}
