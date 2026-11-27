# Veilr: Implementation Plan

| Field | Value |
|---|---|
| Version | 1.0 |
| Date | 26 November 2026 |
| Sources | `Veilr_PRD.md` v1.1, `Veilr_SRS.md` v1.1 (these stay the source of truth for *what* to build; this file covers *how and in what order*) |
| Build model | One developer driving coding agents, on **two parallel tracks (A and B)** that do not depend on each other |

---

## 1. How the parallel split works

The goal: two coding agents (or two worktrees) can work at the same time, from the first day after Phase 0 to the final join, and **neither ever waits on the other**.

That is possible because of three rules:

1. **A shared contract, frozen up front.** Phase 0 creates one small crate, `crates/veilr-contract`, holding every type and trait the two tracks pass to each other (segments, STT trait, LLM-facing services, IPC DTOs, settings struct, events). Both tracks code against it. Neither track imports the other's crates.
2. **Mocks for everything across the line.** The contract crate ships `mock` implementations (feature `mock`) of every service. Track A runs the whole app against mock AI/session services. Track B runs its UI windows in a browser against a mock IPC layer, and tests its services with a dev CLI. Nobody needs the other side to be finished.
3. **Directory ownership.** Every folder belongs to exactly one track (section 3). An agent never edits a folder owned by the other track, so the two branches merge without conflicts.

```
            Phase 0 (shared, 1 session)
         contract + mocks + scaffold + CI
                 /                \
   Track A: Native & Shell     Track B: Intelligence & Data
   A1 → A2 → A3 → A4 → A5      B1 → B2 → B3 → B4 → B5 → B6
                 \                /
          J: Join, acceptance test, v1.0.0
```

Only **Phase 0** (before the fork) and **J** (the join) touch both sides. Everything in between runs in parallel.

Each track has its own coordinator board, generated from the same task list as the GitHub issues: [`board/track-a.md`](board/track-a.md) and [`board/track-b.md`](board/track-b.md). Every task ID (for example `A2-02`) is one GitHub issue, labelled `track-a` or `track-b`, under a milestone with the same ID.

### 1.1 The split in one sentence

- **Track A (Native & Shell)** owns anything that touches Windows or the Tauri runtime: the app shell, overlay window, capture exclusion, hotkeys, tray, audio capture, VAD, local whisper, screen capture, the overlay UI, all Tauri commands, packaging and release.
- **Track B (Intelligence & Data)** owns anything that is pure logic, network or storage: LLM providers (including OpenCode Go), cloud STT, context building and prompts, personal context, SQLite, sessions, recovery, notes, settings and secrets, plus the Settings, Library and Onboarding windows.

Track B crates **never depend on `tauri`**. They talk to the outside world only through contract traits (`EventSink`, `ScreenSource`, `ResponseSink`) that Track A implements.

### 1.2 Working setup

```powershell
git init; git add -A; git commit -m "Phase 0"        # once, after Phase 0
git branch track-a; git branch track-b
git worktree add ..\veilr-a track-a
git worktree add ..\veilr-b track-b
```

Run one agent in `..\veilr-a` and another in `..\veilr-b`. Each agent reads `AGENTS.md`, finds its track from the branch name, and picks the next unchecked task for its track in this file.

You can merge either branch into `main` at any time (ownership means no conflicts). Merging often is good. It just isn't *required* for either track to make progress.

---

## 2. Decisions on open questions

Recommended defaults for PRD §13 and SRS Appendix B. Change any of these by editing this table. Agents treat it as settled.

| # | Question | Decision | Why | Owner / when |
|---|---|---|---|---|
| PRD-1 | Auto-suggest when the other person stops talking? | **No for v1.** Everything stays on-demand. Add a hidden setting stub post-v1. | Avoids surprise API spend and a distracting panel. Keeps v1 scope tight. | Settled |
| PRD-2 | Auto-start sessions on launch? | **No.** A session starts on "Start session" *or* the first listen action (as SES-001 already says). | Launching the app shouldn't silently start recording. | Settled |
| PRD-3 | Say tone | **1 to 3 short ready-to-speak sentences**, then optional bullet facts (matches CTX-007). Prompt is editable (F-AI-10, P2). | A ready-to-speak line is what you need with no time to rephrase. | B4 writes the prompt |
| PRD-4 | Bundle a tiny whisper model? | **No.** Download `base.en-q5` (or `tiny.en`) during onboarding with progress. | Keeps the installer under 25 MB (BLD-006). The model would add about 30 to 75 MB. | Settled |
| PRD-5 | Code signing for v1 | **Ship unsigned**, with SmartScreen instructions in the README. Apply to SignPath Foundation (free signing for OSS) in parallel and switch if approved. | No cost for a portfolio v1. SignPath is a real path to signed builds. | A5 |
| PRD-6 | OpenCode Go scope | **Allowed for all modes, but opt-in for non-Code modes.** Picking Go for a tier used by Say/Assist/Ask/Recap/Notes shows the OCG-010 notice and needs a click to accept. Code mode needs no opt-in. | Respects Go's coding-agent focus without blocking subscribers. | B3 |
| SRS-B1 | Silero vs WebRTC VAD | Spike in **A3**. Default pick: **Silero** (via `voice_activity_detector`) if license is OK and CPU stays under 3%; otherwise `webrtc-vad`. | Silero is more accurate on noisy meeting audio. | A3 |
| SRS-B2 | `xcap` vs `windows-capture` | Spike in **A1**. Pick by speed on 1080p and multi-monitor reliability. | | A1 |
| SRS-B3 | Tauri `contentProtected` vs direct `SetWindowDisplayAffinity` | Spike in **A1**. Use **direct WDA call** (SRS A.1) unless `contentProtected` is confirmed to set `WDA_EXCLUDEFROMCAPTURE` (not just `WDA_MONITOR`). | We need the exclude flag, not the black box. | A1 |
| SRS-B4 | Deepgram: one multichannel socket vs two | Start with **two connections** (simplest, matches STT trait per channel). Revisit only if cost or rate limits are a problem. | | B3 |
| SRS-B5 | Ship tiny whisper in installer | Same as PRD-4: **no**. | | Settled |
| SRS-B6 | OpenCode Go `/v1/usage` shape, free/vision flags | Confirm with a live Go key in **B3**, record fixtures, update parser. | | B3 |
| SRS-B7 | Go native Anthropic/Gemini paths | **Use Chat Completions only for v1.** Note native paths as a post-v1 option. | One code path, reuses `openai_compat`. | Settled |

