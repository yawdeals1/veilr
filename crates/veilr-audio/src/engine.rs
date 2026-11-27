//! The two-channel capture engine: device selection, per-channel enable, pause, device
//! recovery, the worker that turns ring contents into 16 kHz frames, and the 10 Hz level
//! emitter (AUD-003, AUD-005, AUD-006, AUD-007, AUD-008, REL-002, F-AU-07, F-AU-08).
//!
//! Capture runs only while the engine is *active* (the shell activates it for a
//! session). Each enabled channel gets a capture stream from the [`AudioBackend`] and a
//! worker thread. [`AudioEngine::configure`] and [`AudioEngine::set_active`] reconcile the
//! running streams with the wanted state: a channel whose device or enable flag changed
//! is stopped and reopened; untouched channels keep running.
//!
//! A supervisor thread checks every [`SUPERVISE_INTERVAL`] (AUD-005, REL-002):
//! - a stream that ended on its own (device unplugged, driver error) is reopened; if that
//!   fails the channel shows `Disconnected` and is retried on every check until a device
//!   is back;
//! - a channel that follows the Windows default is reopened when the default changes
//!   (headphones plugged in).
//!
//! Pausing (AUD-007) keeps the streams open and the workers draining their rings, so
//! resuming is instant and timestamps stay on the wall clock, but no frame reaches the
//! [`FrameSink`] and the meters read zero. The state event goes out at once.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use veilr_contract::{
    AudioDevices, AudioFrame, AudioLevels, AudioSettings, Channel, ChannelState, CoreEvent,
    ErrorCode, EventSink, ListeningState, SettingsSection, UserAction, UserError,
    STT_SAMPLE_RATE_HZ,
};

use crate::backend::{AudioBackend, CaptureError, CaptureHandle, Endpoint, StreamFormat};
use crate::convert::ToStt;
use crate::level::{LevelMeter, RmsWindow, LEVEL_INTERVAL_MS};
use crate::ring::RingReader;

/// How often a worker drains its ring.
const WORKER_TICK: Duration = Duration::from_millis(10);

/// How often the supervisor checks for lost streams and default-device changes. With
/// the reopen itself this keeps recovery well inside AUD-005's 2 s.
pub const SUPERVISE_INTERVAL: Duration = Duration::from_millis(500);

/// Receives 16 kHz mono frames from the workers. A3 wires this to VAD and STT.
pub trait FrameSink: Send + Sync {
    /// One block of audio for `channel`. Called from the channel's worker thread; must
    /// not block for long.
    fn push(&self, channel: Channel, frame: AudioFrame);
}

/// Drops every frame.
#[derive(Debug, Default, Clone, Copy)]
pub struct NullFrameSink;

impl FrameSink for NullFrameSink {
    fn push(&self, _channel: Channel, _frame: AudioFrame) {}
}

/// Mic and system-audio capture with device selection, pause, device recovery and level
/// metering.
pub struct AudioEngine {
    shared: Arc<Shared>,
    supervisor: Option<Stoppable>,
    levels: Option<Stoppable>,
}

/// State shared between the engine handle and its supervisor thread.
struct Shared {
    backend: Arc<dyn AudioBackend>,
    frames: Arc<dyn FrameSink>,
    events: Arc<dyn EventSink>,
    /// Zero point of every frame's `t_ms`.
    epoch: Instant,
    mic_meter: Arc<LevelMeter>,
    system_meter: Arc<LevelMeter>,
    mic_paused: Arc<AtomicBool>,
    system_paused: Arc<AtomicBool>,
    active_flag: Arc<AtomicBool>,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    settings: AudioSettings,
    active: bool,
    mic: Option<Running>,
    system: Option<Running>,
    state: ListeningState,
}

/// One open channel.
struct Running {
    /// The device id from settings (`None` = follow the Windows default).
    wanted_id: Option<String>,
    /// The endpoint actually opened, if the backend reports it.
    opened_id: Option<String>,
    // Field order matters: the capture stops before the worker drains the last samples.
    capture: CaptureHandle,
    _worker: Stoppable,
}

