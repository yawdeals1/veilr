//! Live WASAPI checks on the machine's real devices. Ignored by default (they need audio
//! hardware); run with:
//!
//! ```powershell
//! cargo test -p veilr-audio --test live_wasapi -- --ignored --nocapture
//! ```
#![cfg(target_os = "windows")]

use std::thread;
use std::time::{Duration, Instant};

use veilr_audio::{platform, Endpoint};

#[test]
#[ignore = "needs real audio devices"]
fn lists_devices() {
    let d = platform().list_devices().expect("list devices");
    for i in &d.inputs {
        println!("input  default={} {}", i.is_default, i.name);
    }
    for o in &d.outputs {
        println!("output default={} {}", o.is_default, o.name);
    }
    assert!(d.inputs.iter().filter(|x| x.is_default).count() <= 1);
}

/// Mic frames flow into the ring at the device rate (A2-01).
#[test]
#[ignore = "needs a microphone"]
fn mic_fills_the_ring() {
    let mut s = platform().open(Endpoint::Mic, None).expect("open mic");
    println!("mic format {:?}", s.format);
    let mut buf = vec![0f32; s.format.sample_rate as usize * s.format.channels as usize];
    let started = Instant::now();
    let mut total = 0;
    while started.elapsed() < Duration::from_secs(1) {
        total += s.reader.pop(&mut buf);
        thread::sleep(Duration::from_millis(20));
    }
    s.handle.stop();
    let expected = s.format.sample_rate as usize * s.format.channels as usize;
    println!("mic: {total} samples in 1 s, expected about {expected}");
    assert!(total as f64 > expected as f64 * 0.8, "{total} < {expected}");
    assert_eq!(s.reader.dropped(), 0);
}

/// The default-device poll (A2-06) reports the same endpoint a default open resolves to.
#[test]
#[ignore = "needs real audio devices"]
fn default_device_id_matches_the_opened_stream() {
    let b = platform();
    for ep in [Endpoint::Mic, Endpoint::Loopback] {
        let mut s = b.open(ep, None).expect("open default");
        let polled = b.default_device_id(ep);
        println!("{ep:?}: opened {:?}, default {polled:?}", s.device_id);
        assert!(s.device_id.is_some());
        assert_eq!(s.device_id, polled);
        s.handle.stop();
    }
    let started = Instant::now();
    for _ in 0..20 {
        let _ = b.default_device_id(Endpoint::Mic);
    }
    println!("20 default polls took {:?}", started.elapsed());
}

/// Loopback stays on the wall clock even if nothing is playing (A2-02).
#[test]
#[ignore = "needs an output device"]
fn loopback_is_gap_filled_to_the_clock() {
    let mut s = platform()
        .open(Endpoint::Loopback, None)
        .expect("open loopback");
    println!("loopback format {:?}", s.format);
    let mut buf = vec![0f32; s.format.sample_rate as usize * s.format.channels as usize];
    let started = Instant::now();
    let mut total = 0;
    while started.elapsed() < Duration::from_secs(2) {
        total += s.reader.pop(&mut buf);
        thread::sleep(Duration::from_millis(20));
    }
    s.handle.stop();
    total += s.reader.pop(&mut buf);
    let frames = total / s.format.channels as usize;
    let secs = frames as f64 / f64::from(s.format.sample_rate);
    println!("loopback: {secs:.3} s of audio in 2 s wall time");
    assert!((1.85..=2.15).contains(&secs), "{secs} s");
}

/// Full engine on real devices: both channels give 16 kHz frames on the wall clock and
/// levels arrive at about 10 Hz (A2-03, A2-04).
#[test]
#[ignore = "needs real audio devices"]
fn engine_end_to_end() {
    use std::sync::{Arc, Mutex};
    use veilr_audio::{AudioEngine, FrameSink};
    use veilr_contract::mock::RecordingEventSink;
    use veilr_contract::{AudioFrame, AudioSettings, Channel, ChannelState, CoreEvent};

    #[derive(Default)]
    struct Count(Mutex<[usize; 2]>);
    impl FrameSink for Count {
        fn push(&self, ch: Channel, f: AudioFrame) {
            let i = usize::from(ch == Channel::Them);
            if let Ok(mut c) = self.0.lock() {
                c[i] += f.samples.len();
            }
        }
    }

    let frames = Arc::new(Count::default());
    let events = RecordingEventSink::new();
    let engine = AudioEngine::new(platform(), frames.clone(), events.clone());
    engine.configure(&AudioSettings::default());
    let t0 = Instant::now();
    let s = engine.set_active(true);
    assert_eq!(s.mic, ChannelState::Listening);
    assert_eq!(s.system, ChannelState::Listening);
    thread::sleep(Duration::from_secs(3));
    engine.set_active(false);
    let active_ms = t0.elapsed().as_millis() as usize;

    let [mic, them] = *frames.0.lock().unwrap();
    let levels: Vec<_> = events
        .events()
        .into_iter()
        .filter_map(|e| match e {
            CoreEvent::AudioLevels(l) => Some(l),
            _ => None,
        })
        .collect();
    println!(
        "mic {:.2} s, them {:.2} s of 16 kHz audio in 3 s; {} level events; last {:?}",
        mic as f64 / 16_000.0,
        them as f64 / 16_000.0,
        levels.len(),
        levels.last()
    );
    for n in [mic, them] {
        let secs = n as f64 / 16_000.0;
        assert!((2.7..=3.1).contains(&secs), "{secs} s");
    }
    // 10 Hz over the whole active window (device open included), +/- 3 events.
    let expected = active_ms / 100;
    assert!(
        levels.len().abs_diff(expected) <= 3,
        "{} events in {active_ms} ms",
        levels.len()
    );
}