Other choices made in this plan:

- **Cargo workspace with several crates** instead of one `src-tauri` crate with modules (SRS §3.3). The module names stay the same, they just live in separate crates. This is what makes ownership clean, and it also speeds up builds and tests. SRS §3.3 is updated by this plan.
- **TS types generated with `ts-rs`** from the contract crate (not `tauri-specta`), so Track B can generate bindings without the Tauri app.
- **STT input carries utterance markers.** `SttStream::audio_tx` sends `SttInput::{Frame, UtteranceEnd}` instead of bare `AudioFrame`, so utterance-based cloud engines (OpenAI, Groq, Gemini) know where VAD cut. Small change from SRS §4.5.1.
- **Package manager: pnpm.** **Styling: Tailwind.** **Markdown:** `react-markdown` + `rehype-sanitize` + `shiki`.

---

## 3. Repository layout and ownership

```
veilr/
  Cargo.toml                    # workspace                          [P0]
  package.json, vite.config.ts  # UI scaffold                        [P0]
  .github/workflows/ci.yml      # fmt, clippy, test, deny, lint      [P0]
  .github/workflows/release.yml #                                    [A]
  deny.toml, LICENSE            #                                    [P0]
  AGENTS.md, CLAUDE.md, plan.md #                                    [P0, both may tick boxes in plan.md]
  docs/
    testing/capture-matrix.md   #                                    [A]
    providers.md                #                                    [B]

  crates/
    veilr-contract/             # shared types, traits, mocks, redaction   [P0, frozen]
    veilr-audio/                # mic, loopback, ringbuf, resample, VAD     [A]
    veilr-stt-local/            # whisper-rs engine, model manager          [A]
    veilr-screen/               # screen capture, downscale, encode         [A]
    veilr-llm/                  # LlmProvider, adapters, SSE, OpenCode Go   [B]
    veilr-stt-cloud/            # Deepgram, OpenAI, Groq, Gemini STT        [B]
    veilr-context/              # context builder, prompts, budgets,
                                #   personal parse/chunk/BM25, assistant    [B]
    veilr-store/                # SQLite, migrations, FTS, settings,
                                #   secrets, sessions, recovery, notes      [B]
    veilr-dev/                  # dev CLI to run B services without Tauri   [B]

  src-tauri/                    # app shell, window manager, hotkeys, tray,
                                #   audio pipeline, commands, capabilities  [A]

  src/                          # React UI
    lib/ipc.ts                  # typed invoke/listen wrappers             [P0, frozen]
    lib/ipc-mock.ts             # mock backend for browser dev             [P0, both may extend their own handlers]
    lib/bindings/               # generated by ts-rs, never hand-edited    [P0]
    components/ui/              # shared primitives (button, input, card)  [P0, frozen]
    windows/overlay/            #                                          [A]
    windows/settings/           #                                          [B]
    windows/library/            #                                          [B]
    windows/onboarding/         #                                          [B]
```

**Frozen** means: only changed through the contract-change rule in section 4.3.

`ipc-mock.ts` is split into `src/lib/ipc-mock/overlay.ts` (A) and `src/lib/ipc-mock/data.ts` (B) so each track extends its own file.

---

## 4. Phase 0: Shared foundation (do first, before forking)

One focused session. Nothing else starts until this is merged. Size: M.

