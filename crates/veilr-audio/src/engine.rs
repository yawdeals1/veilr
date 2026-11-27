//! The two-channel capture engine: device selection, per-channel enable, the worker
//! that turns ring contents into 16 kHz frames, and the 10 Hz level emitter
//! (AUD-003, AUD-006, AUD-008, F-AU-07).
//!
//! Capture runs only while the engine is *active* (the shell activates it for a
//! session). Each enabled channel gets a capture stream from the [`AudioBackend`] and a
//! worker thread. [`AudioEngine::configure`] and [`AudioEngine::set_active`] reconcile the
//! running streams with the wanted state: a channel whose device or enable flag changed
//! is stopped and reopened; untouched channels keep running.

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

/// Mic and system-audio capture with device selection and level metering.
pub struct AudioEngine {
    backend: Arc<dyn AudioBackend>,
    frames: Arc<dyn FrameSink>,
    events: Arc<dyn EventSink>,
    /// Zero point of every frame's `t_ms`.
    epoch: Instant,
    mic_meter: Arc<LevelMeter>,
    system_meter: Arc<LevelMeter>,
    active_flag: Arc<AtomicBool>,
    inner: Mutex<Inner>,
    levels: Option<Stoppable>,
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
    device_id: Option<String>,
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

impl AudioEngine {
    /// An inactive engine. Starts the 10 Hz level emitter, which only emits while the
    /// engine is active.
    pub fn new(
        backend: Arc<dyn AudioBackend>,
        frames: Arc<dyn FrameSink>,
        events: Arc<dyn EventSink>,
    ) -> Self {
        let mic_meter = Arc::new(LevelMeter::default());
        let system_meter = Arc::new(LevelMeter::default());
        let active_flag = Arc::new(AtomicBool::new(false));
        let levels = spawn_level_emitter(
            mic_meter.clone(),
            system_meter.clone(),
            active_flag.clone(),
            events.clone(),
        );
        Self {
            backend,
            frames,
            events,
            epoch: Instant::now(),
            mic_meter,
            system_meter,
            active_flag,
            inner: Mutex::new(Inner::default()),
            levels,
        }
    }

    /// Active capture and render endpoints, for the device pickers (`devices_list`).
    pub fn list_devices(&self) -> Result<AudioDevices, UserError> {
        self.backend.list_devices().map_err(|e| {
            tracing::warn!(error = %e, "could not list audio devices");
            UserError::new(
                ErrorCode::Device,
                "Veilr couldn't list your audio devices. Check Windows sound settings, then reopen this page.",
            )
        })
    }

    /// Applies new audio settings: device ids and per-channel enable (AUD-008).
    pub fn configure(&self, settings: &AudioSettings) -> ListeningState {
        let mut inner = self.lock();
        inner.settings = settings.clone();
        self.reconcile(&mut inner)
    }

    /// Starts (true) or stops (false) capture for every enabled channel.
    pub fn set_active(&self, active: bool) -> ListeningState {
        let mut inner = self.lock();
        inner.active = active;
        self.active_flag.store(active, Ordering::Release);
        self.reconcile(&mut inner)
    }

    /// Current per-channel state.
    pub fn state(&self) -> ListeningState {
        self.lock().state
    }

    /// Milliseconds since the engine's epoch, on the same clock as frame `t_ms`.
    pub fn now_ms(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn reconcile(&self, inner: &mut Inner) -> ListeningState {
        let s = inner.settings.clone();
        let active = inner.active;
        let mic = self.reconcile_channel(
            Channel::You,
            &mut inner.mic,
            active && s.mic_enabled,
            s.mic_device_id.as_deref(),
        );
        let system = self.reconcile_channel(
            Channel::Them,
            &mut inner.system,
            active && s.system_enabled,
            s.output_device_id.as_deref(),
        );
        let state = ListeningState { mic, system };
        if state != inner.state {
            inner.state = state;
            self.events.emit(CoreEvent::Listening(state));
        }
        state
    }

    fn reconcile_channel(
        &self,
        channel: Channel,
        slot: &mut Option<Running>,
        want: bool,
        device_id: Option<&str>,
    ) -> ChannelState {
        if let Some(r) = slot {
            if want && r.device_id.as_deref() == device_id && r.capture.is_alive() {
                return ChannelState::Listening;
            }
        }
        // Stop the old stream before opening another on the same device.
        *slot = None;
        self.meter(channel).set(0.0);
        if !want {
            return ChannelState::Off;
        }
        match self.open(channel, device_id) {
            Ok(r) => {
                *slot = Some(r);
                ChannelState::Listening
            }
            Err(e) => {
                tracing::warn!(?channel, error = %e, "could not open audio capture");
                self.events
                    .emit(CoreEvent::UserError(open_error(channel, device_id, &e)));
                ChannelState::Disconnected
            }
        }
    }

    fn open(&self, channel: Channel, device_id: Option<&str>) -> Result<Running, CaptureError> {
        let endpoint = match channel {
            Channel::You => Endpoint::Mic,
            Channel::Them => Endpoint::Loopback,
        };
        let opened = self.backend.open(endpoint, device_id)?;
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
            sink: self.frames.clone(),
        })?;
        Ok(Running {
            device_id: device_id.map(str::to_owned),
            capture: opened.handle,
            _worker: worker,
        })
    }

    fn meter(&self, channel: Channel) -> &Arc<LevelMeter> {
        match channel {
            Channel::You => &self.mic_meter,
            Channel::Them => &self.system_meter,
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        let mut inner = self.lock();
        inner.mic = None;
        inner.system = None;
        drop(inner);
        self.levels = None;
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
    sink: Arc<dyn FrameSink>,
}

/// One worker per channel: drain the ring, downmix, resample, meter, hand on (AUD-003).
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
                    rms.push(&mono, &w.meter);
                    let t_ms = w.t0_ms + produced * 1000 / u64::from(STT_SAMPLE_RATE_HZ);
                    produced += mono.len() as u64;
                    w.sink.push(
                        w.channel,
                        AudioFrame {
                            samples: mono,
                            t_ms,
                        },
                    );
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