/// A thread with a stop flag, stopped and joined on drop.
struct Stoppable {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Stoppable {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Whether a failed open is reported to the user (the first failure) or only retried.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Report {
    Yes,
    Quiet,
}

impl AudioEngine {
    /// An inactive engine. Starts the 10 Hz level emitter, which only emits while the
    /// engine is active, and the device supervisor.
    pub fn new(
        backend: Arc<dyn AudioBackend>,
        frames: Arc<dyn FrameSink>,
        events: Arc<dyn EventSink>,
    ) -> Self {
        let shared = Arc::new(Shared {
            backend,
            frames,
            events,
            epoch: Instant::now(),
            mic_meter: Arc::new(LevelMeter::default()),
            system_meter: Arc::new(LevelMeter::default()),
            mic_paused: Arc::new(AtomicBool::new(false)),
            system_paused: Arc::new(AtomicBool::new(false)),
            active_flag: Arc::new(AtomicBool::new(false)),
            inner: Mutex::new(Inner::default()),
        });
        let levels = spawn_level_emitter(
            shared.mic_meter.clone(),
            shared.system_meter.clone(),
            shared.active_flag.clone(),
            shared.events.clone(),
        );
        let supervisor = spawn_supervisor(shared.clone());
        Self {
            shared,
            supervisor,
            levels,
        }
    }

    /// Active capture and render endpoints, for the device pickers (`devices_list`).
    pub fn list_devices(&self) -> Result<AudioDevices, UserError> {
        self.shared.backend.list_devices().map_err(|e| {
            tracing::warn!(error = %e, "could not list audio devices");
            UserError::new(
                ErrorCode::Device,
                "Veilr couldn't list your audio devices. Check Windows sound settings, then reopen this page.",
            )
        })
    }

    /// Applies new audio settings: device ids and per-channel enable (AUD-008).
    pub fn configure(&self, settings: &AudioSettings) -> ListeningState {
        let s = &self.shared;
        let mut inner = s.lock();
        inner.settings = settings.clone();
        s.reconcile(&mut inner);
        s.publish(&mut inner)
    }

    /// Starts (true) or stops (false) capture for every enabled channel. Stopping also
    /// clears any pause, so the next session starts listening.
    pub fn set_active(&self, active: bool) -> ListeningState {
        let s = &self.shared;
        let mut inner = s.lock();
        inner.active = active;
        s.active_flag.store(active, Ordering::Release);
        if !active {
            s.mic_paused.store(false, Ordering::Release);
            s.system_paused.store(false, Ordering::Release);
        }
        s.reconcile(&mut inner);
        s.publish(&mut inner)
    }

    /// Resumes (true) or pauses (false) each channel (`listening_set`, AUD-007). Streams
    /// stay open; a paused channel sends nothing to STT. This never opens a channel that
    /// settings turn off. Returns at once with the new state, which is also emitted.
    pub fn set_listening(&self, mic: bool, system: bool) -> ListeningState {
        let s = &self.shared;
        let mut inner = s.lock();
        s.set_paused(Channel::You, !mic);
        s.set_paused(Channel::Them, !system);
        s.publish(&mut inner)
    }

    /// The pause hotkey (F-AU-08): pauses both channels if either is listening,
    /// otherwise resumes both.
    pub fn toggle_paused(&self) -> ListeningState {
        let s = &self.shared;
        let mut inner = s.lock();
        let any_listening =
            [inner.state.mic, inner.state.system].contains(&ChannelState::Listening);
        s.set_paused(Channel::You, any_listening);
        s.set_paused(Channel::Them, any_listening);
        s.publish(&mut inner)
    }

    /// Current per-channel state.
    pub fn state(&self) -> ListeningState {
        self.shared.lock().state
    }

