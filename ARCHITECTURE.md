# Architecture

How Veilr is put together. The requirements are in [Veilr_SRS.md](Veilr_SRS.md) (IDs such
as `OVL-002` below refer to it), the product in [Veilr_PRD.md](Veilr_PRD.md), and the
history of decisions in [docs/decisions/](docs/decisions/).

## The big picture

```text
 ┌──────────────────────── Tauri app (src-tauri, the "Core") ────────────────────────┐
 │                                                                                    │
 │  hotkeys ─┐        ┌──────────── AppState (contract traits) ──────────────┐        │
 │  tray ────┼──────► │ Assistant · SessionService · SettingsService ·       │        │
 │  commands ┘        │ SecretsService · ProviderService · PersonalService · │        │
 │                    │ TranscriptSink · ScreenSource                        │        │
 │                    └──────────────────────────────────────────────────────┘        │
 │  audio engine ─► VAD ─► STT engine (local whisper / cloud) ─► TranscriptSink        │
 │  window manager: overlay (capture-excluded), settings, library, onboarding          │
 └────────────────────────────┬───────────────────────────────────────────────────────┘
                              │ IPC: commands + events (src/lib/ipc.ts, generated types)
 ┌────────────────────────────▼───────────────────────────────────────────────────────┐
 │  WebView2 windows (React + TypeScript): overlay · settings · library · onboarding    │
 └──────────────────────────────────────────────────────────────────────────────────────┘
```

Everything runs on the user's machine. The only network traffic is to the AI and
transcription providers the user configured, and model downloads from Hugging Face.

## Crates

The Rust code is a Cargo workspace. `src-tauri` is the app; everything else is a library
that never depends on `tauri`, so it can be tested on its own.

| Crate | What it holds |
|---|---|
| `crates/veilr-contract` | The shared contract: DTOs, `CoreEvent`s, error types, the service traits (`Assistant`, `SessionService`, `SttEngine`, `ScreenSource`, ...), mocks of each service, and the log-redaction layer. TypeScript types are generated from it with `ts-rs` into `src/lib/bindings/`. |
| `src-tauri` | The app shell: windows and capture exclusion (`wm/`), global hotkeys, tray, Tauri commands, the audio-to-transcript pipeline (`stt/`), logging and the panic hook, launch at startup, and `app_state.rs`, which builds every service. |
| `crates/veilr-audio` | WASAPI microphone and loopback capture, resampling to 16 kHz mono, device changes, and Silero voice activity detection that cuts audio into utterances. |
| `crates/veilr-stt-local` | Local transcription with whisper.cpp (`whisper-rs`), and the model manager (download with resume, SHA-256 check, delete). |
| `crates/veilr-stt-cloud` | Cloud transcription: Deepgram streaming, and OpenAI, Groq and Gemini per utterance. |
| `crates/veilr-screen` | Screen capture of the panel's monitor, downscaling and JPEG/PNG encoding, the Coding-help screenshot queue, and the capture test's analysis. |
| `crates/veilr-llm` | One adapter per AI provider behind `LlmProvider`, SSE streaming, timeouts and retries, and `LlmProviderService` (provider configs, keys, model lists). |
| `crates/veilr-context` | The `Assistant`: prompts per mode, context building within token budgets (transcript window, rolling summaries, personal context, screenshots), plus the session service (lifecycle, heartbeat, crash recovery, notes, library, export) and personal context. |
| `crates/veilr-store` | SQLite storage through one writer thread (batched, WAL), settings, Credential Manager keys, migrations, full-text search, delete-all. |
| `crates/veilr-dev` | A developer CLI that runs the services without the app (`cargo run -p veilr-dev -- --help`). |

## Services and the join

`src-tauri/src/app_state.rs` holds every service as an `Arc<dyn Trait>` from the contract.
`AppState::real` builds the real ones at start-up:

- `Store` opens `%APPDATA%\com.veilr.app\veilr.db`; its writer is flushed by the panic hook.
- `SqliteSettingsService`, `KeyringSecretsService` (Windows Credential Manager),
  `LlmProviderService`.
- `VeilrSessionService` and `VeilrAssistant` share one in-memory `TranscriptStore` (the
  live transcript) and the session's rolling summaries. The assistant takes screenshots
  through the app's `ScreenCapturer`.
- `LiveTranscript` is the `TranscriptSink` the audio pipeline feeds: it fills the store,
  marks echoes and persists finals.
- The cloud STT engines are registered next to local whisper.

`AppState::mock` uses the contract's mocks instead, for UI work (`--mock` or `VEILR_MOCK=1`
in debug builds),
the E2E suite (`VEILR_E2E=1`) and the performance harness (`VEILR_PERF=1`). The project was
built in two parallel tracks against those mocks; [plan.md](plan.md) explains the split.

## Flows

**A hotkey answer.** `RegisterHotKey` fires in the Core (it works while the panel is hidden
or click-through, HKY-003). `ai.rs` builds an `AiRunRequest` for the panel's tier, or shows
the "add a provider" prompt. The assistant builds the context, captures the screen for
Assist and Code, and streams `ResponseEvent`s into the overlay's attached channel. The
overlay buffers deltas and renders once per animation frame (PER-009).

**Transcription.** A session starts capture on both channels. Each channel's frames go
through VAD to an utterance stream for the selected engine. Partials and finals become
`transcript://segment` events for the panel and go to the `TranscriptSink`. Engine errors
back off and retry, and cloud failures offer a switch to local whisper.

**Session end.** The session service closes the session, then writes notes with the smart
model in the background; `notes://ready` makes the overlay offer the library.

**Crash recovery.** A heartbeat marks the running session every 10 s. If Veilr didn't shut
down cleanly, the next launch opens the onboarding window on its recovery prompt.

## IPC

Windows talk to the Core only through `src/lib/ipc.ts`: typed wrappers over Tauri commands
(`invoke`) and events (`listen`), with types generated from the contract. Response streams
use Tauri channels. Each window has its own capability file in `src-tauri/capabilities/`;
the overlay, for example, can't read settings or delete data. In a plain browser
(`pnpm dev`) the same API is served by `src/lib/ipc-mock/`.

## Screen-capture exclusion

Every window gets `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` when it's created, with
`WDA_MONITOR` (black box) as the fallback on old Windows. The overlay reports the result in
its state and warns when hiding failed. See
[docs/decisions/wda.md](docs/decisions/wda.md) and
[docs/testing/capture-matrix.md](docs/testing/capture-matrix.md).

## Testing

- Unit and contract tests per crate (`cargo test --workspace`); provider adapters are
  tested against recorded HTTP fixtures with `wiremock`, prompts with `insta` snapshots.
- Whisper fixture tests behind `--features whisper-fixture-tests`.
- UI tests with Vitest and Testing Library (`pnpm test`).
- E2E with WebdriverIO and `tauri-driver` against the real app on mocks (`pnpm e2e`).
- Performance harness and soak run (`pnpm perf`, `pnpm perf:soak`), see
  [docs/testing/performance.md](docs/testing/performance.md).
