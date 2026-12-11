//! The audio-to-transcript pipeline (A3-05, STT-007, STT-008, STT-009, TRN-003).
//!
//! Per channel, while a session runs:
//!
//! ```text
//! audio worker ─FrameSink─▶ lane thread ──────────▶ driver task ──────▶ SttEngine stream
//!   16 kHz frames            Segmenter (VAD /       restart with          (whisper or cloud)
//!                            fixed windows)         backoff on errors          │
//!                                                        ◀── Partial/Final ─────┘
//!                                                        ├─▶ transcript://segment
//!                                                        └─▶ TranscriptSink
//! ```
//!
//! - The lane is a plain thread because the Silero detector isn't `Send`. It also
//!   closes an open utterance when no audio arrives for a while (pause, device loss).
//! - The driver owns the engine stream. Partials and finals become
//!   `transcript://segment` events and `TranscriptSink` pushes; partials share a segment
//!   id until their final arrives (STT-008). Timestamps are ms since the session started
//!   (STT-007).
//! - Engine errors go to `stt://status`. Network, server, timeout and rate-limit errors
//!   are retried after 1, 2, 4, 8, 16, then 30 s (STT-009); a cloud engine's error
//!   offers a one-click switch to local STT. Other errors stop that channel's
//!   transcription and say why.
//! - Nothing in the audio path waits on the engine: a full queue drops audio rather
//!   than stall capture.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use veilr_audio::{FixedWindowConfig, FrameSink, SegmenterSpec, VadConfig};
use veilr_contract::{
    AudioFrame, Channel, CoreEvent, ErrorCode, EventSink, Segment, SegmentId, SessionId, SttConfig,
    SttEngine, SttEngineId, SttEvent, SttInput, SttSettings, SttStatus, SttStatusEvent,
    TranscriptEvent, TranscriptSegmentEvent, TranscriptSink, UserAction, UserError,
};

use super::registry::SttRegistry;

/// Frames buffered between an audio worker and its lane (about 6 s of 100 ms frames).
const LANE_QUEUE: usize = 64;
/// Segmenter output buffered for the driver.
const SEGMENT_QUEUE: usize = 128;
/// How long a stopping driver waits for the engine's last final.
const FLUSH_TIMEOUT: Duration = Duration::from_secs(20);

/// Retry waits for a failing engine (STT-009).
pub const BACKOFF: [Duration; 6] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
    Duration::from_secs(30),
];

/// Owns the per-channel lanes and drivers of the running session. It is the audio
/// engine's [`FrameSink`].
pub struct Pipeline {
    registry: Arc<SttRegistry>,
    events: Arc<dyn EventSink>,
    transcript: Arc<dyn TranscriptSink>,
    backoff: Vec<Duration>,
    run: Mutex<Option<Run>>,
    dropped: AtomicU64,
}

struct Run {
    lanes: [Option<std_mpsc::SyncSender<AudioFrame>>; 2],
    cancel: CancellationToken,
}

/// What a session's transcription needs to start.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionStt {
    /// Session the segments belong to.
    pub session_id: SessionId,
    /// Audio-engine time (`AudioEngine::now_ms`) at which the session started.
    pub t0_ms: u64,
    /// Transcription settings.
    pub settings: SttSettings,
    /// Channels to transcribe.
    pub channels: Vec<Channel>,
}

fn slot(channel: Channel) -> usize {
    match channel {
        Channel::You => 0,
        Channel::Them => 1,
    }
}

impl Pipeline {
    /// An idle pipeline.
    pub fn new(
        registry: Arc<SttRegistry>,
        events: Arc<dyn EventSink>,
        transcript: Arc<dyn TranscriptSink>,
    ) -> Self {
        Self {
            registry,
            events,
            transcript,
            backoff: BACKOFF.to_vec(),
            run: Mutex::new(None),
            dropped: AtomicU64::new(0),
        }
    }

