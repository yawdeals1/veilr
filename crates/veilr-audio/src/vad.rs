//! Voice activity detection and utterance segmentation per channel (VAD-001 to VAD-003).
//!
//! A [`Segmenter`] turns a channel's 16 kHz frames into the [`SttInput`] stream an STT
//! engine reads: audio plus `UtteranceEnd` markers. There are three modes:
//!
//! - **VAD** (default, VAD-001, VAD-002): only speech is forwarded, with 300 ms pre-roll
//!   and 500 ms post-roll. An utterance ends after 700 ms of silence (300 to 2000 ms,
//!   from settings) or after 15 s of continuous speech, whichever comes first.
//! - **Fixed windows** (VAD-003): when VAD is off or the detector can't start, every
//!   sample is forwarded and an utterance ends every 5 s. Each window after the first
//!   starts with the last 0.5 s of the previous one, so words on a boundary are heard
//!   twice rather than cut.
//! - **Passthrough**: every sample, no markers. For streaming cloud engines that do
//!   their own endpointing.
//!
//! The detector is Silero v5 through `silero-vad-crs` (see `docs/decisions/vad.md`). It
//! holds a raw C pointer and is not `Send`, so a [`Segmenter`] is built from a
//! [`SegmenterSpec`] on the thread that will use it.

use std::collections::VecDeque;

use veilr_contract::{AudioFrame, SttInput, STT_SAMPLE_RATE_HZ};

const SAMPLES_PER_MS: u64 = STT_SAMPLE_RATE_HZ as u64 / 1000;

/// A gap this long between frames (pause, device switch) closes the open utterance.
const GAP_RESET_MS: u64 = 200;

/// Lowest and highest silence setting accepted (VAD-002).
pub const SILENCE_MS_RANGE: std::ops::RangeInclusive<u32> = 300..=2000;

/// Scores audio frames for speech.
pub trait SpeechDetector {
    /// Samples per frame the detector expects (16 kHz mono).
    fn frame_samples(&self) -> usize;
    /// Speech probability for one frame of exactly [`Self::frame_samples`] samples.
    fn probability(&mut self, frame: &[f32]) -> f32;
    /// Forgets all state, as for a new stream.
    fn reset(&mut self);
}

/// Silero v5 (C port, weights embedded). 32 ms frames.
pub struct SileroDetector {
    vad: silero_vad_crs::SileroVad,
}

impl SileroDetector {
    /// Loads the embedded model.
    pub fn new() -> Result<Self, VadError> {
        silero_vad_crs::SileroVad::new()
            .map(|vad| Self { vad })
            .map_err(|e| VadError(e.to_string()))
    }
}

impl SpeechDetector for SileroDetector {
    fn frame_samples(&self) -> usize {
        silero_vad_crs::DEFAULT_CHUNK_SAMPLES
    }

    fn probability(&mut self, frame: &[f32]) -> f32 {
        // A failed frame counts as silence; the next one is scored normally.
        self.vad.forward_chunk(frame).unwrap_or(0.0)
    }

    fn reset(&mut self) {
        self.vad.reset();
    }
}

/// The detector could not be created.
#[derive(Debug, thiserror::Error)]
#[error("voice activity detector unavailable: {0}")]
pub struct VadError(String);

/// VAD timing (VAD-001, VAD-002).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VadConfig {
    /// Audio kept from before speech starts.
    pub pre_roll_ms: u32,
    /// Silence forwarded after speech stops.
    pub post_roll_ms: u32,
    /// Silence that ends an utterance.
    pub silence_ms: u32,
    /// Longest utterance before it is cut.
    pub max_utterance_ms: u32,
    /// Probability that starts speech.
    pub start_threshold: f32,
    /// Probability below which speech counts as stopped (hysteresis).
    pub end_threshold: f32,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            pre_roll_ms: 300,
            post_roll_ms: 500,
            silence_ms: 700,
            max_utterance_ms: 15_000,
            start_threshold: 0.5,
            end_threshold: 0.35,
        }
    }
}

impl VadConfig {
    /// Defaults with the user's silence setting, clamped to 300..=2000 ms.
    pub fn with_silence_ms(silence_ms: u32) -> Self {
        Self {
            silence_ms: silence_ms.clamp(*SILENCE_MS_RANGE.start(), *SILENCE_MS_RANGE.end()),
            ..Self::default()
        }
    }
}

