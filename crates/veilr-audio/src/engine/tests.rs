//! Engine tests against a fake backend that plays a constant tone.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use veilr_contract::mock::RecordingEventSink;
use veilr_contract::{AudioDevice, AudioDevices, AudioSettings, CoreEvent};

use super::*;
use crate::backend::{CaptureHandle, OpenedStream};
use crate::ring::ring;

/// Plays a 0.5-amplitude square wave at 48 kHz stereo on every stream it opens.
struct FakeBackend {
    opened: Mutex<Vec<(Endpoint, Option<String>)>>,
    /// Device ids that fail to open (unplugged).
    missing: Mutex<Vec<String>>,
    /// Current Windows defaults: (mic, output).
    defaults: Mutex<(String, String)>,
    /// Stop flag of every stream opened, by resolved device id.
    streams: Mutex<Vec<(String, Arc<AtomicBool>)>>,
}

impl Default for FakeBackend {
    fn default() -> Self {
        Self {
            opened: Mutex::default(),
            missing: Mutex::default(),
            defaults: Mutex::new(("mic-a".into(), "out-a".into())),
            streams: Mutex::default(),
        }
    }
}

impl FakeBackend {
    fn opened(&self) -> Vec<(Endpoint, Option<String>)> {
        self.opened.lock().unwrap().clone()
    }

    /// Unplugs `id`: its streams end and it can't be opened until [`Self::plug`].
    fn unplug(&self, id: &str) {
        self.missing.lock().unwrap().push(id.into());
        for (sid, stop) in self.streams.lock().unwrap().iter() {
            if sid == id {
                stop.store(true, Ordering::Release);
            }
        }
    }

    fn plug(&self, id: &str) {
        self.missing.lock().unwrap().retain(|m| m != id);
    }

    fn set_default_mic(&self, id: &str) {
        self.defaults.lock().unwrap().0 = id.into();
    }
}

/// Polls `f` every 20 ms for up to `within`; returns how long it took.
fn wait_until(within: Duration, mut f: impl FnMut() -> bool) -> Option<Duration> {
    let start = std::time::Instant::now();
    while start.elapsed() < within {
        if f() {
            return Some(start.elapsed());
        }
        thread::sleep(Duration::from_millis(20));
    }
    None
}

fn user_errors(events: &RecordingEventSink) -> usize {
    events
        .events()
        .iter()
        .filter(|e| matches!(e, CoreEvent::UserError(_)))
        .count()
}

impl AudioBackend for FakeBackend {
    fn list_devices(&self) -> Result<AudioDevices, CaptureError> {
        let dev = |id: &str| AudioDevice {
            id: id.into(),
            name: id.to_uppercase(),
            is_default: id.ends_with('a'),
        };
        Ok(AudioDevices {
            inputs: vec![dev("mic-a"), dev("mic-b")],
            outputs: vec![dev("out-a")],
        })
    }

    fn default_device_id(&self, ep: Endpoint) -> Option<String> {
        let d = self.defaults.lock().unwrap();
        Some(match ep {
            Endpoint::Mic => d.0.clone(),
            Endpoint::Loopback => d.1.clone(),
        })
    }

    fn open(&self, ep: Endpoint, id: Option<&str>) -> Result<OpenedStream, CaptureError> {
        let resolved = match id {
            Some(id) => id.to_owned(),
            None => self.default_device_id(ep).unwrap_or_default(),
        };
        if self.missing.lock().unwrap().contains(&resolved) {
            return Err(if id.is_some() {
                CaptureError::DeviceNotFound
            } else {
                CaptureError::NoDevice
            });
        }
        self.opened
            .lock()
            .unwrap()
            .push((ep, id.map(str::to_owned)));
        let (mut w, reader) = ring(48_000, 2);
        let stop = Arc::new(AtomicBool::new(false));
        let alive = Arc::new(AtomicBool::new(true));
        self.streams
            .lock()
            .unwrap()
            .push((resolved.clone(), stop.clone()));
        let (t_stop, t_alive) = (stop.clone(), alive.clone());
        let thread = thread::spawn(move || {
            // 10 ms packets.
            let mut block = vec![0f32; 480 * 2];
            for (i, f) in block.chunks_exact_mut(2).enumerate() {
                let s = if (i / 24) % 2 == 0 { 0.5 } else { -0.5 };
                f[0] = s;
                f[1] = s;
            }
            while !t_stop.load(Ordering::Acquire) {
                w.push(&block);
                thread::sleep(Duration::from_millis(10));
            }
            t_alive.store(false, Ordering::Release);
        });
        Ok(OpenedStream {
            device_id: Some(resolved),
            format: StreamFormat {
                sample_rate: 48_000,
                channels: 2,
            },
            reader,
            handle: CaptureHandle::new(stop, alive, thread),
        })
    }
}

