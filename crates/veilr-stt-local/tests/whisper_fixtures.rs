//! Whisper fixture tests (A3-06, SRS §10.1 "STT": local whisper on short WAV fixtures).
//!
//! Feature-gated because they need real model files:
//!
//! ```powershell
//! cargo test -p veilr-stt-local --features whisper-fixture-tests --release -- --nocapture
//! ```
//!
//! Models are taken from `VEILR_WHISPER_MODEL_DIR` (default `target/whisper-models` in
//! the workspace). A missing model is downloaded once through `ModelManager`, so it is
//! SHA-256-checked against the shipped manifest like any user download. `tiny.en-q5`
//! (32 MB) is used for the correctness tests, `base.en-q5` (60 MB) for the PER-005
//! latency check. Use `--release`: whisper.cpp itself is always optimised, but the debug
//! build of the Rust side makes the timing test slower than a real build.
//!
//! Fixture: `tests/fixtures/jfk.wav`, 11 s of 16 kHz mono speech (John F. Kennedy's 1961
//! inaugural address, public domain; the file is the sample shipped with whisper.cpp,
//! MIT).
#![cfg(feature = "whisper-fixture-tests")]
// Test-only file: helpers outside `#[test]` fns panic on failure too.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use veilr_audio::{Segmenter, SegmenterSpec, VadConfig};
use veilr_contract::mock::NullEventSink;
use veilr_contract::{AudioFrame, Channel, SttConfig, SttEngine, SttEvent, SttInput};
use veilr_stt_local::{ModelManager, WhisperEngine, WhisperOptions};

const SR: usize = 16_000;

/// One test at a time: each whisper run uses every physical core but one, so parallel
/// tests overload the CPU and miss their timeouts, and a first run would download the same
/// model several times at once.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn model_dir() -> PathBuf {
    std::env::var_os("VEILR_WHISPER_MODEL_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/whisper-models")
        })
}

fn jfk() -> Vec<f32> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/jfk.wav");
    let mut r = hound::WavReader::open(path).expect("fixture jfk.wav");
    let spec = r.spec();
    assert_eq!((spec.sample_rate, spec.channels), (16_000, 1));
    r.samples::<i16>()
        .map(|s| f32::from(s.expect("sample")) / 32_768.0)
        .collect()
}

