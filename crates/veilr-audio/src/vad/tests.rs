use super::*;

/// "Speech" is any 32 ms frame whose mean absolute value is above 0.05.
struct EnergyDetector;

impl SpeechDetector for EnergyDetector {
    fn frame_samples(&self) -> usize {
        512
    }
    fn probability(&mut self, frame: &[f32]) -> f32 {
        let mean = frame.iter().map(|s| s.abs()).sum::<f32>() / frame.len() as f32;
        if mean > 0.05 {
            1.0
        } else {
            0.0
        }
    }
    fn reset(&mut self) {}
}

const SR: usize = 16_000;

fn ms(n: u64) -> usize {
    (n as usize) * SR / 1000
}

/// Builds a signal from (duration ms, is_speech) parts.
fn signal(parts: &[(u64, bool)]) -> Vec<f32> {
    let mut v = Vec::new();
    for &(d, speech) in parts {
        v.extend(std::iter::repeat_n(if speech { 0.3 } else { 0.0 }, ms(d)));
    }
    v
}

/// Feeds `samples` in 100 ms frames starting at `t0`, like the audio worker does.
fn run(seg: &mut Segmenter, samples: &[f32], t0: u64) -> Vec<SttInput> {
    let mut out = Vec::new();
    for (i, c) in samples.chunks(ms(100)).enumerate() {
        seg.push(
            AudioFrame {
                samples: c.to_vec(),
                t_ms: t0 + i as u64 * 100,
            },
            &mut out,
        );
    }
    out
}

fn vad() -> Segmenter {
    Segmenter::vad(VadConfig::default(), Box::new(EnergyDetector))
}

/// (first sample ms, total samples) of each utterance, and its end marker.
fn utterances(out: &[SttInput]) -> Vec<(u64, usize, u64)> {
    let mut res = Vec::new();
    let mut start: Option<u64> = None;
    let mut n = 0;
    let mut expected_t: Option<u64> = None;
    for i in out {
        match i {
            SttInput::Frame(f) => {
                if let Some(e) = expected_t {
                    assert_eq!(f.t_ms, e, "frames inside an utterance must be contiguous");
                }
                start.get_or_insert(f.t_ms);
                n += f.samples.len();
                expected_t = Some(f.t_ms + (f.samples.len() / 16) as u64);
            }
            SttInput::UtteranceEnd { t_end_ms } => {
                res.push((start.take().unwrap_or(*t_end_ms), n, *t_end_ms));
                n = 0;
                expected_t = None;
            }
        }
    }
    assert!(start.is_none(), "audio left after the last UtteranceEnd");
    res
}

#[test]
fn silence_sends_nothing() {
    let mut s = vad();
    let out = run(&mut s, &signal(&[(5_000, false)]), 0);
    assert!(out.is_empty());
    assert!(!s.in_utterance());
}

#[test]
fn speech_gets_pre_roll_post_roll_and_ends_after_700_ms_silence() {
    let mut s = vad();
    let out = run(
        &mut s,
        &signal(&[(2_000, false), (1_000, true), (2_000, false)]),
        0,
    );
    let u = utterances(&out);
    assert_eq!(u.len(), 1, "{u:?}");
    let (start, n, end) = u[0];
    // Pre-roll: up to 300 ms before speech at 2000 ms, on 32 ms frame boundaries.
    assert!((1_680..=1_730).contains(&start), "start {start}");
    // Speech (~1 s) plus post-roll (~500 ms) is forwarded; held silence is not.
    let forwarded_ms = (n / 16) as u64;
    assert!(
        (1_750..=1_900).contains(&forwarded_ms),
        "forwarded {forwarded_ms} ms"
    );
    // The marker sits at the end of the post-roll...
    assert!((3_450..=3_560).contains(&end), "end {end}");
    // ...and is emitted once 700 ms of silence has passed, not before.
    assert!(!s.in_utterance());
}

#[test]
fn short_pause_keeps_one_utterance() {
    let mut s = vad();
    let out = run(
        &mut s,
        &signal(&[
            (500, false),
            (800, true),
            (600, false),
            (800, true),
            (1_500, false),
        ]),
        0,
    );
    let u = utterances(&out);
    assert_eq!(
        u.len(),
        1,
        "a 600 ms pause must not end the utterance: {u:?}"
    );
    // The pause is forwarded whole (post-roll plus the held part), so audio stays
    // contiguous across it.
    let (start, n, end) = u[0];
    assert_eq!((n / 16) as u64, end - start);
}

#[test]
fn long_pause_splits_utterances() {
    let mut s = vad();
    let out = run(
        &mut s,
        &signal(&[
            (500, false),
            (800, true),
            (900, false),
            (800, true),
            (1_500, false),
        ]),
        0,
    );
    assert_eq!(utterances(&out).len(), 2);
}