#[derive(Default)]
struct Frames(Mutex<Vec<(Channel, AudioFrame)>>);

impl FrameSink for Frames {
    fn push(&self, channel: Channel, frame: AudioFrame) {
        self.0.lock().unwrap().push((channel, frame));
    }
}

impl Frames {
    fn samples(&self, ch: Channel) -> usize {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|(c, _)| *c == ch)
            .map(|(_, f)| f.samples.len())
            .sum()
    }
    fn times(&self, ch: Channel) -> Vec<u64> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|(c, _)| *c == ch)
            .map(|(_, f)| f.t_ms)
            .collect()
    }
}

fn engine() -> (
    AudioEngine,
    Arc<FakeBackend>,
    Arc<Frames>,
    Arc<RecordingEventSink>,
) {
    let backend = Arc::new(FakeBackend::default());
    let frames = Arc::new(Frames::default());
    let events = RecordingEventSink::new();
    let e = AudioEngine::new(backend.clone(), frames.clone(), events.clone());
    (e, backend, frames, events)
}

fn listening(mic: ChannelState, system: ChannelState) -> ListeningState {
    ListeningState { mic, system }
}

#[test]
fn inactive_engine_opens_nothing() {
    let (e, backend, _, events) = engine();
    let s = e.configure(&AudioSettings::default());
    assert_eq!(s, listening(ChannelState::Off, ChannelState::Off));
    thread::sleep(Duration::from_millis(250));
    assert!(backend.opened().is_empty());
    assert!(events.events().is_empty(), "no level events while inactive");
}

#[test]
fn both_channels_produce_16k_frames_on_one_timeline() {
    let (e, backend, frames, events) = engine();
    e.configure(&AudioSettings::default());
    let s = e.set_active(true);
    assert_eq!(
        s,
        listening(ChannelState::Listening, ChannelState::Listening)
    );
    assert_eq!(
        backend.opened(),
        vec![(Endpoint::Mic, None), (Endpoint::Loopback, None)]
    );
    thread::sleep(Duration::from_millis(1_000));
    e.set_active(false);

    for ch in [Channel::You, Channel::Them] {
        let n = frames.samples(ch);
        // About one second at 16 kHz, give or take scheduling.
        assert!((11_000..=19_000).contains(&n), "{ch:?}: {n} samples");
        let t = frames.times(ch);
        assert!(
            t.windows(2).all(|w| w[0] <= w[1]),
            "{ch:?}: t_ms not monotonic"
        );
    }
    assert!(events.events().contains(&CoreEvent::Listening(listening(
        ChannelState::Listening,
        ChannelState::Listening
    ))));
}

#[test]
fn levels_arrive_at_about_10_hz_and_track_the_signal() {
    let (e, _, _, events) = engine();
    e.configure(&AudioSettings::default());
    e.set_active(true);
    thread::sleep(Duration::from_millis(1_500));
    e.set_active(false);
    let levels: Vec<AudioLevels> = events
        .events()
        .into_iter()
        .filter_map(|ev| match ev {
            CoreEvent::AudioLevels(l) => Some(l),
            _ => None,
        })
        .collect();
    assert!(
        (11..=18).contains(&levels.len()),
        "{} level events in 1.5 s",
        levels.len()
    );
    // Square wave of amplitude 0.5 has RMS 0.5 (a little less after band-limiting).
    let last = levels.last().copied().unwrap_or_default();
    assert!(last.mic_rms > 0.3 && last.mic_rms <= 0.55, "{last:?}");
    assert!(last.system_rms > 0.3 && last.system_rms <= 0.55, "{last:?}");
}