/// Fixed-window timing (VAD-003).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FixedWindowConfig {
    /// Window length.
    pub window_ms: u32,
    /// Audio repeated at the start of the next window.
    pub overlap_ms: u32,
}

impl Default for FixedWindowConfig {
    fn default() -> Self {
        Self {
            window_ms: 5_000,
            overlap_ms: 500,
        }
    }
}

/// How to build a [`Segmenter`]. `Send`, so it can be handed to the thread that builds
/// the segmenter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SegmenterSpec {
    /// Silero VAD; falls back to fixed windows if the detector can't start.
    Vad(VadConfig),
    /// Fixed windows with overlap.
    Fixed(FixedWindowConfig),
    /// Everything, no markers.
    Passthrough,
}

impl SegmenterSpec {
    /// Builds the segmenter on the current thread.
    pub fn build(self) -> Segmenter {
        match self {
            SegmenterSpec::Vad(cfg) => match SileroDetector::new() {
                Ok(d) => Segmenter::vad(cfg, Box::new(d)),
                Err(e) => {
                    tracing::warn!(error = %e, "VAD unavailable; using fixed 5 s windows (VAD-003)");
                    Segmenter::fixed(FixedWindowConfig::default())
                }
            },
            SegmenterSpec::Fixed(cfg) => Segmenter::fixed(cfg),
            SegmenterSpec::Passthrough => Segmenter::passthrough(),
        }
    }
}

/// Turns one channel's frames into STT input. See the module docs.
pub struct Segmenter {
    mode: Mode,
    /// Where the next frame is expected to start, to spot gaps.
    next_t_ms: Option<u64>,
}

enum Mode {
    Vad(Box<VadState>),
    Fixed(FixedState),
    Passthrough,
}

impl Segmenter {
    /// VAD mode with a given detector.
    pub fn vad(cfg: VadConfig, detector: Box<dyn SpeechDetector>) -> Self {
        Self::with_mode(Mode::Vad(Box::new(VadState::new(cfg, detector))))
    }

    /// Fixed-window mode.
    pub fn fixed(cfg: FixedWindowConfig) -> Self {
        Self::with_mode(Mode::Fixed(FixedState::new(cfg)))
    }

    /// Passthrough mode.
    pub fn passthrough() -> Self {
        Self::with_mode(Mode::Passthrough)
    }

    fn with_mode(mode: Mode) -> Self {
        Self {
            mode,
            next_t_ms: None,
        }
    }

    /// Whether this segmenter runs a speech detector.
    pub fn uses_vad(&self) -> bool {
        matches!(self.mode, Mode::Vad(_))
    }

    /// Feeds one frame; appends what the engine should get to `out`.
    pub fn push(&mut self, frame: AudioFrame, out: &mut Vec<SttInput>) {
        if frame.samples.is_empty() {
            return;
        }
        if let Some(next) = self.next_t_ms {
            if frame.t_ms > next + GAP_RESET_MS || frame.t_ms + GAP_RESET_MS < next {
                self.finish(out);
            }
        }
        self.next_t_ms = Some(frame.t_ms + samples_to_ms(frame.samples.len()));
        match &mut self.mode {
            Mode::Vad(s) => s.push(frame, out),
            Mode::Fixed(s) => s.push(frame, out),
            Mode::Passthrough => out.push(SttInput::Frame(frame)),
        }
    }

    /// Closes any open utterance (stream end, long pause). The next frame starts fresh.
    pub fn finish(&mut self, out: &mut Vec<SttInput>) {
        self.next_t_ms = None;
        match &mut self.mode {
            Mode::Vad(s) => s.finish(out),
            Mode::Fixed(s) => s.finish(out),
            Mode::Passthrough => {}
        }
    }

    /// True while an utterance is open (audio has been forwarded since the last marker).
    pub fn in_utterance(&self) -> bool {
        match &self.mode {
            Mode::Vad(s) => s.utterance.is_some(),
            Mode::Fixed(s) => s.window_new_samples > 0,
            Mode::Passthrough => false,
        }
    }
}

fn ms_to_samples(ms: u32) -> usize {
    (u64::from(ms) * SAMPLES_PER_MS) as usize
}

fn samples_to_ms(n: usize) -> u64 {
    n as u64 / SAMPLES_PER_MS
}

/// Collects contiguous forwarded samples into one frame per push.
#[derive(Default)]
struct Outbox {
    samples: Vec<f32>,
    t_ms: u64,
}

