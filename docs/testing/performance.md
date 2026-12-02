# Performance harness (A5-05)

Measures the SRS §7.1 targets that don't need live providers: PER-001, 002, 006, 007
(cloud STT), 008 and 009. One run takes about three minutes and writes
`target/perf/report.md`.

## Run it

```powershell
pnpm perf                            # release build with the `perf` feature, then measure
$env:VEILR_E2E_SKIP_BUILD = "1"; pnpm perf   # reuse the last perf build
```

Before you start:

- Same setup as the E2E suite: `cargo install tauri-driver --locked`, no other Veilr
  running, and **don't touch the keyboard or mouse** while it runs (it presses real global
  hotkeys).
- The build needs CMake (and LLVM for whisper) on `PATH`, like any full build.
- Plug in a microphone: PER-007 runs a real session (mic and system audio capture).
- Put the panel on a 1920×1080 display for PER-008; the report says what resolution it saw.
- Plugged in, balanced or best-performance power mode, nothing heavy in the background.

## How each number is taken

The app is a **release** build with the `perf` cargo feature, started with `VEILR_PERF=1`.
The feature only adds the marks below, the mock settings seeding (mock provider on both
tiers, cloud STT mock so no whisper model loads), and a 2,000-token mock answer. Shipped
builds don't have it. Marks are written to `target/perf/marks.jsonl` (code:
`src-tauri/src/perf.rs`; harness: `src-tauri/perf/`).

| Req | How |
|---|---|
| PER-001 | Process creation time (from Windows) to the overlay page's first `ai_attach`, i.e. React mounted and listening. One sample per run. Runs under WebDriver, which adds a little. |
| PER-002 | The Core logs the wall-clock time it receives each Say hotkey. The harness watches the Response region with a `MutationObserver` and takes the time at the second animation frame after the first change, i.e. after it was painted. 10 presses; pass on p95. |
| PER-006 | Private working set ("Memory" in Task Manager) of `veilr.exe` plus all its child processes (WebView2), 10 s after start-up, overlay shown, no session. |
| PER-007 | CPU time of the same processes over 30 s of a running session (mic and system audio capture, VAD, mock cloud STT), as a share of all logical cores. |
| PER-008 | Time for the Assist path to capture and encode its screenshot (default options: JPEG, longest side 1920), measured in the Core around the capture. 10 Assist presses; pass on p95. |
| PER-009 | A `requestAnimationFrame` loop in the page records every frame while the 2,000-token answer streams (about 250 tokens/s, 4 tokens per delta) and renders with Markdown and code highlighting. A frame counts as dropped when its gap is over 1.5× the median gap, so it works on 60 Hz and 120 Hz displays. Pass needs 0 dropped. |

Not covered: PER-003 and PER-004 need live provider keys, PER-005 and the local-STT half of
PER-007 need a whisper model. Measure those after the join with `veilr-dev` and real keys.

## Soak run (A3 exit)

```powershell
pnpm perf:soak                              # 30 minutes
$env:VEILR_SOAK_MINUTES = "2"; pnpm perf:soak   # quick check
```

Same perf build, but local whisper (`base.en-q5`) stays on (`VEILR_PERF_STT=local`). The
model comes from the fixture tests' download (`target/whisper-models`); run
`cargo test -p veilr-stt-local --features whisper-fixture-tests --release` once first.
`jfk.wav` loops through the **speakers**, so system audio ("Them") hears it through
loopback and the microphone ("You") hears it from the room: speakers on, mic unmuted, no
headphones. Writes `target/perf/soak.md` with per-minute finals per channel, memory and CPU,
PER-005 from in-app marks (end of utterance to final segment) and the local half of PER-007.

### 2 December 2026, 2-minute runs (same machine)

| Build | Them finals/min | You finals | PER-005 Them p50 / p95 | CPU avg |
|---|---|---|---|---|
| Before the whisper changes | 11–12 | 18 | 4880 / 7248 ms (**fail**) | 71.8 % (**fail**) |
| Finals first, smaller partial window | 8 | 0 (mic heard nothing; setup to be checked) | 2390 / 6176 ms | 39.1 % |

Fixes in `veilr-stt-local`: a waiting final aborts a running partial and blocks new ones,
and partials encode only their audio (at least about 10 s) instead of the full 30 s window.
The 30-minute two-channel run is still to be done by a maintainer with a working mic.

## Results
Paste each run's `target/perf/report.md` table here, newest first. Don't overwrite old runs.

### 2 December 2026: i7-1255U laptop, 12 logical cores, 16 GB RAM, Windows 11 26H2 (26300), 1920×1080 at 60 Hz

Release build with `perf` at A5-05, WebView2 158.

| Req | What | Target | Measured | Result |
|---|---|---|---|---|
| PER-001 | Cold start to overlay ready | ≤ 2000 ms | 916 ms (1682 ms on the first run after the build, cold disk cache) | pass |
| PER-002 | Hotkey to visible panel reaction | ≤ 100 ms | p50 15 ms, p95 56 ms (10 presses) | pass |
| PER-006 | Idle memory, overlay shown, cloud STT | ≤ 200 MB | 117 MB across 8 processes | pass |
| PER-007 | CPU while listening, cloud STT | ≤ 5 % | 0.28 % (30 s) | pass |
| PER-008 | Screenshot capture + encode | ≤ 300 ms | p50 125 ms, p95 145 ms (10 shots) | pass |
| PER-009 | Streaming render, 2,000 tokens | 60 fps, 0 dropped | 60.0 fps, 0 dropped of 504 frames, worst gap 17 ms | pass |

The first run reported 474 MB for PER-006: the process-tree walk had picked up an unrelated
`postgres` tree whose parent id had been reused by a WebView2 process. The walk now requires
each child to be younger than its parent.