#[test]
fn them_only_mode_skips_the_mic() {
    let (e, backend, frames, _) = engine();
    e.configure(&AudioSettings {
        mic_enabled: false,
        ..Default::default()
    });
    let s = e.set_active(true);
    assert_eq!(s, listening(ChannelState::Off, ChannelState::Listening));
    thread::sleep(Duration::from_millis(300));
    e.set_active(false);
    assert_eq!(backend.opened(), vec![(Endpoint::Loopback, None)]);
    assert_eq!(frames.samples(Channel::You), 0);
    assert!(frames.samples(Channel::Them) > 0);
}

#[test]
fn switching_device_reopens_only_that_channel() {
    let (e, backend, _, _) = engine();
    e.configure(&AudioSettings::default());
    e.set_active(true);
    e.configure(&AudioSettings {
        mic_device_id: Some("mic-b".into()),
        ..Default::default()
    });
    // Same settings again: nothing reopens.
    e.configure(&AudioSettings {
        mic_device_id: Some("mic-b".into()),
        ..Default::default()
    });
    assert_eq!(
        backend.opened(),
        vec![
            (Endpoint::Mic, None),
            (Endpoint::Loopback, None),
            (Endpoint::Mic, Some("mic-b".into())),
        ]
    );
    // Turning a channel off and on again reopens it.
    e.configure(&AudioSettings {
        mic_device_id: Some("mic-b".into()),
        system_enabled: false,
        ..Default::default()
    });
    assert_eq!(
        e.state(),
        listening(ChannelState::Listening, ChannelState::Off)
    );
}

#[test]
fn missing_device_reports_disconnected_with_a_user_error() {
    let (e, backend, _, events) = engine();
    backend.missing.lock().unwrap().push("gone".into());
    e.configure(&AudioSettings {
        mic_device_id: Some("gone".into()),
        ..Default::default()
    });
    let s = e.set_active(true);
    assert_eq!(
        s,
        listening(ChannelState::Disconnected, ChannelState::Listening)
    );
    let err = events
        .events()
        .into_iter()
        .find_map(|ev| match ev {
            CoreEvent::UserError(u) => Some(u),
            _ => None,
        })
        .expect("a user error is emitted");
    assert_eq!(err.code, ErrorCode::Device);
    assert!(err.message.contains("microphone"), "{}", err.message);
    e.set_active(false);
}

/// AUD-005: plugging in headphones changes the default; the channel follows within 2 s.
#[test]
fn default_device_change_reopens_the_channel_within_2_s() {
    let (e, backend, frames, _) = engine();
    e.configure(&AudioSettings::default());
    e.set_active(true);
    thread::sleep(Duration::from_millis(100));
    backend.set_default_mic("mic-b");
    let took = wait_until(Duration::from_secs(2), || {
        backend
            .opened()
            .iter()
            .filter(|(ep, _)| *ep == Endpoint::Mic)
            .count()
            == 2
    });
    assert!(took.is_some(), "mic was not reopened on the new default");
    assert_eq!(
        e.state(),
        listening(ChannelState::Listening, ChannelState::Listening)
    );
    // Loopback was untouched and audio keeps flowing on the new mic.
    assert_eq!(
        backend
            .opened()
            .iter()
            .filter(|(ep, _)| *ep == Endpoint::Loopback)
            .count(),
        1
    );
    let before = frames.samples(Channel::You);
    thread::sleep(Duration::from_millis(300));
    assert!(frames.samples(Channel::You) > before);
    e.set_active(false);
}