    /// Overrides the retry waits (tests).
    pub fn with_backoff(mut self, backoff: Vec<Duration>) -> Self {
        self.backoff = backoff;
        self
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Run>> {
        self.run.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Whether a session's transcription is running.
    pub fn is_running(&self) -> bool {
        self.lock().is_some()
    }

    /// Starts transcription for a session, replacing any running one. Must be called
    /// inside a Tokio runtime.
    pub fn start(&self, s: SessionStt) {
        self.stop();
        let engine_id = s.settings.engine;
        let engine = self.registry.get(engine_id);
        let spec = segmenter_spec(&s.settings);
        let cfg = stt_config(&s.settings);
        let cancel = CancellationToken::new();
        let mut lanes: [Option<std_mpsc::SyncSender<AudioFrame>>; 2] = [None, None];

        for &channel in &s.channels {
            let Some(engine) = engine.clone() else {
                self.status(
                    engine_id,
                    Some(channel),
                    SttStatus::Failed,
                    Some("This transcription engine isn't available."),
                );
                self.events.emit(CoreEvent::UserError(UserError::new(
                    ErrorCode::NotConfigured,
                    "The selected transcription engine isn't available. Pick another one in Settings → Transcription.",
                )));
                continue;
            };
            let (frame_tx, frame_rx) = std_mpsc::sync_channel(LANE_QUEUE);
            let (seg_tx, seg_rx) = mpsc::channel(SEGMENT_QUEUE);
            let idle =
                Duration::from_millis(u64::from(s.settings.vad_silence_ms.clamp(300, 2_000)) + 300);
            if let Err(e) = spawn_lane(channel, spec, s.t0_ms, idle, frame_rx, seg_tx) {
                tracing::warn!(?channel, error = %e, "could not start the transcription lane");
                continue;
            }
            let driver = Driver {
                channel,
                engine_id,
                engine,
                cfg: cfg.clone(),
                session_id: s.session_id,
                events: self.events.clone(),
                transcript: self.transcript.clone(),
                backoff: self.backoff.clone(),
                cancel: cancel.clone(),
                current: None,
            };
            tokio::spawn(driver.run(seg_rx));
            lanes[slot(channel)] = Some(frame_tx);
        }
        tracing::info!(engine = ?engine_id, vad = s.settings.vad_enabled, "transcription started");
        *self.lock() = Some(Run { lanes, cancel });
    }

    /// Stops the running session's transcription. Lanes close their open utterance and
    /// drivers wait (up to 20 s) for the last final before they report `Stopped`.
    pub fn stop(&self) {
        if let Some(run) = self.lock().take() {
            drop(run.lanes);
            // Only cuts short a retry wait; a stream that is flushing finishes first.
            run.cancel.cancel();
            tracing::info!("transcription stopping");
        }
    }

    fn status(
        &self,
        engine: SttEngineId,
        channel: Option<Channel>,
        status: SttStatus,
        message: Option<&str>,
    ) {
        emit_status(&*self.events, engine, channel, status, message);
    }
}

impl FrameSink for Pipeline {
    fn push(&self, channel: Channel, frame: AudioFrame) {
        let guard = self.lock();
        let Some(tx) = guard.as_ref().and_then(|r| r.lanes[slot(channel)].as_ref()) else {
            return;
        };
        if let Err(std_mpsc::TrySendError::Full(_)) = tx.try_send(frame) {
            let n = self.dropped.fetch_add(1, Ordering::Relaxed) + 1;
            if n == 1 || n % 100 == 0 {
                tracing::warn!(
                    ?channel,
                    dropped = n,
                    "transcription is behind; audio frames were dropped"
                );
            }
        }
    }
}

/// VAD when enabled; otherwise fixed windows, except for streaming engines that do
/// their own endpointing (VAD-003).
pub fn segmenter_spec(s: &SttSettings) -> SegmenterSpec {
    if s.vad_enabled {
        SegmenterSpec::Vad(VadConfig::with_silence_ms(s.vad_silence_ms))
    } else if s.engine == SttEngineId::Deepgram {
        SegmenterSpec::Passthrough
    } else {
        SegmenterSpec::Fixed(FixedWindowConfig::default())
    }
}

/// Engine config from settings: the local model for whisper, the cloud override
/// otherwise.
pub fn stt_config(s: &SttSettings) -> SttConfig {
    SttConfig {
        language: s.language.clone(),
        model: match s.engine {
            SttEngineId::WhisperLocal => Some(s.local_model.clone()),
            _ => s.cloud_model.clone(),
        },
        threads: s.threads,
        vocabulary: s.vocabulary(),
    }
}

fn emit_status(
    events: &dyn EventSink,
    engine: SttEngineId,
    channel: Option<Channel>,
    status: SttStatus,
    message: Option<&str>,
) {
    events.emit(CoreEvent::SttStatus(SttStatusEvent {
        engine,
        channel,
        status,
        message: message.map(str::to_owned),
    }));
}

fn spawn_lane(
    channel: Channel,
    spec: SegmenterSpec,
    t0_ms: u64,
    idle: Duration,
    frames: std_mpsc::Receiver<AudioFrame>,
    out_tx: mpsc::Sender<SttInput>,
) -> std::io::Result<()> {
    let name = match channel {
        Channel::You => "veilr-stt-lane-mic",
        Channel::Them => "veilr-stt-lane-system",
    };
    thread::Builder::new().name(name.into()).spawn(move || {
        let mut seg = spec.build();
        let mut out = Vec::new();
        loop {
            let open = match frames.recv_timeout(idle) {
                Ok(mut f) => {
                    f.t_ms = f.t_ms.saturating_sub(t0_ms);
                    seg.push(f, &mut out);
                    true
                }
                Err(std_mpsc::RecvTimeoutError::Timeout) => {
                    // Paused or no device: don't leave an utterance hanging.
                    if seg.in_utterance() {
                        seg.finish(&mut out);
                    }
                    true
                }
                Err(std_mpsc::RecvTimeoutError::Disconnected) => {
                    seg.finish(&mut out);
                    false
                }
            };
            for input in out.drain(..) {
                if out_tx.blocking_send(input).is_err() {
                    return;
                }
            }
            if !open {
                return;
            }
        }
    })?;
    Ok(())
}

/// Runs one channel's engine stream for the session.
struct Driver {
    channel: Channel,
    engine_id: SttEngineId,
    engine: Arc<dyn SttEngine>,
    cfg: SttConfig,
    session_id: SessionId,
    events: Arc<dyn EventSink>,
    transcript: Arc<dyn TranscriptSink>,
    backoff: Vec<Duration>,
    cancel: CancellationToken,
    /// Segment id shared by the partials of the utterance in progress.
    current: Option<SegmentId>,
}

/// How one stream attempt ended.
enum Outcome {
    /// The session ended and the engine flushed.
    Done,
    /// Retry after a wait.
    Retry(UserError),
    /// Give up on this channel.
    Fatal(UserError),
}

impl Driver {
    async fn run(mut self, mut input: mpsc::Receiver<SttInput>) {
        let mut failures = 0usize;
        loop {
            self.status(SttStatus::Starting, None);
            let outcome = match self.engine.start(self.channel, self.cfg.clone()).await {
                Ok(stream) => {
                    self.status(SttStatus::Running, None);
                    self.pump(stream, &mut input, &mut failures).await
                }
                Err(e) => classify(e),
            };
            match outcome {
                Outcome::Done => {
                    self.status(SttStatus::Stopped, None);
                    return;
                }
                Outcome::Fatal(e) => {
                    tracing::warn!(channel = ?self.channel, engine = ?self.engine_id, error = %e.message, "transcription stopped after an error");
                    self.status(SttStatus::Failed, Some(&e.message));
                    self.events
                        .emit(CoreEvent::UserError(self.with_fallback(e)));
                    // Keep draining so the lane never blocks, until the session ends.
                    while input.recv().await.is_some() {}
                    return;
                }
                Outcome::Retry(e) => {
                    let wait = self
                        .backoff
                        .get(failures)
                        .or(self.backoff.last())
                        .copied()
                        .unwrap_or_default();
                    tracing::info!(channel = ?self.channel, engine = ?self.engine_id, error = %e.message, wait_s = wait.as_secs(), "transcription failed; retrying");
                    self.status(SttStatus::Retrying, Some(&e.message));
                    if failures == 0 {
                        self.events
                            .emit(CoreEvent::UserError(self.with_fallback(e)));
                    }
                    failures += 1;
                    if !self.wait_draining(wait, &mut input).await {
                        self.status(SttStatus::Stopped, None);
                        return;
                    }
                }
            }
        }
    }

    /// Feeds the stream and forwards its events until it ends.
    async fn pump(
        &mut self,
        stream: veilr_contract::SttStream,
        input: &mut mpsc::Receiver<SttInput>,
        failures: &mut usize,
    ) -> Outcome {
        let veilr_contract::SttStream {
            audio_tx,
            mut events_rx,
        } = stream;
        let mut audio_tx = Some(audio_tx);
        let mut dropped = 0u64;
        let flush_deadline = tokio::time::sleep(Duration::MAX);
        tokio::pin!(flush_deadline);
        loop {
            tokio::select! {
                i = input.recv(), if audio_tx.is_some() => match i {
                    Some(i) => {
                        let tx = audio_tx.as_ref();
                        match tx.map(|t| t.try_send(i)) {
                            Some(Err(mpsc::error::TrySendError::Full(_))) => {
                                dropped += 1;
                                if dropped == 1 || dropped % 100 == 0 {
                                    tracing::warn!(channel = ?self.channel, dropped, "STT engine is behind; audio was dropped");
                                }
                            }
                            Some(Err(mpsc::error::TrySendError::Closed(_))) => {
                                return Outcome::Retry(UserError::internal("Transcription stopped unexpectedly. Reconnecting."));
                            }
                            _ => {}
                        }
                    }
                    None => {
                        // Session over: close the stream and wait for the last final.
                        audio_tx = None;
                        flush_deadline.as_mut().reset(tokio::time::Instant::now() + FLUSH_TIMEOUT);
                    }
                },
                ev = events_rx.recv() => match ev {
                    Some(SttEvent::Error(e)) if e.code == ErrorCode::Internal => {
                        // One utterance failed (whisper keeps the stream going).
                        tracing::warn!(channel = ?self.channel, error = %e.message, "transcription skipped a piece of audio");
                    }
                    Some(SttEvent::Error(e)) => {
                        if audio_tx.is_none() {
                            tracing::warn!(channel = ?self.channel, error = %e.message, "transcription error while stopping");
                            continue;
                        }
                        return classify(e);
                    }
                    Some(ev) => {
                        *failures = 0;
                        self.forward(ev);
                    }
                    None if audio_tx.is_none() => return Outcome::Done,
                    None => return Outcome::Retry(UserError::internal("Transcription stopped unexpectedly. Reconnecting.")),
                },
                _ = &mut flush_deadline => {
                    tracing::warn!(channel = ?self.channel, "the STT engine did not finish in time; stopping");
                    return Outcome::Done;
                }
            }
        }
    }

    /// Waits out a retry delay while discarding input. False if the session ended.
    async fn wait_draining(&self, wait: Duration, input: &mut mpsc::Receiver<SttInput>) -> bool {
        let sleep = tokio::time::sleep(wait);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                _ = &mut sleep => return true,
                _ = self.cancel.cancelled() => return false,
                i = input.recv() => if i.is_none() { return false },
            }
        }
    }

