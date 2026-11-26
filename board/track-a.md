# Veilr board: Track A: Native & Shell

Coordinator board for **Track A** only. Track A and Track B run in parallel and **never depend on each other**, so this board can be handed to its own coordinator.

**Scope:** Everything that touches Windows or the Tauri runtime: the app shell, overlay window, capture exclusion, hotkeys, tray, audio capture, VAD, local whisper, screen capture, the overlay UI, all Tauri commands, packaging and release.

**Independence rule:** Never depends on Track B crates. All AI, session, settings and storage calls go to the mocks in `veilr-contract` (feature `mock`) through `src-tauri/src/app_state.rs`.

**Before starting:** Phase 0 (shared contract crate `veilr-contract`, mocks, UI scaffold, CI) must be merged to `main`. After that, nothing on this board waits on the other track.

**GitHub:** issues labelled [`track-a`](https://github.com/yawdeals1/veilr/issues?q=label%3Atrack-a) · [milestones](https://github.com/yawdeals1/veilr/milestones)

## How to run this board

1. Work on branch `track-a` (or `track-a/<task-id>`). Agents read `AGENTS.md` first.
2. Milestones run in order. Inside a milestone, tasks run top to bottom unless noted.
3. A milestone is done when its exit criteria pass. Close its GitHub milestone and tick it below.
4. Only touch the paths this track owns:

   - `src-tauri/`
   - `crates/veilr-audio/`
   - `crates/veilr-stt-local/`
   - `crates/veilr-screen/`
   - `src/windows/overlay/`
   - `src/lib/ipc-mock/overlay.ts`
   - `.github/workflows/release.yml`
   - `docs/testing/`
   - `docs/decisions/`

## Progress

- [ ] **A1** Overlay spike and app shell (10 issues)
- [ ] **A2** Audio capture (8 issues)
- [ ] **A3** VAD, local STT and audio pipeline (6 issues)
- [ ] **A4** Overlay UI, screen capture and commands (12 issues)
- [ ] **A5** Packaging, release and verification (8 issues)

Total: 5 milestones, 44 issues.

## A1: Overlay spike and app shell

**Exit criteria:** Overlay is not visible in OBS (Display Capture and Window Capture) and Windows Snipping Tool; click-through and hotkeys work while hidden; tray works.

| Issue | Task | Size | Requirements |
|---|---|---|---|
| [#1](https://github.com/yawdeals1/veilr/issues/1) | **A1-01** Window configuration for overlay, settings, library, onboarding | S | OVL-001, OVL-006, SRS §5.1 |
| [#2](https://github.com/yawdeals1/veilr/issues/2) | **A1-02** Capture exclusion with WDA_EXCLUDEFROMCAPTURE and fallback | M | OVL-002, OVL-003, SRS-B3, SRS A.1 |
| [#3](https://github.com/yawdeals1/veilr/issues/3) | **A1-03** No-activate overlay (WS_EX_NOACTIVATE) | S | OVL-005 |
| [#4](https://github.com/yawdeals1/veilr/issues/4) | **A1-04** Click-through mode | S | OVL-004, F-OV-03 |
| [#5](https://github.com/yawdeals1/veilr/issues/5) | **A1-05** Move overlay by hotkey | S | OVL-007 |
| [#6](https://github.com/yawdeals1/veilr/issues/6) | **A1-06** Single instance | S | OVL-012 |
| [#7](https://github.com/yawdeals1/veilr/issues/7) | **A1-07** System tray menu | S | OVL-011 |
| [#8](https://github.com/yawdeals1/veilr/issues/8) | **A1-08** Global hotkeys with default bindings | M | HKY-001, HKY-003, HKY-004 |
| [#9](https://github.com/yawdeals1/veilr/issues/9) | **A1-09** Spike: xcap vs windows-capture | S | SRS-B2 |
| [#10](https://github.com/yawdeals1/veilr/issues/10) | **A1-10** Start the capture matrix | S | SRS §10.1 manual |

- [ ] **A1-01 Window configuration for overlay, settings, library, onboarding**
  - What: Configure the overlay window (transparent, no decorations, always on top, skip taskbar, no shadow, 420x560, min 320x200) and the settings, library and onboarding windows. Closing the overlay hides it instead of destroying it.
  - Done when: All four windows open from the app; overlay has no taskbar entry; hide/show keeps state and scroll position.
- [ ] **A1-02 Capture exclusion with WDA_EXCLUDEFROMCAPTURE and fallback**
  - What: Spike Tauri `contentProtected` vs a direct `SetWindowDisplayAffinity` call and record findings in `docs/decisions/wda.md`. Implement `exclude_from_capture` with `WDA_MONITOR` fallback that emits a user warning. Re-apply after any native window recreate. Apply to every window that can appear during a call.
  - Done when: Overlay is absent from OBS and Snipping Tool captures; forced failure path shows the warning banner; decision doc written.
- [ ] **A1-03 No-activate overlay (WS_EX_NOACTIVATE)**
  - What: Show the overlay without stealing keyboard focus; only take focus for Ask anything.
  - Done when: Showing the panel via hotkey leaves focus in the previous app; Ask hotkey focuses the input.
- [ ] **A1-04 Click-through mode**
  - What: Toggle click-through with `set_ignore_cursor_events`; emit `state://overlay` so the header shows the indicator.
  - Done when: Clicks pass to windows behind the panel while on; hotkeys still work; indicator visible.
- [ ] **A1-05 Move overlay by hotkey**
  - What: Ctrl+Arrow moves 40 px, Ctrl+Shift+Arrow 10 px, clamped to the current monitor's work area.
  - Done when: Panel cannot be moved off the work area; step sizes are correct.
- [ ] **A1-06 Single instance**
  - What: Use the single-instance plugin so a second launch focuses the existing instance.
  - Done when: Launching twice leaves one process and shows the existing overlay.
- [ ] **A1-07 System tray menu**
  - What: Tray icon with Show/Hide, Start/End session, Settings, Session library, Quit. Session items call the `SessionService` mock.
  - Done when: Every tray item works; Start/End toggles label based on mock session state.
- [ ] **A1-08 Global hotkeys with default bindings**
  - What: Register every PRD §7.2 default from `Settings` (via the `SettingsService` mock). Dispatch actions in the Core (not the UI) and emit `hotkey://action`. AI hotkeys call the `Assistant` mock. When no provider is configured, show the panel with a setup prompt.
  - Done when: All default hotkeys fire while the panel is hidden or click-through; not-configured path shows the setup prompt.
- [ ] **A1-09 Spike: xcap vs windows-capture**
  - What: Compare 1080p capture timing and two-monitor reliability. Record the choice in `docs/decisions/screen-capture.md`.
  - Done when: Decision doc with numbers and a chosen crate (license checked against CON-05).
- [ ] **A1-10 Start the capture matrix**
  - What: Create `docs/testing/capture-matrix.md` with the test procedure and results for OBS and Snipping Tool.
  - Done when: Matrix file exists with dated OBS and Snipping Tool results.

## A2: Audio capture

**Exit criteria:** Both channels captured cleanly for 30 minutes, timestamps aligned with wall clock (gap-filled), levels shown, device unplug/replug survives. Debug-only WAV dump proves quality.

| Issue | Task | Size | Requirements |
|---|---|---|---|
| [#11](https://github.com/yawdeals1/veilr/issues/11) | **A2-01** Microphone capture into lock-free ring buffer | M | AUD-001, AUD-004 |
| [#12](https://github.com/yawdeals1/veilr/issues/12) | **A2-02** WASAPI loopback capture with silence gap-fill | M | AUD-002, SRS A.2 |
| [#13](https://github.com/yawdeals1/veilr/issues/13) | **A2-03** Downmix and resample to 16 kHz mono f32 | S | AUD-003 |
| [#14](https://github.com/yawdeals1/veilr/issues/14) | **A2-04** Per-channel RMS level events at 10 Hz | S | AUD-006 |
| [#15](https://github.com/yawdeals1/veilr/issues/15) | **A2-05** Device listing, selection and per-channel enable | S | AUD-008, F-AU-07 |
| [#16](https://github.com/yawdeals1/veilr/issues/16) | **A2-06** Default-device change and device loss recovery | M | AUD-005, REL-002 |
| [#17](https://github.com/yawdeals1/veilr/issues/17) | **A2-07** Pause and resume listening | S | AUD-007, F-AU-08 |
| [#18](https://github.com/yawdeals1/veilr/issues/18) | **A2-08** Dev-only WAV dump feature | S | AUD-009 |

- [ ] **A2-01 Microphone capture into lock-free ring buffer**
  - What: In `veilr-audio`, capture the selected mic (default: Windows default communications device) with `cpal` WASAPI shared mode. The callback pushes into a `ringbuf` holding at least 2 s and never allocates, locks, logs or blocks.
  - Done when: Mic frames flow into the buffer; callback code reviewed for no alloc/lock/log.
- [ ] **A2-02 WASAPI loopback capture with silence gap-fill**
  - What: Capture system audio from the selected render endpoint with WASAPI loopback (`wasapi` crate). When nothing is playing, fill timeline gaps with silence so timestamps match wall-clock time.
  - Done when: Loopback records meeting audio; a 60 s gap with no playback keeps timestamps aligned.
- [ ] **A2-03 Downmix and resample to 16 kHz mono f32**
  - What: One worker task per channel reads the ring buffer, downmixes and resamples with `rubato`.
  - Done when: Output is 16 kHz mono f32 for 44.1 and 48 kHz inputs (unit test).
- [ ] **A2-04 Per-channel RMS level events at 10 Hz**
  - What: Compute RMS per channel and emit `audio://levels` at 10 Hz.
  - Done when: Level events arrive at about 10 Hz and track speech.
- [ ] **A2-05 Device listing, selection and per-channel enable**
  - What: Implement `devices_list`, honour mic/output device ids from settings, and allow each channel to be enabled or disabled.
  - Done when: Switching device in settings switches capture; 'Them only' mode works.
- [ ] **A2-06 Default-device change and device loss recovery**
  - What: Detect default-device changes and restart the affected stream within 2 s without ending the session. On device loss show 'disconnected' for that channel and recover when a device returns.
  - Done when: Plug/unplug headphones during capture: no crash, recovers within 2 s.
- [ ] **A2-07 Pause and resume listening**
  - What: Stop feeding STT for both channels (streams may stay open) and update the header within 200 ms.
  - Done when: Pause hotkey stops transcript growth; header updates within 200 ms.
- [ ] **A2-08 Dev-only WAV dump feature**
  - What: Add a `debug-wav` cargo feature (off in release) that writes both channels to WAV for quality checks. Release builds never write audio.
  - Done when: WAVs written only with the feature on; release build has no audio file writes.

## A3: VAD, local STT and audio pipeline

**Exit criteria:** A 30-minute two-channel call produces a live local transcript in the overlay (via the `TranscriptSink` mock); PER-005 met with `base.en-q5`.

| Issue | Task | Size | Requirements |
|---|---|---|---|
| [#19](https://github.com/yawdeals1/veilr/issues/19) | **A3-01** Spike: Silero vs WebRTC VAD | S | SRS-B1 |
| [#20](https://github.com/yawdeals1/veilr/issues/20) | **A3-02** Voice activity detection per channel | M | VAD-001, VAD-002, VAD-003, F-AU-09 |
| [#21](https://github.com/yawdeals1/veilr/issues/21) | **A3-03** Local whisper engine (whisper-rs) | M | STT-001, BLD-002 |
| [#22](https://github.com/yawdeals1/veilr/issues/22) | **A3-04** Whisper model manager and downloads | M | STT-002, STT-003, SEC-006, LIC-003, F-AU-10 |
| [#23](https://github.com/yawdeals1/veilr/issues/23) | **A3-05** Audio-to-transcript pipeline and STT engine registry | M | STT-007, STT-008, TRN-003 |
| [#24](https://github.com/yawdeals1/veilr/issues/24) | **A3-06** Whisper fixture tests | S | SRS §10.1 STT |

- [ ] **A3-01 Spike: Silero vs WebRTC VAD**
  - What: Compare accuracy on a fixture, CPU use, binary size and license. Default pick is Silero if license is OK and CPU stays under 3%. Record in `docs/decisions/vad.md`.
  - Done when: Decision doc with measurements and the chosen crate.
- [ ] **A3-02 Voice activity detection per channel**
  - What: 300 ms pre-roll, 500 ms post-roll, finalise after 700 ms silence (configurable 300 to 2000 ms) or 15 s of speech. Emit `SttInput::UtteranceEnd`. Fall back to fixed 5 s windows with 0.5 s overlap when VAD is off.
  - Done when: Unit tests on fixtures for endpointing and fallback windows.
- [ ] **A3-03 Local whisper engine (whisper-rs)**
  - What: In `veilr-stt-local`, implement `SttEngine` over `whisper-rs` on CPU with thread count default physical cores minus 1, inference in `spawn_blocking`, AVX2 static build.
  - Done when: Engine transcribes a fixture WAV; async runtime never blocks.
- [ ] **A3-04 Whisper model manager and downloads**
  - What: Manifest with ids, URLs, sizes, SHA-256 and license links for tiny.en, base.en, small.en, base, small (+q5/q8). Download into the models folder with resume, `model://download` progress events, checksum verify before load, and delete.
  - Done when: Interrupted download resumes; corrupted file is rejected; delete works.
- [ ] **A3-05 Audio-to-transcript pipeline and STT engine registry**
  - What: In `src-tauri`, wire per channel: audio → VAD → `engine.start()`. Engines come from a registry keyed by `SttEngineId` (register whisper plus `MockSttEngine` for cloud ids). Send partials/finals to `transcript://segment` and the `TranscriptSink` mock; send engine errors to `stt://status`.
  - Done when: Live two-channel transcript appears in the overlay with You/Them labels.
- [ ] **A3-06 Whisper fixture tests**
  - What: Feature-gated tests that run whisper on short WAV fixtures.
  - Done when: `cargo test -p veilr-stt-local --features model-tests` passes with a downloaded model.

## A4: Overlay UI, screen capture and commands

**Exit criteria:** With mocks, every mode streams into the overlay at 60 fps, cancel works within 200 ms, screenshots reach `Assistant`, capture test reports pass/fail, every SRS §5.2.1 command exists.

| Issue | Task | Size | Requirements |
|---|---|---|---|
| [#25](https://github.com/yawdeals1/veilr/issues/25) | **A4-01** Overlay layout and header states | M | USA-004, PRD §7.1, PRD §7.4 |
| [#26](https://github.com/yawdeals1/veilr/issues/26) | **A4-02** Streaming Markdown renderer | M | F-AI-05, PER-009, SEC-005, SRS A.4 |
| [#27](https://github.com/yawdeals1/veilr/issues/27) | **A4-03** Response chrome: mode, tier, model, copy, retry, cancel | S | MOD-007, F-AI-07, F-AI-08 |
| [#28](https://github.com/yawdeals1/veilr/issues/28) | **A4-04** Transcript view | S | STT-008, F-AU-03 |
| [#29](https://github.com/yawdeals1/veilr/issues/29) | **A4-05** Ask flow and follow-up input | S | MOD-003, MOD-006 |
| [#30](https://github.com/yawdeals1/veilr/issues/30) | **A4-06** Screen capture crate (ScreenSource) | M | SCR-001, SCR-002, SCR-003, SCR-004, SCR-005, PER-008 |
| [#31](https://github.com/yawdeals1/veilr/issues/31) | **A4-07** Capture test tool | S | OVL-010, F-OV-07 |
| [#32](https://github.com/yawdeals1/veilr/issues/32) | **A4-08** All Tauri commands and IPC adapters | M | LLM-003, SRS §5.2 |
| [#33](https://github.com/yawdeals1/veilr/issues/33) | **A4-09** Per-window capabilities and CSP | S | SEC-001, SEC-002 |
| [#34](https://github.com/yawdeals1/veilr/issues/34) | **A4-10** Hotkey rebinding backend | S | HKY-002, F-PR-05 |
| [#35](https://github.com/yawdeals1/veilr/issues/35) | **A4-11** Per-monitor persistence, opacity and font size | S | OVL-008, OVL-009, USA-003, F-OV-05, F-OV-06 |
| [#36](https://github.com/yawdeals1/veilr/issues/36) | **A4-12** Light and dark theme for overlay | S | F-OV-08 (P2) |

- [ ] **A4-01 Overlay layout and header states**
  - What: Header (listening per channel, session, tier, click-through, Go usage badge slot), response area, collapsible transcript, action bar, Ask input. Compact and expanded layouts.
  - Done when: Layout matches PRD §7.1; every required state is visible in the header.
- [ ] **A4-02 Streaming Markdown renderer**
  - What: Buffer deltas in a ref, flush once per `requestAnimationFrame`, render with `react-markdown` + `rehype-sanitize` + shiki, auto-scroll only when already at the bottom.
  - Done when: Vitest renders a 2,000-token stream; no raw HTML executes; 60 fps in manual check.
- [ ] **A4-03 Response chrome: mode, tier, model, copy, retry, cancel**
  - What: Show mode, tier and model name per response, copy button and hotkey, Retry on error, cancel with Esc / Ctrl+Shift+X.
  - Done when: Cancel stops the mock stream within 200 ms; copy puts text on the clipboard.
- [ ] **A4-04 Transcript view**
  - What: You/Them labels, muted partials replaced by finals, echo-marked lines dimmed.
  - Done when: Partial → final replacement works without flicker.
- [ ] **A4-05 Ask flow and follow-up input**
  - What: Ask input with screen/transcript toggles; follow-up input keeps the thread id.
  - Done when: Follow-up request carries the same `thread_id` (checked against the mock).
- [ ] **A4-06 Screen capture crate (ScreenSource)**
  - What: In `veilr-screen`, capture the overlay's monitor (or a chosen one), downscale to 1920 px max side, JPEG 85 or PNG for Code, memory only. Implement `ScreenSource`. Queue up to 4 shots for Code.
  - Done when: 1080p capture+encode under 300 ms; overlay absent from captures.
- [ ] **A4-07 Capture test tool**
  - What: Render a marker colour in the panel, capture, check the overlay rectangle, return thumbnail and pass/fail.
  - Done when: `capture_test` returns pass on a supported system and fail when exclusion is disabled.
- [ ] **A4-08 All Tauri commands and IPC adapters**
  - What: Implement every SRS §5.2.1 command as a thin wrapper over `app_state` services. `ResponseSink` over `ipc::Channel<ResponseEvent>`; `EventSink` over `app.emit`.
  - Done when: Every command in SRS §5.2.1 is callable from the UI and returns mock data.
- [ ] **A4-09 Per-window capabilities and CSP**
  - What: Grant each window only the commands it needs (overlay cannot call `data_wipe`), CSP blocks remote scripts, external links open in the default browser.
  - Done when: Calling a disallowed command from the overlay fails; remote script blocked.
- [ ] **A4-10 Hotkey rebinding backend**
  - What: Validate bindings, detect conflicts between Veilr hotkeys, report OS registration failures in plain language, re-register live on settings change.
  - Done when: Rebinding takes effect without restart; conflict and OS errors are reported.
- [ ] **A4-11 Per-monitor persistence, opacity and font size**
  - What: Persist position, size, layout and opacity per monitor (via `SettingsService`), fall back to top-right of primary. Opacity 40 to 100%, font size 12 to 20 px.
  - Done when: Restart restores placement per monitor; missing monitor falls back correctly.
- [ ] **A4-12 Light and dark theme for overlay**
  - What: Theme tokens for both modes on the overlay.
  - Done when: Theme switch works and text meets WCAG AA at 100% opacity.

## A5: Packaging, release and verification

**Exit criteria:** A tagged build produces an NSIS installer under 25 MB plus checksums on GitHub Releases; E2E suite runs; perf harness reports PER numbers.

| Issue | Task | Size | Requirements |
|---|---|---|---|
| [#37](https://github.com/yawdeals1/veilr/issues/37) | **A5-01** NSIS installer and size check | S | BLD-001, BLD-006 |
| [#38](https://github.com/yawdeals1/veilr/issues/38) | **A5-02** Release workflow | S | BLD-004 |
| [#39](https://github.com/yawdeals1/veilr/issues/39) | **A5-03** Logging and panic hook | S | SET-003, REL-004, SRS §6.1 |
| [#40](https://github.com/yawdeals1/veilr/issues/40) | **A5-04** E2E tests with tauri-driver | M | SRS §10.1 E2E |
| [#41](https://github.com/yawdeals1/veilr/issues/41) | **A5-05** Performance harness | M | PER-001, PER-002, PER-006, PER-007, PER-008, PER-009 |
| [#42](https://github.com/yawdeals1/veilr/issues/42) | **A5-06** Launch at Windows startup | S | F-PR-06 (P2) |
| [#43](https://github.com/yawdeals1/veilr/issues/43) | **A5-07** Code signing application and SmartScreen docs | S | BLD-005 |
| [#44](https://github.com/yawdeals1/veilr/issues/44) | **A5-08** Complete the capture matrix | M | SRS §10.2 item 2 |

- [ ] **A5-01 NSIS installer and size check**
  - What: Installer config, WebView2 bootstrapper, icons, app id `com.veilr.app`. CI fails if the installer is over 25 MB.
  - Done when: `pnpm tauri build` produces an installer under 25 MB.
- [ ] **A5-02 Release workflow**
  - What: `release.yml`: on `v*` tag, build the installer, generate SHA-256 files and publish to GitHub Releases.
  - Done when: A test tag publishes a draft release with installer and checksums.
- [ ] **A5-03 Logging and panic hook**
  - What: Rotating logs in `%LOCALAPPDATA%\com.veilr.app\logs` (7 days, 10 MB) with the contract redaction layer. Global panic hook calls a `flush()` hook on services.
  - Done when: Logs rotate; a fake key in a log line is redacted; panic triggers flush.
- [ ] **A5-04 E2E tests with tauri-driver**
  - What: WebdriverIO + `tauri-driver`: hotkey → mock answer streams; Ask flow; click-through toggle.
  - Done when: E2E suite passes locally and in CI.
- [ ] **A5-05 Performance harness**
  - What: Tracing spans plus a script that measures the PER targets on reference hardware.
  - Done when: Script outputs a table of PER numbers.
- [ ] **A5-06 Launch at Windows startup**
  - What: Autostart toggle, off by default.
  - Done when: Toggle on → app starts at login; off by default on fresh install.
- [ ] **A5-07 Code signing application and SmartScreen docs**
  - What: Apply to SignPath Foundation; write `docs/install.md` SmartScreen instructions for unsigned builds.
  - Done when: Application submitted; install doc written.
- [ ] **A5-08 Complete the capture matrix**
  - What: Test OBS, Snipping Tool, Teams, Google Meet (Chrome), Zoom (each capture mode), Discord and record results.
  - Done when: Matrix has a dated result for every app and mode.