| ID | Task | Done when |
|---|---|---|
| P0-01 | `git init`, MIT `LICENSE`, `.gitignore`, root Cargo workspace (`members = ["src-tauri", "crates/*"]`), Rust edition 2021, `rust-toolchain.toml` (stable). | `cargo check --workspace` passes. |
| P0-02 | Empty crates for every folder in section 3, each with `lib.rs` and a doc comment saying which track owns it. `src-tauri` is a minimal Tauri 2 app that opens one blank window. | `cargo build --workspace` passes; `pnpm tauri dev` opens a window. |
| P0-03 | **`veilr-contract` types** (section 4.1). All derive `Serialize`, `Deserialize`, `Clone`, `Debug`, `ts_rs::TS`. | Compiles; `cargo test -p veilr-contract` exports TS into `src/lib/bindings/`. |
| P0-04 | **`veilr-contract` traits** (section 4.2). | Compiles, doc comments on every item. |
| P0-05 | **Mocks** behind feature `mock`: `MockAssistant` (streams lorem ipsum deltas with realistic timing, honours cancel), `MockSessionService` (in-memory), `MockSettingsService`, `MockSecretsService`, `MockProviderService`, `MockPersonalService`, `MockSttEngine` (emits scripted partial/final segments), `MockScreenSource` (returns a generated test image), `NullEventSink`. | Unit test drives each mock once. |
| P0-06 | `redact.rs`: `redact(&str) -> Cow<str>` masking API-key-like patterns (`sk-...`, `sk-ant-...`, long base64/hex tokens) and `Authorization` / `x-api-key` / `api-key` header values (SET-003). Plus a `tracing` layer helper that uses it. | Table-driven tests pass. |
| P0-07 | UI scaffold: Vite + React + TS + Tailwind, ESLint + Prettier, Vitest. Four entry pages (overlay, settings, library, onboarding). `ipc.ts` with typed wrappers for every command/event in SRS §5.2, switching to `ipc-mock` when `window.__TAURI_INTERNALS__` is missing. `components/ui/` with Button, Input, Toggle, Select, Card, Tabs, Badge. | `pnpm dev` serves all four pages in a browser with mock data. `pnpm lint && pnpm test` pass. |
| P0-08 | CI (`windows-latest`): `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo deny check` (licenses per CON-05), `pnpm lint`, `pnpm test`, JS license check (`license-checker-rseidelsohn` or similar). | Green on first push. |
| P0-09 | `AGENTS.md`, `CLAUDE.md` (already written), `docs/` folder. | Present. |

### 4.1 Contract types (P0-03)

Taken from SRS §4.5.1, §4.10.1, §5.2, §6.3. Names below are the ones both tracks use.

```rust
// ids.rs
pub struct SessionId(pub Uuid);   pub struct SegmentId(pub Uuid);
pub struct RequestId(pub Uuid);   pub struct ThreadId(pub Uuid);

// transcript.rs
pub enum Channel { You, Them }
pub struct Segment { id, session_id, channel, t_start_ms: u64, t_end_ms: u64,
                     text: String, engine: SttEngineId, is_echo: bool }
pub enum TranscriptEvent { Partial { channel, text, t_start_ms }, Final(Segment) }

// audio.rs
pub struct AudioFrame { pub samples: Vec<f32> /* 16 kHz mono */, pub t_ms: u64 }
pub enum SttInput { Frame(AudioFrame), UtteranceEnd { t_end_ms: u64 } }

// stt.rs
pub enum SttEngineId { WhisperLocal, Deepgram, OpenAi, Groq, Gemini }
pub struct SttConfig { language, model: Option<String>, threads: Option<u16> }
pub struct SttStream { pub audio_tx: mpsc::Sender<SttInput>, pub events_rx: mpsc::Receiver<SttEvent> }
pub enum SttEvent { Partial{..}, Final{..}, Error(UserError) }      // SRS 4.5.1

// ai.rs
pub enum Mode { Say, Assist, Ask, Recap, Code, Notes, FollowUp }
pub enum Tier { Fast, Smart }
pub struct AiRunRequest { mode, tier: Option<Tier>, text: Option<String>,
                          include_screen: Option<bool>, include_transcript: Option<bool>,
                          thread_id: Option<ThreadId>, session_id: Option<SessionId> }
pub enum ResponseEvent { Started{..}, Delta{text}, Usage{..}, Done{..}, Cancelled, Error{code, message} } // SRS 5.2.3

// errors.rs
pub enum ErrorCode { InvalidKey, RateLimited, ModelNotFound, ContentRefused, Network,
                     Server, Timeout, NotConfigured, VisionUnsupported, Device, Storage, Internal }
pub struct UserError { code: ErrorCode, message: String, action: Option<UserAction> }

// screen.rs
pub struct CaptureOpts { monitor: MonitorSel, max_side_px: u32, format: ImageFormat }
pub struct CapturedImage { bytes: Vec<u8>, mime: String, width: u32, height: u32 }

// dto.rs  (IPC payloads, SRS 5.2.1/5.2.2)
SessionSummary, SessionDetail, ListeningState, OverlayState, AudioDevices, ProviderConfig,
ModelInfo, PersonalDoc, GoUsage { five_hour, weekly, monthly: UsageWindow }, SttModelInfo,
DownloadProgress, CaptureTestResult, CoreEvent (enum of every event in SRS 5.2.2)

// settings.rs
pub struct Settings { ... }   // full shape of SRS 6.3, with Default impl = shipped defaults,
                              // #[serde(default)] on every field, schema_version: u32
```

### 4.2 Contract traits (P0-04)