/// Lower-case words only, for comparing transcripts.
fn words(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

async fn engine(model_id: &str, opts: WhisperOptions) -> WhisperEngine {
    let models = Arc::new(ModelManager::new(model_dir(), Arc::new(NullEventSink)));
    if models.verified_path(model_id).await.is_err() {
        eprintln!("downloading {model_id} into {}", model_dir().display());
        models.download(model_id).await.expect("model download");
    }
    WhisperEngine::with_options(models, opts)
}

fn cfg(model_id: &str) -> SttConfig {
    SttConfig {
        language: "en".into(),
        model: Some(model_id.into()),
        // `VEILR_WHISPER_THREADS` overrides the default (physical cores minus one).
        threads: std::env::var("VEILR_WHISPER_THREADS")
            .ok()
            .and_then(|t| t.parse().ok()),
        vocabulary: Vec::new(),
    }
}

/// Sends `samples` as 100 ms frames starting at `t0`.
async fn send(tx: &tokio::sync::mpsc::Sender<SttInput>, samples: &[f32], t0: u64) {
    for (i, c) in samples.chunks(SR / 10).enumerate() {
        tx.send(SttInput::Frame(AudioFrame {
            samples: c.to_vec(),
            t_ms: t0 + i as u64 * 100,
        }))
        .await
        .expect("engine accepts audio");
    }
}

async fn next_final(rx: &mut tokio::sync::mpsc::Receiver<SttEvent>) -> Option<(String, u64, u64)> {
    while let Some(ev) = tokio::time::timeout(Duration::from_secs(120), rx.recv())
        .await
        .expect("whisper answered within 2 minutes")
    {
        match ev {
            SttEvent::Final {
                text,
                t_start_ms,
                t_end_ms,
                ..
            } => return Some((text, t_start_ms, t_end_ms)),
            SttEvent::Partial { .. } => {}
            SttEvent::Error(e) => panic!("engine error: {}", e.message),
        }
    }
    None
}

#[tokio::test(flavor = "multi_thread")]
async fn tiny_en_transcribes_jfk() {
    let _serial = SERIAL.lock().await;
    let e = engine("tiny.en-q5", WhisperOptions::default()).await;
    let mut s = e.start(Channel::Them, cfg("tiny.en-q5")).await.unwrap();
    let audio = jfk();
    send(&s.audio_tx, &audio, 2_000).await;
    s.audio_tx
        .send(SttInput::UtteranceEnd { t_end_ms: 13_000 })
        .await
        .unwrap();
    let (text, start, end) = next_final(&mut s.events_rx).await.expect("a final");
    eprintln!("tiny.en-q5: {text}");
    let w = words(&text);
    assert!(
        w.contains("ask not what your country can do for you"),
        "unexpected transcript: {text}"
    );
    assert!(
        w.contains("fellow americans"),
        "unexpected transcript: {text}"
    );
    assert_eq!((start, end), (2_000, 13_000));
}

#[tokio::test(flavor = "multi_thread")]
async fn silence_produces_no_text() {
    let _serial = SERIAL.lock().await;
    let e = engine("tiny.en-q5", WhisperOptions::default()).await;
    let mut s = e.start(Channel::You, cfg("tiny.en-q5")).await.unwrap();
    send(&s.audio_tx, &vec![0.0; SR * 3], 0).await;
    s.audio_tx
        .send(SttInput::UtteranceEnd { t_end_ms: 3_000 })
        .await
        .unwrap();
    drop(s.audio_tx);
    assert_eq!(next_final(&mut s.events_rx).await, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn partials_arrive_before_the_final() {
    let _serial = SERIAL.lock().await;
    let e = engine(
        "tiny.en-q5",
        WhisperOptions {
            partial_every_ms: Some(3_000),
            ..WhisperOptions::default()
        },
    )
    .await;
    let mut s = e.start(Channel::You, cfg("tiny.en-q5")).await.unwrap();
    // Real-time-ish feeding so the stream is caught up and has time for partials.
    for (i, c) in jfk().chunks(SR / 10).enumerate() {
        s.audio_tx
            .send(SttInput::Frame(AudioFrame {
                samples: c.to_vec(),
                t_ms: i as u64 * 100,
            }))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    s.audio_tx
        .send(SttInput::UtteranceEnd { t_end_ms: 11_000 })
        .await
        .unwrap();
    let mut partials = 0;
    loop {
        match s.events_rx.recv().await.expect("events") {
            SttEvent::Partial { t_start_ms, .. } => {
                assert_eq!(t_start_ms, 0);
                partials += 1;
            }
            SttEvent::Final { .. } => break,
            SttEvent::Error(e) => panic!("{}", e.message),
        }
    }
    assert!(partials >= 1, "expected at least one partial");
}

/// The full local path: Silero VAD cuts the audio, whisper transcribes each utterance.
#[tokio::test(flavor = "multi_thread")]
async fn vad_then_whisper_end_to_end() {
    let _serial = SERIAL.lock().await;
    let e = engine("tiny.en-q5", WhisperOptions::default()).await;
    let mut s = e.start(Channel::Them, cfg("tiny.en-q5")).await.unwrap();

    let mut audio = vec![0.0f32; SR * 2];
    audio.extend(jfk());
    audio.extend(vec![0.0f32; SR * 2]);
    let mut seg: Segmenter = SegmenterSpec::Vad(VadConfig::default()).build();
    assert!(seg.uses_vad());
    let mut inputs = Vec::new();
    for (i, c) in audio.chunks(SR / 10).enumerate() {
        seg.push(
            AudioFrame {
                samples: c.to_vec(),
                t_ms: i as u64 * 100,
            },
            &mut inputs,
        );
    }
    seg.finish(&mut inputs);
    let markers = inputs
        .iter()
        .filter(|i| matches!(i, SttInput::UtteranceEnd { .. }))
        .count();
    assert!(markers >= 1);
    for i in inputs {
        s.audio_tx.send(i).await.unwrap();
    }
    drop(s.audio_tx);

    let mut all = String::new();
    let mut first_start = None;
    while let Some((text, start, _end)) = next_final(&mut s.events_rx).await {
        first_start.get_or_insert(start);
        all.push(' ');
        all.push_str(&text);
    }
    eprintln!("VAD + tiny.en-q5 ({markers} utterances): {all}");
    assert!(
        words(&all).contains("what your country can do for you"),
        "{all}"
    );
    // Speech starts at 2 s; pre-roll is 300 ms.
    let start = first_start.unwrap_or_default();
    assert!(
        (1_500..=2_400).contains(&start),
        "first segment starts at {start} ms"
    );
}

/// PER-005: with `base.en` q5, end of utterance to final segment, p50 at most 4 s for
/// utterances up to 10 s.
#[tokio::test(flavor = "multi_thread")]
async fn per_005_base_en_q5_latency() {
    let _serial = SERIAL.lock().await;
    let e = engine(
        "base.en-q5",
        WhisperOptions {
            partial_every_ms: None,
            ..WhisperOptions::default()
        },
    )
    .await;
    let audio: Vec<f32> = jfk().into_iter().take(SR * 10).collect();
    let mut s = e.start(Channel::Them, cfg("base.en-q5")).await.unwrap();
    let mut times = Vec::new();
    for run in 0..5u64 {
        let t0 = run * 20_000;
        send(&s.audio_tx, &audio, t0).await;
        let start = Instant::now();
        s.audio_tx
            .send(SttInput::UtteranceEnd {
                t_end_ms: t0 + 10_000,
            })
            .await
            .unwrap();
        let (text, _, _) = next_final(&mut s.events_rx).await.expect("a final");
        let took = start.elapsed();
        eprintln!("run {run}: {took:?}: {text}");
        times.push(took);
    }
    times.sort();
    let p50 = times[times.len() / 2];
    eprintln!(
        "PER-005 base.en-q5, 10 s utterance, {} threads: p50 {p50:?}, max {:?}",
        veilr_stt_local::default_threads(),
        times.last()
    );
    assert!(p50 <= Duration::from_secs(4), "p50 {p50:?} exceeds 4 s");
}