impl Outbox {
    fn add(&mut self, t_ms: u64, samples: &[f32]) {
        if self.samples.is_empty() {
            self.t_ms = t_ms;
        }
        self.samples.extend_from_slice(samples);
    }

    fn flush(&mut self, out: &mut Vec<SttInput>) {
        if !self.samples.is_empty() {
            out.push(SttInput::Frame(AudioFrame {
                samples: std::mem::take(&mut self.samples),
                t_ms: self.t_ms,
            }));
        }
    }
}

struct VadState {
    cfg: VadConfig,
    detector: Box<dyn SpeechDetector>,
    frame_len: usize,
    /// Samples not yet making a whole detector frame, and the time of the first one.
    pending: Vec<f32>,
    pending_t_ms: u64,
    /// Recent non-forwarded frames, for pre-roll: (start ms, samples).
    pre_roll: VecDeque<(u64, Vec<f32>)>,
    utterance: Option<Utterance>,
    outbox: Outbox,
}

struct Utterance {
    /// Start of the first forwarded sample.
    start_ms: u64,
    /// End of the last forwarded sample.
    end_ms: u64,
    /// Silence since speech last scored as speech.
    silence_ms: u64,
    /// Silent frames past the post-roll, held back in case speech resumes.
    held: Vec<(u64, Vec<f32>)>,
}

impl VadState {
    fn new(cfg: VadConfig, detector: Box<dyn SpeechDetector>) -> Self {
        let frame_len = detector.frame_samples().max(1);
        Self {
            cfg,
            detector,
            frame_len,
            pending: Vec::with_capacity(frame_len),
            pending_t_ms: 0,
            pre_roll: VecDeque::new(),
            utterance: None,
            outbox: Outbox::default(),
        }
    }

    fn frame_ms(&self) -> u64 {
        samples_to_ms(self.frame_len)
    }

    fn push(&mut self, frame: AudioFrame, out: &mut Vec<SttInput>) {
        let mut t = frame.t_ms;
        let mut rest = &frame.samples[..];
        if self.pending.is_empty() {
            self.pending_t_ms = t;
        }
        while !rest.is_empty() {
            let need = self.frame_len - self.pending.len();
            let take = need.min(rest.len());
            self.pending.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
            t += samples_to_ms(take);
            if self.pending.len() == self.frame_len {
                let chunk =
                    std::mem::replace(&mut self.pending, Vec::with_capacity(self.frame_len));
                let chunk_t = self.pending_t_ms;
                self.pending_t_ms = t;
                self.on_frame(chunk_t, chunk, out);
            }
        }
        self.outbox.flush(out);
    }

    fn on_frame(&mut self, t_ms: u64, chunk: Vec<f32>, out: &mut Vec<SttInput>) {
        let p = self.detector.probability(&chunk);
        let frame_ms = self.frame_ms();
        match self.utterance.as_mut() {
            None => {
                if p >= self.cfg.start_threshold {
                    let start_ms = self.pre_roll.front().map_or(t_ms, |(t, _)| *t);
                    for (pt, s) in self.pre_roll.drain(..) {
                        self.outbox.add(pt, &s);
                    }
                    self.outbox.add(t_ms, &chunk);
                    self.utterance = Some(Utterance {
                        start_ms,
                        end_ms: t_ms + frame_ms,
                        silence_ms: 0,
                        held: Vec::new(),
                    });
                } else {
                    self.keep_pre_roll(t_ms, chunk);
                }
            }
            Some(u) => {
                if p >= self.cfg.end_threshold {
                    // Speech resumed (or continues): the held silence goes too, so the
                    // audio stays contiguous.
                    for (ht, s) in u.held.drain(..) {
                        self.outbox.add(ht, &s);
                    }
                    self.outbox.add(t_ms, &chunk);
                    u.end_ms = t_ms + frame_ms;
                    u.silence_ms = 0;
                } else {
                    u.silence_ms += frame_ms;
                    if u.silence_ms <= u64::from(self.cfg.post_roll_ms) {
                        self.outbox.add(t_ms, &chunk);
                        u.end_ms = t_ms + frame_ms;
                    } else {
                        u.held.push((t_ms, chunk));
                    }
                    if u.silence_ms >= u64::from(self.cfg.silence_ms) {
                        self.end_utterance(out);
                        return;
                    }
                }
                if let Some(u) = self.utterance.as_mut() {
                    if u.end_ms.saturating_sub(u.start_ms) >= u64::from(self.cfg.max_utterance_ms) {
                        // VAD-002: cut a long monologue; the next frame opens a new one.
                        let end = u.end_ms;
                        self.outbox.flush(out);
                        out.push(SttInput::UtteranceEnd { t_end_ms: end });
                        u.start_ms = end;
                    }
                }
            }
        }
    }