```rust
#[async_trait] pub trait SttEngine: Send + Sync {                // A: whisper  B: cloud
    fn id(&self) -> SttEngineId;
    async fn start(&self, channel: Channel, cfg: SttConfig) -> Result<SttStream, UserError>;
}

#[async_trait] pub trait ScreenSource: Send + Sync {             // A implements, B consumes
    async fn capture(&self, opts: CaptureOpts) -> Result<CapturedImage, UserError>;
}

pub trait ResponseSink: Send + Sync { fn send(&self, ev: ResponseEvent); }   // A wraps tauri Channel
pub trait EventSink:    Send + Sync { fn emit(&self, ev: CoreEvent); }       // A wraps app.emit

#[async_trait] pub trait Assistant: Send + Sync {                // B implements
    async fn run(&self, req: AiRunRequest, sink: Arc<dyn ResponseSink>) -> Result<RequestId, UserError>;
    fn cancel(&self, id: RequestId);
}

#[async_trait] pub trait SessionService: Send + Sync {           // B implements
    async fn start(&self, title: Option<String>, stt: SttEngineId) -> Result<SessionSummary, UserError>;
    async fn end(&self, id: SessionId) -> Result<SessionSummary, UserError>;
    async fn active(&self) -> Option<SessionSummary>;
    async fn pending_recovery(&self) -> Vec<SessionSummary>;
    async fn resolve_recovery(&self, id: SessionId, choice: RecoveryChoice) -> Result<(), UserError>;
    async fn list(&self, query: Option<String>, limit: u32, offset: u32) -> Result<Vec<SessionSummary>, UserError>;
    async fn get(&self, id: SessionId) -> Result<SessionDetail, UserError>;
    async fn rename(&self, id: SessionId, title: String) -> Result<(), UserError>;
    async fn delete(&self, id: SessionId) -> Result<(), UserError>;
    async fn export(&self, id: SessionId, opts: ExportOpts) -> Result<PathBuf, UserError>;
    async fn wipe_all(&self, include_models: bool) -> Result<(), UserError>;
}

pub trait TranscriptSink: Send + Sync { fn push(&self, ev: TranscriptEvent); }  // B implements (persist, echo check)

#[async_trait] pub trait SettingsService: Send + Sync {          // B implements
    async fn get(&self) -> Settings;
    async fn set(&self, s: Settings) -> Result<Settings, UserError>;   // validates
    fn subscribe(&self) -> watch::Receiver<Settings>;
}
#[async_trait] pub trait SecretsService:  Send + Sync { set, delete, has, /* get is crate-private in B */ }
#[async_trait] pub trait ProviderService: Send + Sync { list, save, test, models, go_usage }
#[async_trait] pub trait PersonalService: Send + Sync { set_profile, upload, list, delete }
```

`src-tauri/src/app_state.rs` holds `Arc<dyn Trait>` for each service. During A1 to A5 they're the mocks. At **J** they're swapped for Track B's real ones. That swap is the whole join.

### 4.3 Contract-change rule

- Contract changes are rare. **Additive** changes (new enum variant, new optional field with a default, new DTO) are fine: make them in a small PR that touches only `crates/veilr-contract` and `src/lib/bindings`, merge to `main`, and both tracks pull it when convenient.
- **Breaking** changes (rename, remove, change a signature) need you, the human, to approve. Agents must stop and ask instead of making one.
- A track never blocks on a contract change: if it needs something new, it can add it locally in its own crate first and propose the contract PR alongside.

---

## 5. Track A: Native & Shell

Milestones run in order (A1 → A5). Nothing in Track A waits on Track B: all AI, session, settings and persistence calls go to the mocks in `app_state`.

Size key: S = under half a day of agent work, M = about a day, L = several days.

### A1. Overlay spike and app shell (PRD M0, part 1)

Exit: overlay is **not visible** in OBS (Display Capture and Window Capture) and Windows Snipping Tool; click-through and hotkeys work while hidden; tray works.

| ID | Task | SRS refs | Size |
|---|---|---|---|
| A1-01 | Window config: overlay (transparent, no decorations, always on top, skip taskbar, no shadow, 420x560, min 320x200), settings, library, onboarding windows. Hidden-on-close for overlay. | OVL-001, OVL-006, UI 5.1 | S |
| A1-02 | Spike `contentProtected` vs direct WDA; write findings in `docs/decisions/wda.md`. Implement `exclude_from_capture` with `WDA_MONITOR` fallback and `CoreEvent::UserError` warning. Re-apply after native window recreate. | OVL-002, OVL-003, SRS-B3 | M |
| A1-03 | `WS_EX_NOACTIVATE` + show without focus; focus only for Ask. | OVL-005 | S |
| A1-04 | Click-through via `set_ignore_cursor_events`, emits `state://overlay`. | OVL-004 | S |
| A1-05 | Move by hotkey (40 px / 10 px), clamped to the monitor work area. | OVL-007 | S |
| A1-06 | Single instance plugin (second launch focuses the first). | OVL-012 | S |
| A1-07 | Tray icon: Show/Hide, Start/End session, Settings, Library, Quit (session items call `SessionService` mock). | OVL-011 | S |
| A1-08 | Global hotkeys: register every PRD §7.2 default from `Settings` (via `SettingsService`), dispatch in Core, emit `hotkey://action`. AI hotkeys call `Assistant` mock. Not-configured path shows the setup prompt. | HKY-001, HKY-003, HKY-004 | M |
| A1-09 | Spike `xcap` vs `windows-capture` (1080p timing, 2-monitor test); write `docs/decisions/screen-capture.md`. | SRS-B2 | S |
| A1-10 | Start `docs/testing/capture-matrix.md` with OBS and Snipping Tool results. | §10.1 manual | S |

### A2. Audio capture (PRD M0, part 2)

Exit: both channels captured cleanly for 30 minutes, timestamps stay aligned with wall clock (gap-filled), levels shown, device unplug/replug survives. Debug-only WAV dump proves quality.