/// REL-002: device loss shows "disconnected" (one error, no crash) and recovers when the
/// device returns.
#[test]
fn lost_device_disconnects_then_recovers() {
    let (e, backend, _, events) = engine();
    e.configure(&AudioSettings {
        mic_device_id: Some("mic-b".into()),
        ..Default::default()
    });
    e.set_active(true);
    backend.unplug("mic-b");
    let lost = wait_until(Duration::from_secs(2), || {
        e.state().mic == ChannelState::Disconnected
    });
    assert!(lost.is_some(), "mic never showed disconnected");
    assert_eq!(e.state().system, ChannelState::Listening);
    assert!(events.events().contains(&CoreEvent::Listening(listening(
        ChannelState::Disconnected,
        ChannelState::Listening
    ))));
    // Quiet retries: still exactly one user error after several supervisor passes.
    thread::sleep(SUPERVISE_INTERVAL * 3);
    assert_eq!(user_errors(&events), 1);

    backend.plug("mic-b");
    let back = wait_until(Duration::from_secs(2), || {
        e.state().mic == ChannelState::Listening
    });
    assert!(back.is_some(), "mic did not recover after replug");
    e.set_active(false);
}

/// Unplugging the default device: Windows picks another default, capture moves to it.
#[test]
fn losing_the_default_device_moves_to_the_new_default() {
    let (e, backend, _, events) = engine();
    e.configure(&AudioSettings::default());
    e.set_active(true);
    backend.set_default_mic("mic-b");
    backend.unplug("mic-a");
    let took = wait_until(Duration::from_secs(2), || {
        backend
            .opened()
            .iter()
            .filter(|(ep, _)| *ep == Endpoint::Mic)
            .count()
            == 2
    });
    assert!(took.is_some());
    assert_eq!(e.state().mic, ChannelState::Listening);
    assert_eq!(user_errors(&events), 0);
    e.set_active(false);
}

/// AUD-007: pause stops frames at once, keeps streams open; resume continues on the
/// wall clock.
#[test]
fn pause_stops_frames_but_keeps_streams_open() {
    let (e, backend, frames, events) = engine();
    e.configure(&AudioSettings::default());
    e.set_active(true);
    thread::sleep(Duration::from_millis(300));

    let s = e.toggle_paused();
    assert_eq!(s, listening(ChannelState::Paused, ChannelState::Paused));
    // The header event is emitted synchronously by the call (well inside 200 ms).
    assert!(events.events().contains(&CoreEvent::Listening(s)));
    // Let any in-flight pass finish, then nothing more arrives.
    thread::sleep(Duration::from_millis(50));
    let (mic, sys) = (frames.samples(Channel::You), frames.samples(Channel::Them));
    thread::sleep(Duration::from_millis(400));
    assert_eq!(frames.samples(Channel::You), mic);
    assert_eq!(frames.samples(Channel::Them), sys);
    assert_eq!(backend.opened().len(), 2, "streams stay open while paused");

    let paused_at = e.now_ms();
    let s = e.toggle_paused();
    assert_eq!(
        s,
        listening(ChannelState::Listening, ChannelState::Listening)
    );
    thread::sleep(Duration::from_millis(300));
    assert!(frames.samples(Channel::You) > mic);
    let resumed_t = *frames.times(Channel::You).last().unwrap();
    assert!(
        resumed_t >= paused_at,
        "t_ms {resumed_t} must stay on the wall clock (paused at {paused_at})"
    );
    assert_eq!(backend.opened().len(), 2, "resume reopens nothing");
    e.set_active(false);
}

#[test]
fn listening_set_pauses_channels_independently() {
    let (e, _, _, _) = engine();
    e.configure(&AudioSettings {
        system_enabled: false,
        ..Default::default()
    });
    e.set_active(true);
    let s = e.set_listening(false, true);
    // An off channel stays off; pausing never opens it.
    assert_eq!(s, listening(ChannelState::Paused, ChannelState::Off));
    // Ending the session clears the pause for the next one.
    e.set_active(false);
    let s = e.set_active(true);
    assert_eq!(s, listening(ChannelState::Listening, ChannelState::Off));
    e.set_active(false);
}

#[test]
fn lists_devices_through_the_backend() {
    let (e, _, _, _) = engine();
    let d = e.list_devices().unwrap();
    assert_eq!(d.inputs.len(), 2);
    assert!(d.inputs[0].is_default);
    assert_eq!(d.outputs[0].id, "out-a");
}