    /// Milliseconds since the engine's epoch, on the same clock as frame `t_ms`.
    pub fn now_ms(&self) -> u64 {
        self.shared.now_ms()
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        // The supervisor first, so it can't reopen a channel while we close them.
        self.supervisor = None;
        let mut inner = self.shared.lock();
        inner.mic = None;
        inner.system = None;
        drop(inner);
        self.levels = None;
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn now_ms(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64
    }

    fn meter(&self, channel: Channel) -> &Arc<LevelMeter> {
        match channel {
            Channel::You => &self.mic_meter,
            Channel::Them => &self.system_meter,
        }
    }

    fn paused(&self, channel: Channel) -> &Arc<AtomicBool> {
        match channel {
            Channel::You => &self.mic_paused,
            Channel::Them => &self.system_paused,
        }
    }

    fn set_paused(&self, channel: Channel, paused: bool) {
        self.paused(channel).store(paused, Ordering::Release);
        if paused {
            self.meter(channel).set(0.0);
        }
    }

    /// Whether `channel` should be capturing, and on which device id.
    fn wanted(inner: &Inner, channel: Channel) -> (bool, Option<String>) {
        let s = &inner.settings;
        match channel {
            Channel::You => (inner.active && s.mic_enabled, s.mic_device_id.clone()),
            Channel::Them => (inner.active && s.system_enabled, s.output_device_id.clone()),
        }
    }

    fn slot(inner: &mut Inner, channel: Channel) -> &mut Option<Running> {
        match channel {
            Channel::You => &mut inner.mic,
            Channel::Them => &mut inner.system,
        }
    }

    /// Opens, keeps or closes each channel to match settings and the active flag.
    fn reconcile(&self, inner: &mut Inner) {
        for channel in [Channel::You, Channel::Them] {
            let (want, device_id) = Self::wanted(inner, channel);
            let slot = Self::slot(inner, channel);
            if let Some(r) = slot {
                if want && r.wanted_id == device_id && r.capture.is_alive() {
                    continue;
                }
            }
            // Stop the old stream before opening another on the same device.
            *slot = None;
            self.meter(channel).set(0.0);
            if want {
                *slot = self.try_open(channel, device_id.as_deref(), Report::Yes);
            }
        }
    }

    /// One supervisor pass: recover lost streams and follow default-device changes.
    fn supervise(&self) {
        let mut inner = self.lock();
        if !inner.active {
            return;
        }
        for channel in [Channel::You, Channel::Them] {
            let (want, device_id) = Self::wanted(&inner, channel);
            if !want {
                continue;
            }
            let follows_default = device_id.is_none();
            let slot = Self::slot(&mut inner, channel);
            let report = match slot {
                Some(r) if r.capture.is_alive() => {
                    if !follows_default || r.opened_id.is_none() {
                        continue;
                    }
                    let now = self.backend.default_device_id(endpoint(channel));
                    if now.is_none() || now == r.opened_id {
                        continue;
                    }
                    tracing::info!(?channel, "default audio device changed; reopening");
                    Report::Yes
                }
                Some(_) => {
                    tracing::warn!(?channel, "audio capture stream lost; reopening");
                    Report::Yes
                }
                // Disconnected: retry quietly until a device is back (REL-002).
                None => Report::Quiet,
            };
            *slot = None;
            self.meter(channel).set(0.0);
            *slot = self.try_open(channel, device_id.as_deref(), report);
            if slot.is_some() && report == Report::Quiet {
                tracing::info!(?channel, "audio device is back; capture resumed");
            }
        }
        self.publish(&mut inner);
    }

    /// Derives the per-channel state and emits `state://listening` when it changed.
    fn publish(&self, inner: &mut Inner) -> ListeningState {
        let shown = |inner: &Inner, channel: Channel| {
            let (want, _) = Self::wanted(inner, channel);
            let open = match channel {
                Channel::You => inner.mic.is_some(),
                Channel::Them => inner.system.is_some(),
            };
            match (want, open) {
                (false, _) => ChannelState::Off,
                (true, false) => ChannelState::Disconnected,
                (true, true) if self.paused(channel).load(Ordering::Acquire) => {
                    ChannelState::Paused
                }
                (true, true) => ChannelState::Listening,
            }
        };
        let state = ListeningState {
            mic: shown(inner, Channel::You),
            system: shown(inner, Channel::Them),
        };
        if state != inner.state {
            inner.state = state;
            self.events.emit(CoreEvent::Listening(state));
        }
        state
    }

    fn try_open(
        &self,
        channel: Channel,
        device_id: Option<&str>,
        report: Report,
    ) -> Option<Running> {
        match self.open(channel, device_id) {
            Ok(r) => Some(r),
            Err(e) => {
                if report == Report::Yes {
                    tracing::warn!(?channel, error = %e, "could not open audio capture");
                    self.events
                        .emit(CoreEvent::UserError(open_error(channel, device_id, &e)));
                }
                None
            }
        }
    }

    fn open(&self, channel: Channel, device_id: Option<&str>) -> Result<Running, CaptureError> {
        let opened = self.backend.open(endpoint(channel), device_id)?;
        let to_stt = ToStt::new(opened.format.sample_rate, opened.format.channels)
            .map_err(|e| CaptureError::Os(e.to_string()))?;
        tracing::info!(
            ?channel,
            rate = opened.format.sample_rate,
            channels = opened.format.channels,
            selected = device_id.is_some(),
            "audio capture started"
        );
        let worker = spawn_worker(Worker {
            channel,
            reader: opened.reader,
            format: opened.format,
            to_stt,
            t0_ms: self.now_ms(),
            meter: self.meter(channel).clone(),
            paused: self.paused(channel).clone(),
            sink: self.frames.clone(),
        })?;
        Ok(Running {
            wanted_id: device_id.map(str::to_owned),
            opened_id: opened.device_id,
            capture: opened.handle,
            _worker: worker,
        })
    }
}

fn endpoint(channel: Channel) -> Endpoint {
    match channel {
        Channel::You => Endpoint::Mic,
        Channel::Them => Endpoint::Loopback,
    }
}

/// Plain-English error for a channel that couldn't open (USA-002).
fn open_error(channel: Channel, device_id: Option<&str>, e: &CaptureError) -> UserError {
    let (what, toggle) = match channel {
        Channel::You => ("microphone", "\"You\""),
        Channel::Them => ("output device", "\"Them\""),
    };
    let message = match e {
        CaptureError::DeviceNotFound if device_id.is_some() => format!(
            "The selected {what} isn't connected. Plug it back in or pick another one in Settings → Audio."
        ),
        CaptureError::DeviceNotFound | CaptureError::NoDevice => format!(
            "No {what} was found. Connect one, or turn off {toggle} in Settings → Audio."
        ),
        CaptureError::Unsupported => {
            "Audio capture is only available on Windows.".to_string()
        }
        CaptureError::Os(_) => match channel {
            Channel::You => "Veilr couldn't open the microphone. Check that microphone access is on in Windows Settings → Privacy → Microphone, then try again.".to_string(),
            Channel::Them => "Veilr couldn't capture system audio. Check Windows sound settings, then try again.".to_string(),
        },
    };
    UserError::new(ErrorCode::Device, message).with_action(UserAction::OpenSettings {
        section: Some(SettingsSection::Audio),
    })
}

/// Everything a channel worker owns.
struct Worker {
    channel: Channel,
    reader: RingReader,
    format: StreamFormat,
    to_stt: ToStt,
    t0_ms: u64,
    meter: Arc<LevelMeter>,
    paused: Arc<AtomicBool>,
    sink: Arc<dyn FrameSink>,
}

/// One worker per channel: drain the ring, downmix, resample, meter, hand on (AUD-003).
/// While paused it keeps draining and counting samples, so `t_ms` stays on the wall
/// clock, but drops the frames (AUD-007).
fn spawn_worker(mut w: Worker) -> Result<Stoppable, CaptureError> {
    let stop = Arc::new(AtomicBool::new(false));
    let t_stop = stop.clone();
    let name = match w.channel {
        Channel::You => "veilr-audio-worker-mic",
        Channel::Them => "veilr-audio-worker-system",
    };
    let thread = thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            // 100 ms of input per pass; the ring holds 2 s, so a slow pass catches up.
            let per_pass = (w.format.sample_rate as usize / 10).max(1) * w.format.channels as usize;
            let mut raw = vec![0f32; per_pass];
            let mut rms = RmsWindow::default();
            let mut produced: u64 = 0;
            let mut last_dropped = 0;
            #[cfg(feature = "debug-wav")]
            let mut wav = open_debug_wav(w.channel);
            loop {
                let stopping = t_stop.load(Ordering::Acquire);
                let mut mono = Vec::new();
                loop {
                    let n = w.reader.pop(&mut raw);
                    if n == 0 {
                        break;
                    }
                    w.to_stt.process(&raw[..n], &mut mono);
                }
                if !mono.is_empty() {
                    let t_ms = w.t0_ms + produced * 1000 / u64::from(STT_SAMPLE_RATE_HZ);
                    produced += mono.len() as u64;
                    if w.paused.load(Ordering::Acquire) {
                        w.meter.set(0.0);
                    } else {
                        rms.push(&mono, &w.meter);
                        #[cfg(feature = "debug-wav")]
                        if let Some(f) = wav.as_mut() {
                            if let Err(e) = f.write(&mono) {
                                tracing::warn!(channel = ?w.channel, error = %e, "debug-wav: write failed; dump stopped");
                                wav = None;
                            }
                        }
                        w.sink.push(
                            w.channel,
                            AudioFrame {
                                samples: mono,
                                t_ms,
                            },
                        );
                    }
                }
                let dropped = w.reader.dropped();
                if dropped != last_dropped {
                    tracing::warn!(channel = ?w.channel, dropped, "audio ring overflowed; samples were dropped");
                    last_dropped = dropped;
                }
                if stopping {
                    break;
                }
                thread::sleep(WORKER_TICK);
            }
            w.meter.set(0.0);
        })
        .map_err(|e| CaptureError::Os(e.to_string()))?;
    Ok(Stoppable {
        stop,
        thread: Some(thread),
    })
}

/// Opens this stream's dev-only WAV dump (A2-08).
#[cfg(feature = "debug-wav")]
fn open_debug_wav(channel: Channel) -> Option<crate::debug_wav::WavWriter> {
    let dir = crate::debug_wav::output_dir();
    match crate::debug_wav::WavWriter::create_for(&dir, channel) {
        Ok((w, path)) => {
            tracing::info!(?channel, path = %path.display(), "debug-wav: dumping STT input");
            Some(w)
        }
        Err(e) => {
            tracing::warn!(?channel, error = %e, "debug-wav: could not create the dump file");
            None
        }
    }
}

/// Runs [`Shared::supervise`] every [`SUPERVISE_INTERVAL`] (AUD-005, REL-002).
fn spawn_supervisor(shared: Arc<Shared>) -> Option<Stoppable> {
    let stop = Arc::new(AtomicBool::new(false));
    let t_stop = stop.clone();
    let spawned = thread::Builder::new()
        .name("veilr-audio-supervisor".into())
        .spawn(move || {
            let mut next = Instant::now() + SUPERVISE_INTERVAL;
            while !t_stop.load(Ordering::Acquire) {
                let now = Instant::now();
                if now < next {
                    thread::sleep((next - now).min(Duration::from_millis(20)));
                    continue;
                }
                next = now + SUPERVISE_INTERVAL;
                shared.supervise();
            }
        });
    match spawned {
        Ok(thread) => Some(Stoppable {
            stop,
            thread: Some(thread),
        }),
        Err(e) => {
            tracing::warn!(error = %e, "could not start the audio device supervisor");
            None
        }
    }
}

/// Emits `audio://levels` every 100 ms while the engine is active (AUD-006).
fn spawn_level_emitter(
    mic: Arc<LevelMeter>,
    system: Arc<LevelMeter>,
    active: Arc<AtomicBool>,
    events: Arc<dyn EventSink>,
) -> Option<Stoppable> {
    let stop = Arc::new(AtomicBool::new(false));
    let t_stop = stop.clone();
    let spawned = thread::Builder::new()
        .name("veilr-audio-levels".into())
        .spawn(move || {
            let interval = Duration::from_millis(LEVEL_INTERVAL_MS);
            let mut next = Instant::now() + interval;
            while !t_stop.load(Ordering::Acquire) {
                let now = Instant::now();
                if now < next {
                    thread::sleep((next - now).min(Duration::from_millis(20)));
                    continue;
                }
                next += interval;
                if next < now {
                    // Fell behind (machine asleep): don't burst to catch up.
                    next = now + interval;
                }
                if active.load(Ordering::Acquire) {
                    events.emit(CoreEvent::AudioLevels(AudioLevels {
                        mic_rms: mic.get(),
                        system_rms: system.get(),
                    }));
                }
            }
        });
    match spawned {
        Ok(thread) => Some(Stoppable {
            stop,
            thread: Some(thread),
        }),
        Err(e) => {
            tracing::warn!(error = %e, "could not start the audio level emitter");
            None
        }
    }
}

#[cfg(test)]
mod tests;