| ID | Task | SRS refs | Size |
|---|---|---|---|
| A2-01 | `veilr-audio`: mic capture with `cpal` (WASAPI shared, default communications device). Callback pushes into `ringbuf` (2 s+), no alloc/log/block. | AUD-001, AUD-004 | M |
| A2-02 | Loopback capture on the render endpoint (`wasapi` crate). Silence gap-fill when no packets arrive. | AUD-002, SRS A.2 | M |
| A2-03 | Worker task per channel: downmix + `rubato` resample to 16 kHz mono f32. | AUD-003 | S |
| A2-04 | RMS levels at 10 Hz → `audio://levels`. | AUD-006 | S |
| A2-05 | `devices_list`, device selection from settings, per-channel enable. | AUD-008, F-AU-07 | S |
| A2-06 | Default-device change detection, restart stream within 2 s; "disconnected" state on loss, recover on return. | AUD-005, REL-002 | M |
| A2-07 | Pause/resume (stop feeding STT, keep streams open), header state within 200 ms. | AUD-007 | S |
| A2-08 | `debug-wav` cargo feature (off in release) that writes both channels to WAV for testing. Release builds never write audio. | AUD-009 | S |

### A3. VAD, local STT and the audio pipeline (PRD M1, local half)

Exit: a 30-minute two-channel call produces a live local transcript in the overlay (via `TranscriptSink` mock); PER-005 met with `base.en-q5`.

| ID | Task | SRS refs | Size |
|---|---|---|---|
| A3-01 | VAD spike (Silero vs WebRTC: accuracy on a fixture, CPU, binary size, license). Record in `docs/decisions/vad.md`. | SRS-B1 | S |
| A3-02 | VAD per channel: 300 ms pre-roll, 500 ms post-roll, finalise on 700 ms silence (configurable) or 15 s. Emits `SttInput::UtteranceEnd`. Fixed 5 s / 0.5 s overlap fallback when VAD off. | VAD-001..003 | M |
| A3-03 | `veilr-stt-local`: `SttEngine` impl over `whisper-rs`, CPU, thread count default = physical cores − 1, `spawn_blocking`. AVX2 static build. | STT-001, BLD-002 | M |
| A3-04 | Model manager: manifest (ids, URLs, sizes, SHA-256, license links) for `tiny.en`, `base.en`, `small.en`, `base`, `small` (+q5/q8). Download with resume, progress via `model://download`, verify before load, delete. | STT-002, STT-003, SEC-006, LIC-003 | M |
| A3-05 | Pipeline in `src-tauri`: per channel `audio → VAD → engine.start()`; engines looked up in an `SttEngine` registry keyed by `SttEngineId` (A registers whisper + `MockSttEngine` for cloud ids). Partials/finals → `transcript://segment` and `TranscriptSink`. Engine errors → `stt://status` + backoff hook. | STT-007, STT-008, TRN-003 | M |
| A3-06 | Whisper fixture tests (feature-gated, short WAVs). | §10.1 STT | S |

### A4. Overlay UI, screen capture and commands (PRD M2/M4 UI side)

Exit: in the running app with mocks, every mode streams into the overlay at 60 fps, cancel works within 200 ms, screenshots go to `Assistant`, capture test reports pass/fail, every SRS §5.2.1 command exists.