    fn forward(&mut self, ev: SttEvent) {
        match ev {
            SttEvent::Partial {
                channel,
                text,
                t_start_ms,
            } => {
                let id = *self.current.get_or_insert_with(SegmentId::new);
                self.events
                    .emit(CoreEvent::TranscriptSegment(TranscriptSegmentEvent {
                        session_id: self.session_id,
                        segment_id: id,
                        channel,
                        text: text.clone(),
                        is_final: false,
                        t_start_ms,
                        t_end_ms: None,
                        is_echo: false,
                    }));
                self.transcript.push(TranscriptEvent::Partial {
                    channel,
                    text,
                    t_start_ms,
                });
            }
            SttEvent::Final {
                channel,
                text,
                t_start_ms,
                t_end_ms,
            } => {
                let id = self.current.take().unwrap_or_default();
                crate::perf::final_segment(channel, self.engine_id, t_end_ms, text.len());
                let segment = Segment {
                    id,
                    session_id: self.session_id,
                    channel,
                    t_start_ms,
                    t_end_ms,
                    text,
                    engine: self.engine_id,
                    is_echo: false,
                };
                self.events
                    .emit(CoreEvent::TranscriptSegment(TranscriptSegmentEvent {
                        session_id: self.session_id,
                        segment_id: id,
                        channel,
                        text: segment.text.clone(),
                        is_final: true,
                        t_start_ms,
                        t_end_ms: Some(t_end_ms),
                        is_echo: false,
                    }));
                self.transcript.push(TranscriptEvent::Final(segment));
            }
            SttEvent::Error(_) => {}
        }
    }

    /// Cloud engine errors offer the switch to local whisper (STT-009).
    fn with_fallback(&self, e: UserError) -> UserError {
        if self.engine_id != SttEngineId::WhisperLocal && e.action.is_none() {
            e.with_action(UserAction::SwitchToLocalStt)
        } else {
            e
        }
    }

    fn status(&self, status: SttStatus, message: Option<&str>) {
        emit_status(
            &*self.events,
            self.engine_id,
            Some(self.channel),
            status,
            message,
        );
    }
}

/// Network, server, timeout and rate-limit errors are worth retrying (STT-009).
fn classify(e: UserError) -> Outcome {
    match e.code {
        ErrorCode::Network
        | ErrorCode::Server
        | ErrorCode::Timeout
        | ErrorCode::RateLimited
        | ErrorCode::Internal => Outcome::Retry(e),
        _ => Outcome::Fatal(e),
    }
}

#[cfg(test)]
mod tests;