    fn keep_pre_roll(&mut self, t_ms: u64, chunk: Vec<f32>) {
        self.pre_roll.push_back((t_ms, chunk));
        let max = ms_to_samples(self.cfg.pre_roll_ms);
        let mut total: usize = self.pre_roll.iter().map(|(_, s)| s.len()).sum();
        while total > max {
            match self.pre_roll.pop_front() {
                Some((_, s)) => total -= s.len(),
                None => break,
            }
        }
    }

    fn end_utterance(&mut self, out: &mut Vec<SttInput>) {
        if let Some(u) = self.utterance.take() {
            self.outbox.flush(out);
            out.push(SttInput::UtteranceEnd { t_end_ms: u.end_ms });
            // The tail of the held silence is the next utterance's pre-roll.
            self.pre_roll.clear();
            for (t, s) in u.held {
                self.keep_pre_roll(t, s);
            }
        }
    }

    fn finish(&mut self, out: &mut Vec<SttInput>) {
        self.outbox.flush(out);
        self.end_utterance(out);
        self.pending.clear();
        self.pre_roll.clear();
        self.detector.reset();
    }
}

struct FixedState {
    window_samples: usize,
    overlap_samples: usize,
    /// Samples in the current window, including the repeated overlap.
    window_len: usize,
    /// Samples in the current window that weren't repeated from the previous one.
    window_new_samples: usize,
    /// The last `overlap` samples forwarded, and where they end.
    tail: VecDeque<f32>,
    tail_end_ms: u64,
    /// The overlap that opens the next window; sent only once new audio follows it.
    carry: Option<(u64, Vec<f32>)>,
    outbox: Outbox,
}

impl FixedState {
    fn new(cfg: FixedWindowConfig) -> Self {
        let window_samples = ms_to_samples(cfg.window_ms).max(1);
        let overlap_samples = ms_to_samples(cfg.overlap_ms).min(window_samples / 2);
        Self {
            window_samples,
            overlap_samples,
            window_len: 0,
            window_new_samples: 0,
            tail: VecDeque::with_capacity(overlap_samples),
            tail_end_ms: 0,
            carry: None,
            outbox: Outbox::default(),
        }
    }

    fn push(&mut self, frame: AudioFrame, out: &mut Vec<SttInput>) {
        let mut t = frame.t_ms;
        let mut rest = &frame.samples[..];
        while !rest.is_empty() {
            if let Some((ct, c)) = self.carry.take() {
                self.outbox.add(ct, &c);
            }
            let room = self.window_samples - self.window_len;
            let take = room.min(rest.len());
            let part = &rest[..take];
            self.outbox.add(t, part);
            self.remember_tail(part);
            rest = &rest[take..];
            t += samples_to_ms(take);
            self.tail_end_ms = t;
            self.window_len += take;
            self.window_new_samples += take;
            if self.window_len == self.window_samples {
                self.outbox.flush(out);
                out.push(SttInput::UtteranceEnd { t_end_ms: t });
                self.start_overlapped_window();
            }
        }
        self.outbox.flush(out);
    }

    fn remember_tail(&mut self, part: &[f32]) {
        if self.overlap_samples == 0 {
            return;
        }
        for &s in part.iter().rev().take(self.overlap_samples).rev() {
            if self.tail.len() == self.overlap_samples {
                self.tail.pop_front();
            }
            self.tail.push_back(s);
        }
    }

    fn start_overlapped_window(&mut self) {
        let tail: Vec<f32> = self.tail.iter().copied().collect();
        let start = self.tail_end_ms.saturating_sub(samples_to_ms(tail.len()));
        self.window_len = tail.len();
        self.window_new_samples = 0;
        self.carry = (!tail.is_empty()).then_some((start, tail));
    }

    fn finish(&mut self, out: &mut Vec<SttInput>) {
        self.outbox.flush(out);
        if self.window_new_samples > 0 {
            out.push(SttInput::UtteranceEnd {
                t_end_ms: self.tail_end_ms,
            });
        }
        // An overlap with nothing new after it isn't worth transcribing again.
        self.carry = None;
        self.window_len = 0;
        self.window_new_samples = 0;
        self.tail.clear();
    }
}

#[cfg(test)]
mod tests;