| ID | Task | SRS refs | Size |
|---|---|---|---|
| A4-01 | Overlay layout per PRD §7.1: header (listening per channel, session, tier, click-through, Go usage badge slot), response area, collapsible transcript, action bar, Ask input. Compact/expanded. | USA-004, PRD 7.1/7.4 | M |
| A4-02 | Streaming renderer: deltas in a ref, flush per `requestAnimationFrame`, `react-markdown` + `rehype-sanitize` + shiki, auto-scroll only at bottom. Vitest tests with a 2,000-token stream. | F-AI-05, PER-009, SEC-005, SRS A.4 | M |
| A4-03 | Response chrome: mode, tier, model name, copy button + copy hotkey, Retry on error, cancel (Esc / Ctrl+Shift+X). | MOD-007, F-AI-07, F-AI-08 | S |
| A4-04 | Transcript view: You/Them labels, muted partials replaced by finals, echo-marked lines dimmed. | STT-008, F-AU-03 | S |
| A4-05 | Ask flow and follow-up input (thread id kept in UI state). Screen/transcript toggles. | MOD-003, MOD-006 | S |
| A4-06 | `veilr-screen`: capture monitor the overlay is on (or chosen), downscale to 1920 max side, JPEG 85 / PNG for Code, memory only. Implements `ScreenSource`. Multi-shot queue (up to 4) for Code. | SCR-001..005, PER-008 | M |
| A4-07 | Capture test: render marker colour in panel, capture, check overlay rect, return thumbnail + pass/fail. | OVL-010, F-OV-07 | S |
| A4-08 | All Tauri commands (SRS §5.2.1) as thin wrappers over `app_state` services; `ResponseSink` over `ipc::Channel<ResponseEvent>`; `EventSink` over `app.emit`. | LLM-003, §5.2 | M |
| A4-09 | Capabilities per window (overlay can't call `data_wipe`, etc.), CSP blocking remote scripts, external links to default browser. | SEC-001, SEC-002 | S |
| A4-10 | Hotkey rebinding backend: validate, detect internal conflicts, report OS registration failure in plain language, re-register live on settings change. | HKY-002, F-PR-05 | S |
| A4-11 | Per-monitor position/size/layout/opacity persistence (via `SettingsService`), fallback to top-right of primary. Opacity 40 to 100%, font size 12 to 20 px. | OVL-008, OVL-009, USA-003 | S |
| A4-12 | Light/dark theme for overlay. | F-OV-08 (P2) | S |

### A5. Packaging, release and verification tooling (PRD M5, shell side)

Exit: tagged build produces an NSIS installer under 25 MB plus checksums on GitHub Releases; E2E suite runs; perf harness reports PER numbers.

| ID | Task | SRS refs | Size |
|---|---|---|---|
| A5-01 | NSIS installer config, WebView2 bootstrapper, icons, app id `com.veilr.app`. Size check in CI (fail over 25 MB). | BLD-001, BLD-006 | S |
| A5-02 | `release.yml`: on `v*` tag build installer, SHA-256 files, publish to GitHub Releases. | BLD-004 | S |
| A5-03 | Logging setup: `tracing-appender` rotating logs in `%LOCALAPPDATA%\com.veilr.app\logs` (7 days, 10 MB), with the contract redaction layer. Global panic hook that calls a `flush()` hook on services. | SET-003, REL-004, §6.1 | S |
| A5-04 | E2E with WebdriverIO + `tauri-driver`: hotkey → mock answer streams; Ask flow; click-through toggle. | §10.1 E2E | M |
| A5-05 | Perf harness: tracing spans + script for PER-001, 002, 006, 007, 008, 009 on reference hardware. | §7.1 | M |
| A5-06 | Launch-at-startup toggle (off by default). | F-PR-06 (P2) | S |
| A5-07 | SignPath Foundation application; README SmartScreen section draft in `docs/install.md`. | BLD-005, PRD-5 | S |
| A5-08 | Fill out the capture matrix: OBS, Snipping Tool, Teams, Meet (Chrome), Zoom (each capture mode), Discord. | §10.2 item 2 | M |

---

## 6. Track B: Intelligence & Data

Milestones run in order (B1 → B6). Nothing in Track B waits on Track A. Back-end work is tested with `cargo test` and the `veilr-dev` CLI. UI work runs in a browser with `pnpm dev` against `ipc-mock`.

### B1. Storage, settings and secrets (PRD M3 foundation)

Exit: integration tests cover migrations, batched segment writes committed within 2 s, FTS search, settings round-trip with defaults for missing fields, keys in Credential Manager.

| ID | Task | SRS refs | Size |
|---|---|---|---|
| B1-01 | `veilr-store`: `rusqlite` (bundled), WAL, foreign keys, migration runner + `schema_migrations`, v1 schema from SRS §6.2 including FTS5 tables and sync triggers. | §6.2 | M |
| B1-02 | Single DB writer task over `mpsc`, batched transactions, commit within 2 s, 3 retries then persistent warning + in-memory fallback + export offer. `flush()` for the panic hook. | TRN-002, REL-001, §8 DB failure | M |
| B1-03 | `SettingsService` impl: JSON in `settings` table, schema version, validation, defaults, `watch` channel for subscribers. Migration test from a v0 fixture. | SET-001 | S |
| B1-04 | `SecretsService` impl with `keyring` (service `veilr`, account `<provider_id>`). Key read is crate-private; UI only ever gets "set / not set". | SET-002, CON-07 | S |
| B1-05 | `veilr-dev` CLI skeleton: `veilr-dev settings show`, `veilr-dev key set <provider>`. Uses a temp app data dir by default. | dev tooling | S |

### B2. LLM core (PRD M2, provider half)

Exit: OpenAI, Anthropic, Gemini, Azure and the OpenAI-compatible adapter all stream through `veilr-dev chat --provider X` against wiremock fixtures (no live keys required; one live run against a local OpenAI-compatible server); wiremock fixtures cover streaming, errors, timeouts, cancel.

| ID | Task | SRS refs | Size |
|---|---|---|---|
| B2-01 | `veilr-llm`: `LlmProvider` trait (SRS §4.10.1), `ChatRequest/ChatMessage/ChatDelta`, `reqwest` with rustls + native certs, `HTTPS_PROXY`. | LLM-002, §5.4 | S |
| B2-02 | SSE parser (`eventsource-stream`) with chunk-boundary tests. | LLM-002 | S |
| B2-03 | `openai_compat` adapter + config presets for OpenAI, Groq, DeepSeek, Cerebras, Ollama, LM Studio, OpenRouter, custom. New compat providers need config only. Plain HTTP only for localhost unless confirmed. | LLM-001, MNT-001, SEC-007 | M |
| B2-04 | `anthropic` adapter (Messages API, `x-api-key`, `anthropic-version`, image parts). | LLM-001 | M |
| B2-05 | `gemini` adapter (`streamGenerateContent?alt=sse`, inline images). | LLM-001 | M |
| B2-06 | `azure` adapter (deployment URLs, `api-key` header). | LLM-001 | S |
| B2-07 | Error mapping to `ErrorCode`, timeouts (connect 10 s, first token 30/60 s, idle 30 s), one retry on 429/5xx before first token honouring `Retry-After`. | LLM-007..009 | M |
| B2-08 | Cancellation via `CancellationToken`, stream dropped within 200 ms (test with a slow mock server). | LLM-004 | S |
| B2-09 | `test()` and `list_models()` per adapter; manual model entry fallback. `ProviderService` impl. | LLM-011, F-PR-03, F-PR-04 | S |
| B2-10 | Contract tests with `wiremock` and recorded fixtures for every adapter. `docs/providers.md`. | §10.1 | M |

### B3. OpenCode Go and cloud STT (PRD M1 cloud half, M2/M4 providers)

Exit: Go adapter passes header/usage fixture tests and works with a live key in `veilr-dev`; Deepgram streams a WAV fixture to text through a mock WebSocket server and live; OpenAI/Groq/Gemini STT transcribe utterances.

| ID | Task | SRS refs | Size |
|---|---|---|---|
| B3-01 | `opencode_go.rs` wrapping `openai_compat`: base URL and paths as constants, Bearer auth, Veilr `User-Agent`, `x-opencode-session` (thread id → session id → per-launch UUID). | OCG-001, 002, 004, 005, 012 | M |
| B3-02 | Model list from `/v1/models`, 24 h cache, refresh, hide OpenCode-only free models, clear 403 message. | OCG-003, OCG-011 | S |
| B3-03 | Usage from `/v1/usage` (confirm real shape with live key first, record fixture), polling rules, 90% warning via `EventSink`. | OCG-006, OCG-007, SRS-B6 | S |
| B3-04 | Limit error → `RateLimited`; fallback once to the other tier's non-Go provider when enabled, with a notice. | OCG-008 | S |
| B3-05 | Vision default false, user flag, optional vision check with a tiny image. | OCG-009 | S |
| B3-06 | `veilr-stt-cloud`: Deepgram live WebSocket per channel, interim results, linear16 16 kHz. Mock WS server test. | STT-004 | M |
| B3-07 | OpenAI STT: on `UtteranceEnd`, encode WAV, POST, emit `Final`. | STT-005 | S |
| B3-08 | Groq (OpenAI-compatible) and Gemini (audio input) STT, sharing the utterance path. | STT-006 | S |
| B3-09 | Backoff (1, 2, 4, 8 s, max 30 s) and "switch to local" `UserAction` on cloud STT failure. Language setting. | STT-009, STT-010 | S |
| B3-10 | `veilr-dev stt --engine deepgram --wav file.wav` to test engines end to end. | dev tooling | S |

### B4. Context builder, personal context and the Assistant (PRD M2 modes, M4 coding/context)

Exit: `veilr-dev run say --transcript fixture.json` (and every other mode) streams a real answer; prompt snapshots pass; token budget trimming is tested; résumé text is used when relevant.

| ID | Task | SRS refs | Size |
|---|---|---|---|
| B4-01 | In-memory transcript store with windowed reads (last N s, last N segments, full) and token cap; `TranscriptSink` impl that persists finals through the DB writer. In-memory window capped for long sessions. | TRN-001, TRN-004, REL-005 | M |
| B4-02 | Echo detection: "You" final vs "Them" within 2 s, normalised similarity ≥ 0.85 → `is_echo`, excluded from context. | STT-011 | S |
| B4-03 | Prompt templates `prompts/*.md` via `include_str!` for Say, Assist, Ask, Recap, Code, Notes, Follow-up, rolling summary, title suggestion. Output formats per CTX-007; Say per PRD-3. `insta` snapshots. | CTX-006, CTX-007 | M |
| B4-04 | Context builder: assemble system + personal + transcript (`[mm:ss] Them: ...`) + images + thread + user text; default windows per mode; budget per tier with `tiktoken-rs`; trim order older transcript → chunks → résumé → profile. Under 50 ms. | CTX-001..003, CTX-005, PER-003 | M |
| B4-05 | Personal context: profile (4,000 chars), résumé upload (PDF/DOCX/TXT/MD, 5 MB, text only stored), reference docs (10 x 10 MB), extraction failure message under 100 chars. `PersonalService` impl. | PCX-001..003, PCX-008 | M |
| B4-06 | Chunking (500 tokens, 50 overlap) + BM25 over FTS5, top 3 chunks; global toggle + per-session override. | PCX-004..007 | S |
| B4-07 | `Assistant` impl: mode → tier (Code defaults to Smart), screenshot via injected `ScreenSource` when the mode needs it, vision check with switch/text-only/cancel options, one request per panel (new request cancels old unless follow-up), threads, records exchange with tokens and latencies. | MOD-001..006, CTX-008, LLM-005, LLM-006, LLM-010, HKY-004 | L |
| B4-08 | Say guard: no "Them" speech in window → say so instead of guessing. | MOD-001 | S |
| B4-09 | `veilr-dev run <mode>` using fixture transcripts and an image file as `ScreenSource`. | dev tooling | S |

### B5. Sessions, recovery and notes (PRD M3)

Exit: integration test kills a child process mid-write, relaunches, and recovers with at most 5 s of transcript lost; notes generate on end; export produces the Markdown described in SES-007.

| ID | Task | SRS refs | Size |
|---|---|---|---|
| B5-01 | `SessionService` impl: start/end/active, statuses, heartbeat every 10 s, default title format. | SES-001, SES-002, SES-006 | M |
| B5-02 | Recovery: `active` on launch = interrupted; `pending_recovery` + `resolve_recovery` (Resume / End and generate notes / Keep as is). Kill-and-relaunch integration test. | SES-003, F-MM-03, §10.2 item 3 | M |
| B5-03 | Rolling summaries every 10 min with the Fast tier in the background; Recap/Notes combine summaries + latest raw transcript. | CTX-004 | M |
| B5-04 | Notes on end with Smart tier in background, `notes://ready`, regenerate on failure, suggested title. | SES-004, SES-006, F-MM-04 | S |
| B5-05 | List with FTS search, get, rename, delete; Markdown and plain text export. | SES-005, SES-007, F-MM-06 | S |
| B5-06 | Retention cleanup at startup; "delete all data" (DB, logs, optional models, all Veilr keys). | SES-008, SES-009 | S |

### B6. Settings, Library and Onboarding windows (PRD M5 UI side)

Exit: all three windows work fully in the browser against `ipc-mock` with Vitest coverage of forms; no direct `invoke` calls outside `ipc.ts`.

| ID | Task | SRS refs | Size |
|---|---|---|---|
| B6-01 | Settings shell with sections from SET-004. | SET-004 | S |
| B6-02 | Providers + Models (tiers): add provider, masked key, test connection, model picker with live list/refresh/manual entry, vision flag, OpenCode Go notice (opt-in per PRD-6), Go usage meters. | F-PR-01..04, F-PR-08, F-PR-09, OCG-010, LLM-006 | M |
| B6-03 | Transcription + Audio devices: engine choice, whisper model list/download/delete with progress and license links, mic/output pickers, live level meters, per-channel enable, VAD silence slider, language. | F-AU-04..10, LIC-003 | M |
| B6-04 | Hotkeys editor (capture key combo, show conflicts and OS errors from the command result). | HKY-002 | S |
| B6-05 | Personal context, Sessions & privacy (retention, attach screenshots, delete all data with confirm), Appearance, Advanced (windows, budgets, timeouts, prompt overrides P2), About (version, licenses, responsible use). | F-PC-*, SES-008, SES-009, F-AI-10 | M |
| B6-06 | Settings import/export without keys. | SET-005 (P2) | S |
| B6-07 | Library window: list, search, session detail (transcript, exchanges, notes), rename, delete, export, regenerate notes. | SES-005, F-MM-05, F-MM-06 | M |
| B6-08 | Onboarding wizard: responsible-use notice (required), devices + level test, transcription choice (+ model download), provider key + tier setup + test, hotkey overview, capture test step, all skippable except notice, revisit from Settings. | ONB-001, ONB-002, F-ON-01, F-ON-02 | M |
| B6-09 | Recovery prompt dialog (shown in overlay host page or its own small window; component lives in `src/windows/onboarding/recovery/`). | SES-003 | S |

---

## 7. J: Join, acceptance and v1.0.0

The only step that needs both tracks done. Run it on `main` after merging `track-a` and `track-b`. Size: M.

| ID | Task | Refs |
|---|---|---|
| J-01 | Swap mocks for real services in `src-tauri/src/app_state.rs`: `veilr-store` (settings, secrets, sessions, transcript sink), `veilr-llm` + `veilr-context` (provider service, assistant with A's `ScreenSource`), `veilr-stt-cloud` engines added to the STT registry. Mocks stay available behind a `--mock` dev flag. | — |
| J-02 | Wire B's `flush()` into A's panic hook; wire recovery prompt on launch; wire notes notification to tray/overlay. | REL-004, SES-003 |
| J-03 | Real-app smoke test of every PRD user story US-01 to US-24. | PRD §5 |
| J-04 | Acceptance run from SRS §10.2: 60-minute two-person call, 10+ requests across all modes, notes on end, forced crash at minute 30 recovered with ≤5 s loss. | §10.2 |
| J-05 | Perf run against PER-003, 004, 005, 006 at p50 on reference hardware. | §10.2 item 4 |
| J-06 | Docs: README (install, setup, privacy, responsible use, SmartScreen), `ARCHITECTURE.md`, `CONTRIBUTING.md`, `CHANGELOG.md`, `THIRD_PARTY_NOTICES` via `cargo-about`. | MNT-003, LIC-001, BLD-007 |
| J-07 | Tag `v1.0.0`. | G1 |

Early partial joins are allowed and encouraged (for example, wiring B2's real providers into the overlay as soon as B2 is done, to try real streaming). They're optional and never block either track.

---

## 8. Mapping to the PRD release plan

| PRD milestone | Track A | Track B |
|---|---|---|
| M0 Spike | A1, A2 | B1 |
| M1 Transcription | A3 | B3 (cloud STT half) |
| M2 AI core | A4 (UI, commands) | B2, B4 |
| M3 Memory | — | B5 |
| M4 Coding and context | A4-06/07 | B3 (remaining providers), B4-05/06 |
| M5 Polish and release | A5 | B6, then J |

---

## 9. Risk notes for the split

| Risk | Mitigation |
|---|---|
| A contract type turns out wrong mid-build. | Additive changes are cheap (section 4.3). Breaking ones go to the human. Keep DTOs plain data. |
| Mock behaviour drifts from real behaviour, so the join reveals surprises. | Mocks follow the same timing and error shapes as the real services (for example `MockAssistant` emits `Started`, deltas, `Usage`, `Done` in that order, and can be told to emit each `ErrorCode`). Do one early partial join after B2. |
| Track B's UI windows look different from Track A's overlay. | Both use `components/ui/` primitives and the same Tailwind tokens from Phase 0. |
| One track finishes much earlier. | The faster track picks up P2 items in its own track, then docs and tests. It does not start the other track's tasks. |

---

## 10. Progress

Agents tick boxes here when a milestone's exit criteria pass (individual tasks are tracked in PRs/commits by ID).

- [x] Phase 0
- [ ] A1 Overlay spike and shell
- [ ] A2 Audio capture
- [ ] A3 VAD, local STT, pipeline
- [ ] A4 Overlay UI, screen capture, commands
- [ ] A5 Packaging and verification
- [x] B1 Storage, settings, secrets
- [x] B2 LLM core
- [ ] B3 OpenCode Go and cloud STT
- [ ] B4 Context, personal context, Assistant
- [ ] B5 Sessions, recovery, notes
- [ ] B6 Settings, Library, Onboarding windows
- [ ] J Join and v1.0.0
