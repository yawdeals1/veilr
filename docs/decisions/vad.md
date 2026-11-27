# Decision: Silero VAD through `silero-vad-crs` (C port, no ONNX Runtime)

| | |
|---|---|
| Task | A3-01 (spike), used by A3-02 |
| Requirements | SRS-B1, VAD-001 to VAD-003, PER-007, BLD-006, CON-05 |
| Date | 27 November 2026 |
| Status | Decided |
| Versions checked | `silero-vad-crs` 0.4.0, `webrtc-vad` 0.4.0, `earshot` 1.2.2, `voice_activity_detector` 0.2.1 (not built, see below). Windows 11 26300, i7-1255U |

## Question

`plan.md` SRS-B1 says: use Silero (via `voice_activity_detector`) if the license is OK and CPU stays under 3%, otherwise `webrtc-vad`. Which VAD should `veilr-audio` use?

## Method

A throwaway benchmark crate, outside the workspace, built in release mode with `opt-level = "s"`, LTO and strip, the same as Veilr's release profile. It builds one binary per candidate, so binary size is measured against a baseline with no VAD.

Fixture: 33 s of 16 kHz mono audio made from `jfk.wav` (the 11 s sample from whisper.cpp, also used by the A3-06 tests):

| Part | Length | Truth |
|---|---|---|
| Digital silence | 2 s | not speech |
| Quiet room noise (pink-ish, about −40 dBFS) | 3 s | not speech |
| `jfk.wav`, clean | 11 s | speech where the 20 ms energy is above −40 dBFS, gaps under 250 ms bridged |
| Loud fan noise with 100 Hz hum and a 1.25 kHz tone | 3 s | not speech |
| `jfk.wav` with the same noise mixed in (about 5 dB SNR) | 11 s | same labels as the clean copy |
| Fan noise | 3 s | not speech |

Each detector runs frame by frame, the way it will in the pipeline (streaming, no look-ahead), at its own frame size: WebRTC 30 ms, Silero 32 ms, earshot 16 ms. Probability detectors use a 0.5 threshold. Scores are per sample. There is no hangover in the benchmark; the pipeline adds 300 ms pre-roll and 500 ms post-roll (VAD-001), so recall matters less than false positives on noise.

## Results

| Candidate | License | Accuracy | Speech recall | False positives on noise | CPU (one core) | Binary size added |
|---|---|---|---|---|---|---|
| `webrtc-vad` mode Quality | MIT (libfvad, BSD-3) | 72.4% | 97.1% | **63.3%** | 0.009% | 23 KB |
| `webrtc-vad` mode VeryAggressive | MIT (libfvad, BSD-3) | 71.7% | 94.2% | **61.0%** | 0.009% | 23 KB |
| `earshot` 1.2 | MIT OR Apache-2.0 | 83.6% | 76.3% | 5.9% | 0.13% | 67 KB |
| **Silero v5, `silero-vad-crs` 0.4** | **MIT** (wrapper and Silero model) | **84.6%** | 75.8% | **2.7%** | **0.13%** | 0.98 MB |

CPU is the real-time factor of one stream on one core: 0.13% means one second of audio takes 1.3 ms. Two channels together use about 0.26% of one core, far under the 3% limit in SRS-B1.

What the numbers mean for Veilr:

- **WebRTC VAD flags most fan and hum noise as speech.** At 61 to 63% false positives on noise it would send most silence on a noisy call to whisper. That wastes CPU (PER-007) and gives whisper silence, where it tends to invent text. Its recall looks high only because it says "speech" for nearly everything.
- **Silero and earshot are close.** Silero has half earshot's false positives on noise, with the same CPU cost.
- **`voice_activity_detector` (the crate the plan names) was not built.** crates.io lists no license for 0.2.1, which `AGENTS.md` treats as "unclear" (CON-05). It also runs Silero through ONNX Runtime (`ort`), which adds about 8 MB or more to the binary. That would use a third of the 25 MB installer budget (BLD-006). `silero-vad-crs` runs the same Silero v5 weights in plain C with the weights embedded. It needs only `cc` and MSVC, so it adds no build tools and no model download.

## Decision

Use **Silero v5 via `silero-vad-crs` 0.4** (MIT), built with its `avx2` feature (the same CPU baseline as whisper, BLD-002). Detection threshold 0.5 to start speech, 0.35 to end it (hysteresis, as upstream Silero recommends), 32 ms frames.

- **Fallback:** if the detector can't be created, the pipeline logs a warning and switches to the fixed 5 s / 0.5 s windows (VAD-003). The user setting `stt.vadEnabled = false` does the same.
- **Second choice:** `earshot` (MIT OR Apache-2.0, pure Rust, 67 KB) if `silero-vad-crs` ever becomes a problem. It is a young crate (0.4, 2026) with one maintainer. The detector sits behind the `SpeechDetector` trait in `crates/veilr-audio/src/vad.rs`, so switching is a small change.
- `SileroVad` holds a raw C pointer and is not `Send`. Each channel's VAD thread creates and owns its own detector.

## Caveats

- The fixture is synthetic: one speaker, read speech, made-up noise. It is enough to rank the candidates, but it is not a real meeting. Check the 700 ms default (VAD-002) on a real call during the A3 exit run.
- The ground-truth labels come from signal energy, so all three detectors lose "recall" in the bridged gaps between words. Compare recall between candidates, not as an absolute number.