#[test]
fn silence_setting_is_respected_and_clamped() {
    assert_eq!(VadConfig::with_silence_ms(100).silence_ms, 300);
    assert_eq!(VadConfig::with_silence_ms(5_000).silence_ms, 2_000);
    assert_eq!(VadConfig::with_silence_ms(1_200).silence_ms, 1_200);

    // With 1200 ms, a 900 ms pause no longer splits.
    let mut s = Segmenter::vad(VadConfig::with_silence_ms(1_200), Box::new(EnergyDetector));
    let out = run(
        &mut s,
        &signal(&[
            (500, false),
            (800, true),
            (900, false),
            (800, true),
            (2_000, false),
        ]),
        0,
    );
    assert_eq!(utterances(&out).len(), 1);
}

#[test]
fn continuous_speech_is_cut_at_15_s() {
    let mut s = vad();
    let out = run(
        &mut s,
        &signal(&[(500, false), (20_000, true), (1_500, false)]),
        0,
    );
    let u = utterances(&out);
    assert_eq!(u.len(), 2, "{u:?}");
    let first = u[0].2 - u[0].0;
    assert!(
        (15_000..15_100).contains(&first),
        "first utterance {first} ms"
    );
    // The second picks up exactly where the first stopped.
    assert_eq!(u[1].0, u[0].2);
}

#[test]
fn finish_closes_an_open_utterance() {
    let mut s = vad();
    let mut out = run(&mut s, &signal(&[(500, false), (1_000, true)]), 0);
    assert!(s.in_utterance());
    s.finish(&mut out);
    assert_eq!(utterances(&out).len(), 1);
    assert!(!s.in_utterance());
}

#[test]
fn a_gap_in_timestamps_closes_the_utterance() {
    let mut s = vad();
    let speech = signal(&[(1_000, true)]);
    let mut out = run(&mut s, &speech, 0);
    // Paused for 3 s: the next frame starts at 4000 ms.
    out.extend(run(&mut s, &speech, 4_000));
    s.finish(&mut out);
    let u = utterances(&out);
    assert_eq!(u.len(), 2, "{u:?}");
    assert!(u[0].2 <= 1_100);
    assert!(u[1].0 >= 4_000);
}

#[test]
fn fixed_windows_are_5_s_with_half_second_overlap() {
    let mut s = Segmenter::fixed(FixedWindowConfig::default());
    let mut out = run(&mut s, &signal(&[(12_000, true)]), 1_000);
    s.finish(&mut out);
    let mut windows = Vec::new();
    let mut start = None;
    let mut n = 0usize;
    for i in &out {
        match i {
            SttInput::Frame(f) => {
                start.get_or_insert(f.t_ms);
                n += f.samples.len();
            }
            SttInput::UtteranceEnd { t_end_ms } => {
                windows.push((start.take().unwrap_or(0), n / 16, *t_end_ms));
                n = 0;
            }
        }
    }
    assert_eq!(
        windows,
        vec![
            (1_000, 5_000, 6_000),
            (5_500, 5_000, 10_500),
            (10_000, 3_000, 13_000),
        ]
    );
}

#[test]
fn fixed_windows_send_nothing_new_after_only_overlap() {
    let mut s = Segmenter::fixed(FixedWindowConfig::default());
    let mut out = run(&mut s, &signal(&[(5_000, true)]), 0);
    s.finish(&mut out);
    let markers = out
        .iter()
        .filter(|i| matches!(i, SttInput::UtteranceEnd { .. }))
        .count();
    assert_eq!(markers, 1);
    assert!(matches!(out.last(), Some(SttInput::UtteranceEnd { .. })));
}

#[test]
fn passthrough_forwards_everything_without_markers() {
    let mut s = Segmenter::passthrough();
    let mut out = run(&mut s, &signal(&[(1_000, false), (1_000, true)]), 0);
    s.finish(&mut out);
    let n: usize = out
        .iter()
        .map(|i| match i {
            SttInput::Frame(f) => f.samples.len(),
            SttInput::UtteranceEnd { .. } => panic!("passthrough must not cut"),
        })
        .sum();
    assert_eq!(n, ms(2_000));
}

#[test]
fn silero_loads_and_ignores_silence_and_hum() {
    let mut d = SileroDetector::new().expect("embedded Silero model loads");
    let n = d.frame_samples();
    assert_eq!(n, 512);
    let silence = vec![0.0f32; n];
    let hum: Vec<f32> = (0..n)
        .map(|i| 0.1 * (2.0 * std::f32::consts::PI * 100.0 * i as f32 / 16_000.0).sin())
        .collect();
    for _ in 0..20 {
        assert!(d.probability(&silence) < 0.5);
        assert!(d.probability(&hum) < 0.5);
    }
}

#[test]
fn spec_builds_each_mode() {
    assert!(SegmenterSpec::Vad(VadConfig::default()).build().uses_vad());
    assert!(!SegmenterSpec::Fixed(FixedWindowConfig::default())
        .build()
        .uses_vad());
    assert!(!SegmenterSpec::Passthrough.build().uses_vad());
}
