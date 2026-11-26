# Veilr: Software Requirements Specification (SRS)

| Field | Value |
|---|---|
| Product | Veilr |
| Document | Software Requirements Specification |
| Version | 1.1 (Draft, adds OpenCode Go) |
| Date | 26 November 2026 |
| Author | Caleb Mensah |
| Status | Draft for review |
| Companion doc | Veilr_PRD.md |
| License of the software | MIT |

---

## 1. Introduction

### 1.1 Purpose

This document specifies the software requirements for Veilr v1, an open-source AI copilot for Windows built with Rust and Tauri 2. It is written for the developer(s) building Veilr, for contributors, and for coding agents working on the repository. It turns the product requirements in Veilr_PRD.md into testable functional and non-functional requirements, and defines the architecture, interfaces and data model.

### 1.2 Scope

Veilr v1 is a single-user desktop application for Windows 10 (version 2004 or later) and Windows 11. It:

- Shows a transparent, always-on-top overlay that is excluded from screen capture.
- Captures microphone audio and system audio as two separate channels.
- Transcribes both channels locally (whisper.cpp) or through cloud providers.
- Sends transcript, screenshots and personal context to user-selected AI providers and streams the replies into the overlay.
- Stores sessions, notes and settings locally in SQLite, and keys in Windows Credential Manager.

Veilr v1 has no backend server, no user accounts and no telemetry.

### 1.3 Definitions and abbreviations

| Term | Definition |
|---|---|
| Core | The Rust side of the Tauri app (`src-tauri`). |
| UI | The web frontend (React + TypeScript + Vite) rendered in WebView2. |
| IPC | Tauri commands (UI to Core) and events/channels (Core to UI). |
| Channel "You" | Microphone input stream. |
| Channel "Them" | System audio loopback stream. |
| STT | Speech-to-text. |
| LLM | Large language model. |
| Mode | One of the assistance actions: Say, Assist, Ask, Recap, Code, Notes. |
| Tier | Fast or Smart model configuration. |
| Segment | A finalised piece of transcript text with speaker, start and end time. |
| WDA | Window Display Affinity (Win32 `SetWindowDisplayAffinity`). |

### 1.4 References

- Veilr_PRD.md (companion document)
- cue repository, used as a behaviour reference: github.com/Blueturboguy07/cue (GPL-3.0). Veilr is a clean-room reimplementation in Rust. No cue source code is copied or translated, so Veilr can be released under MIT.
- Tauri 2 documentation: tauri.app
- Microsoft Win32 documentation: `SetWindowDisplayAffinity`, WASAPI loopback recording
- whisper.cpp: github.com/ggerganov/whisper.cpp
- Provider API docs: OpenAI, Anthropic, Google Gemini, Deepgram, Groq, Azure AI Foundry
- OpenCode Go docs: opencode.ai/docs/console/go and opencode.ai/docs/console/harnesses

### 1.5 Requirement conventions

- Requirement IDs follow `AREA-NNN` (for example `OVL-001`).
- "Shall" means mandatory for v1. "Should" means desirable for v1. "May" means optional.
- Priority tags match the PRD: P0, P1, P2.

---

## 2. Overall Description

### 2.1 Product perspective

Veilr is a standalone desktop app. It talks only to:

1. The local OS (windows, audio devices, screen capture, credential store, file system).
2. A local whisper.cpp engine (linked into the Core).
3. External AI and STT provider APIs chosen by the user, over HTTPS and WSS.
4. Optionally a local OpenAI-compatible server such as Ollama on `127.0.0.1`.

### 2.2 Product functions (summary)

1. Overlay management (show, hide, move, resize, click-through, capture exclusion).
2. Dual-channel audio capture with device selection.
3. Streaming transcription, local or cloud.
4. Context assembly (transcript window, screenshot, personal context).
5. Streaming LLM requests across many providers with fast/smart tiers.
6. Session persistence, crash recovery and meeting notes.
7. Coding help from screenshots.
8. Settings, key storage, hotkeys and onboarding.

### 2.3 User classes

| Class | Description | Needs |
|---|---|---|
| End user | Uses Veilr in meetings, lectures or coding sessions. | Fast, reliable, invisible to others, simple setup. |
| Power user | Configures providers, local models, prompts. | Advanced settings, OpenAI-compatible endpoints. |
| Contributor | Reads and changes the code. | Clear module boundaries, tests, docs. |

### 2.4 Operating environment

| Item | Requirement |
|---|---|
| OS | Windows 10 version 2004 (build 19041) or later, Windows 11. x64 only for v1. |
| WebView | Microsoft Edge WebView2 Runtime (bundled bootstrapper in the installer). |
| Reference hardware | Intel Core i7-1255U, 16 GB RAM, Intel Iris Xe, no discrete GPU. All performance targets are measured on this class of machine. |
| Minimum hardware | 4-core x64 CPU, 8 GB RAM, 500 MB free disk (plus whisper model size). |
| Network | Required for cloud providers; not required for local STT plus a local LLM. |

### 2.5 Design and implementation constraints

| ID | Constraint |
|---|---|
| CON-01 | The Core shall be written in Rust (stable toolchain, edition 2021 or later). |
| CON-02 | The desktop shell shall be Tauri 2. |
| CON-03 | The UI shall be React + TypeScript built with Vite. |
| CON-04 | No Veilr-operated servers. All network calls go to user-configured endpoints. |
| CON-05 | The project shall be licensed MIT. Dependencies shall be MIT, Apache-2.0, BSD, ISC, Zlib, MPL-2.0 or similarly compatible. GPL dependencies are not allowed. Checked with `cargo-deny` and a JS license checker in CI. |
| CON-06 | No source code from cue (GPL-3.0) shall be copied or line-by-line translated. |
| CON-07 | API keys shall never be written to plain-text files, logs or the SQLite database. |

### 2.6 Assumptions and dependencies

- The user has at least one working provider API key, or a local Ollama setup.
- Meeting apps play audio through the default (or user-selected) Windows output device, so WASAPI loopback can capture it.
- Capture tools respect `WDA_EXCLUDEFROMCAPTURE`. Some do not; this is a documented limitation.
- The user wears headphones for best results. Speaker output can leak into the mic.

---

## 3. System Architecture

### 3.1 High-level structure

```mermaid
flowchart LR
  subgraph UI["UI (React + TS in WebView2)"]
    OV[Overlay view]
    ST[Settings view]
    LB[Session library]
    OB[Onboarding]
  end

  subgraph CORE["Core (Rust, Tauri 2)"]
    WM[window_manager]
    HK[hotkeys]
    AC[audio_capture]
    VAD[vad]
    STT[stt]
    TR[transcript_store]
    CX[context_builder]
    LLM[llm]
    SC[screen_capture]
    PC[personal_context]
    SS[session_manager]
    DB[(SQLite)]
    KS[secrets]
    CFG[settings]
  end

  EXT1[(AI provider APIs)]
  EXT2[(Cloud STT APIs)]
  WC[(Windows Credential Manager)]

  UI <-- commands / events / channels --> CORE
  AC --> VAD --> STT --> TR --> SS --> DB
  SC --> CX
  TR --> CX
  PC --> CX
  CX --> LLM --> EXT1
  STT --> EXT2
  KS --> WC
  HK --> WM
```

### 3.2 Process and threading model

- **Main thread**: Tauri event loop and window management (Win32 calls that need the UI thread run here).
- **Async runtime**: Tokio (Tauri's default runtime) for networking, STT streaming, LLM streaming, DB writes.
- **Audio threads**: one real-time capture thread per channel (mic, loopback). These threads do no allocation-heavy work; they push fixed-size frames into lock-free ring buffers (`ringbuf` crate).
- **Audio worker tasks**: one task per channel reads the ring buffer, resamples to 16 kHz mono f32, runs VAD, and feeds the selected STT engine.
- **Local STT worker**: a dedicated blocking thread pool (`tokio::task::spawn_blocking`) for whisper.cpp inference, so it never blocks the async runtime.
- **DB writer**: a single task owning the SQLite connection, receiving writes over an `mpsc` channel (avoids lock contention and keeps writes ordered).

### 3.3 Repository layout

```
veilr/
  src-tauri/
    Cargo.toml
    tauri.conf.json
    capabilities/
    src/
      main.rs
      lib.rs
      app_state.rs
      commands/          # Tauri command handlers (thin)
      window_manager/    # overlay, WDA, click-through, positions
      hotkeys/
      audio/
        capture_mic.rs
        capture_loopback.rs
        resample.rs
        vad.rs
      stt/
        mod.rs           # SttEngine trait
        whisper_local.rs
        deepgram.rs
        openai.rs
        gemini.rs
        groq.rs
      llm/
        mod.rs           # LlmProvider trait, request/response types
        openai_compat.rs # OpenAI, Groq, DeepSeek, Cerebras, Ollama, custom
        anthropic.rs
        gemini.rs
        azure.rs
        opencode_go.rs   # wraps openai_compat with Go headers, model list, usage
        sse.rs
      context/
        builder.rs
        prompts/         # prompt templates (.md, embedded with include_str!)
      screen/
        capture.rs
      personal/
        parse.rs         # PDF, DOCX, TXT, MD to text
        chunk.rs
        rank.rs
      session/
        manager.rs
        recovery.rs
        notes.rs
      storage/
        db.rs
        migrations/
      secrets/
      settings/
      errors.rs
  src/                   # React UI
    windows/overlay/
    windows/settings/
    windows/library/
    windows/onboarding/
    lib/ipc.ts           # typed wrappers around invoke / listen
    components/
  docs/
  .github/workflows/
  LICENSE (MIT)
  README.md
```

### 3.4 Key Rust crates (proposed)

| Purpose | Crate | Notes |
|---|---|---|
| App shell | `tauri` 2.x | Windows, IPC, tray, bundling |
| Global hotkeys | `tauri-plugin-global-shortcut` | Rebindable shortcuts |
| Single instance | `tauri-plugin-single-instance` | Prevent duplicate overlays |
| Autostart | `tauri-plugin-autostart` | Optional launch at login |
| Updater | `tauri-plugin-updater` | GitHub Releases based (P2) |
| Win32 APIs | `windows` | `SetWindowDisplayAffinity`, extended window styles |
| Mic capture | `cpal` | WASAPI backend |
| Loopback capture | `wasapi` (or `cpal` loopback on output device) | Shared-mode loopback on the render endpoint |
| Ring buffer | `ringbuf` | Lock-free audio handoff |
| Resampling | `rubato` | Device rate to 16 kHz |
| VAD | `voice_activity_detector` (Silero) or `webrtc-vad` | Choose by license and CPU cost in M1 |
| Local STT | `whisper-rs` | Bindings to whisper.cpp (MIT) |
| HTTP | `reqwest` (rustls, stream) | All REST and SSE |
| SSE parsing | `eventsource-stream` | Streaming LLM responses |
| WebSocket | `tokio-tungstenite` | Deepgram live streaming |
| Async | `tokio` | Runtime |
| Serialisation | `serde`, `serde_json` | |
| Database | `rusqlite` (bundled) | SQLite with WAL |
| Secrets | `keyring` | Windows Credential Manager |
| Screen capture | `xcap` (or `windows-capture`) | Monitor and region capture |
| Image encode | `image` | PNG/JPEG, downscaling |
| PDF text | `pdf-extract` or `lopdf` | Résumé and docs |
| DOCX text | `docx-rs` or `zip` + `quick-xml` | Résumé |
| Errors | `thiserror`, `anyhow` | |
| Logging | `tracing`, `tracing-subscriber`, `tracing-appender` | Rotating file logs, key redaction |
| Token counting | `tiktoken-rs` | Approximate context budgeting |
| Hashing | `sha2` | Whisper model checksum |

Final crate choices are confirmed during M0/M1 spikes and checked against CON-05.

### 3.5 Main data flow: "What should I say?"

```mermaid
sequenceDiagram
  participant U as User
  participant HK as Hotkeys
  participant CX as Context builder
  participant TR as Transcript store
  participant PC as Personal context
  participant LLM as LLM provider
  participant UI as Overlay UI

  U->>HK: Ctrl+Enter
  HK->>CX: build(Mode::Say, tier)
  CX->>TR: last N seconds of segments (+ partials)
  CX->>PC: relevant chunks (if enabled)
  CX->>LLM: stream(request)
  LLM-->>UI: token deltas via Channel
  LLM-->>CX: final text + usage
  CX->>TR: save exchange to session
```

---

## 4. Functional Requirements

### 4.1 Overlay window (OVL)

| ID | Requirement | Priority |
|---|---|---|
| OVL-001 | The system shall create the overlay as a Tauri window with `transparent: true`, `decorations: false`, `alwaysOnTop: true`, `skipTaskbar: true`, `shadow: false`. | P0 |
| OVL-002 | After the window is created, the system shall call `SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)` through the `windows` crate. If the call fails (for example on builds older than 2004), the system shall fall back to `WDA_MONITOR` and show a warning that the panel will appear as a black box in captures. | P0 |
| OVL-003 | The system shall apply the same capture exclusion to every Veilr window that can appear during a call (overlay, quick-ask popups). The Settings and Library windows shall be excludable via a setting (default: excluded). | P0 |
| OVL-004 | Click-through shall be implemented with `set_ignore_cursor_events(true)`. While active, the panel shall show a small indicator and hotkeys shall remain the only way to interact. | P0 |
| OVL-005 | The overlay shall not take keyboard focus when shown via hotkey unless the action needs text input (Ask anything). It shall use `focus: false` on show and set the `WS_EX_NOACTIVATE` extended style. | P0 |
| OVL-006 | Show/hide shall toggle visibility without destroying the window, so state and scroll position are kept. | P0 |
| OVL-007 | Move via hotkey shall shift the window by 40 px per press (Ctrl + Shift + Arrow: 10 px), clamped to the current monitor's work area. | P0 |
| OVL-008 | The system shall persist position, size, layout and opacity per monitor (keyed by monitor name and resolution) and restore them on launch. If the saved monitor is missing, it shall place the panel at the top-right of the primary monitor. | P1 |
| OVL-009 | Opacity shall be adjustable from 40% to 100% via CSS on the root element (window background remains transparent). | P1 |
| OVL-010 | The capture test shall take a full-screen capture with the same capture path used for Assist, then show the capture as a thumbnail with a pass/fail result (pass when the overlay's on-screen rectangle contains no overlay pixels, checked by comparing against a known marker colour rendered temporarily in the panel). | P1 |
| OVL-011 | The system shall provide a tray icon with: Show/Hide, Start/End session, Settings, Session library, Quit. | P0 |
| OVL-012 | Only one Veilr instance shall run at a time. A second launch shall focus the existing instance. | P0 |

### 4.2 Hotkeys (HKY)

| ID | Requirement | Priority |
|---|---|---|
| HKY-001 | The system shall register the default global hotkeys listed in PRD section 7.2 on startup. | P0 |
| HKY-002 | The user shall be able to rebind every hotkey in Settings. The system shall detect conflicts with other Veilr hotkeys and report OS registration failures in plain language. | P0 |
| HKY-003 | Hotkey actions shall be dispatched to the Core directly (not via the UI), so they work while the panel is hidden or click-through. | P0 |
| HKY-004 | Hotkeys that trigger AI actions while no provider is configured shall show the panel with a setup prompt instead of failing silently. | P0 |

### 4.3 Audio capture (AUD)

| ID | Requirement | Priority |
|---|---|---|
| AUD-001 | The system shall capture the selected microphone (default: Windows default communications device) using WASAPI shared mode. | P0 |
| AUD-002 | The system shall capture system audio using WASAPI loopback on the selected render endpoint (default: Windows default output device). | P0 |
| AUD-003 | Each channel shall be converted to 16 kHz, mono, 32-bit float before VAD and STT. | P0 |
| AUD-004 | Capture callbacks shall push frames into a lock-free ring buffer sized for at least 2 seconds of audio and shall not block, allocate or log. | P0 |
| AUD-005 | If the default device changes (for example headphones plugged in), the system shall detect the change and restart the affected capture stream within 2 seconds, keeping the session active. | P1 |
| AUD-006 | The system shall expose per-channel RMS levels to the UI at 10 Hz for level meters. | P0 |
| AUD-007 | Pausing listening shall stop sending audio to STT for both channels and shall be reflected in the panel header within 200 ms. Capture streams may stay open to avoid device re-open delay. | P0 |
| AUD-008 | Each channel shall be independently enable/disable-able (for example, "Them only" for lectures). | P1 |
| AUD-009 | Raw audio shall not be written to disk. | P0 |

### 4.4 Voice activity detection (VAD)

| ID | Requirement | Priority |
|---|---|---|
| VAD-001 | The system should run VAD per channel and only forward speech regions (plus 300 ms pre-roll and 500 ms post-roll) to STT. | P1 |
| VAD-002 | An utterance shall be finalised after 700 ms of silence (configurable 300 to 2000 ms) or after 15 seconds of continuous speech, whichever comes first. | P1 |
| VAD-003 | If VAD is disabled or unavailable, the system shall fall back to fixed 5 second windows with 0.5 second overlap for local STT. Cloud streaming STT handles endpointing itself. | P0 |

### 4.5 Speech-to-text (STT)

#### 4.5.1 Engine abstraction

The Core shall define one trait for all STT engines:

```rust
#[async_trait::async_trait]
pub trait SttEngine: Send + Sync {
    fn id(&self) -> SttEngineId;
    /// Start a streaming session for one channel.
    async fn start(&self, channel: Channel, cfg: SttConfig)
        -> Result<SttStream, SttError>;
}

pub struct SttStream {
    pub audio_tx: tokio::sync::mpsc::Sender<AudioFrame>,       // 16 kHz mono f32
    pub events_rx: tokio::sync::mpsc::Receiver<SttEvent>,
}

pub enum SttEvent {
    Partial { channel: Channel, text: String, t_start_ms: u64 },
    Final   { channel: Channel, text: String, t_start_ms: u64, t_end_ms: u64 },
    Error(SttError),
}
```

| ID | Requirement | Priority |
|---|---|---|
| STT-001 | The system shall support a local engine based on whisper.cpp via `whisper-rs`, running on CPU with a configurable thread count (default: physical cores minus 1). | P0 |
| STT-002 | Local models supported: `tiny.en`, `base.en`, `small.en`, and multilingual `base`, `small`, in GGML/GGUF format, with quantised variants (q5/q8) where available. Default: `base.en` (q5). | P0 |
| STT-003 | Models shall be downloaded on demand into `%APPDATA%\Veilr\models\`, with progress events, resume on failure, and SHA-256 verification against a manifest shipped with the app. | P1 |
| STT-004 | The system shall support Deepgram live streaming over WebSocket with interim results, using one connection per channel. | P0 |
| STT-005 | The system shall support OpenAI transcription by sending finalised VAD utterances as WAV to the transcription endpoint (model configurable). | P0 |
| STT-006 | The system should support Groq (OpenAI-compatible Whisper endpoint) and Gemini (audio input) using the same utterance-based approach. | P1 |
| STT-007 | Each segment shall carry the channel label, start and end time relative to session start, engine id and text. | P0 |
| STT-008 | Partial results shall be shown in the transcript in a muted style and replaced by the final text when it arrives. | P0 |
| STT-009 | If a cloud STT engine fails (network, auth, quota) the system shall show the error, retry with exponential backoff (1, 2, 4, 8 s, max 30 s), and offer a one-click switch to local STT. | P0 |
| STT-010 | Language shall be configurable (default: English). | P1 |
| STT-011 | Duplicate suppression: if a "You" final segment closely matches a "Them" segment within a 2 second window (normalised text similarity at or above 0.85), the "You" segment shall be marked as probable echo and excluded from AI context. | P1 |

### 4.6 Transcript store (TRN)

| ID | Requirement | Priority |
|---|---|---|
| TRN-001 | The system shall keep an in-memory, time-ordered list of segments for the active session. | P0 |
| TRN-002 | Every final segment shall be queued for persistence immediately and committed to SQLite within 2 seconds (WAL mode, batched transactions). | P0 |
| TRN-003 | The system shall emit `transcript://segment` events to the UI for partial and final segments. | P0 |
| TRN-004 | The store shall provide windowed reads: "last N seconds", "last N segments" and "full session", with a token budget cap. | P0 |

### 4.7 Screen capture (SCR)

| ID | Requirement | Priority |
|---|---|---|
| SCR-001 | The system shall capture the monitor the overlay is on (default) or a user-chosen monitor. | P0 |
| SCR-002 | Because the overlay uses `WDA_EXCLUDEFROMCAPTURE`, it shall not appear in Veilr's own screenshots. No hide-and-capture flicker is needed. | P0 |
| SCR-003 | Screenshots shall be downscaled so the longest side is at most 1920 px (configurable) and encoded as JPEG quality 85 (or PNG for coding help to keep text sharp). | P0 |
| SCR-004 | Screenshots shall be held in memory only and dropped after the request completes, unless "attach screenshots to session" is enabled. | P0 |
| SCR-005 | Coding help shall support up to 4 queued screenshots per request (hotkey adds another before sending). | P1 |
| SCR-006 | Region selection may be provided by a temporary full-screen selection window. | P2 |

### 4.8 Personal context (PCX)

| ID | Requirement | Priority |
|---|---|---|
| PCX-001 | The user shall be able to enter an "About me" profile (max 4,000 characters). | P0 |
| PCX-002 | The user shall be able to upload a résumé in PDF, DOCX, TXT or MD (max 5 MB). The system shall extract text and store the text only (not the original file) in the database. | P0 |
| PCX-003 | The user should be able to add up to 10 reference documents (PDF, TXT, MD; max 10 MB each). | P1 |
| PCX-004 | Documents shall be split into chunks of about 500 tokens with 50 token overlap. | P1 |
| PCX-005 | For each request, the system should select up to 3 chunks ranked by BM25 keyword relevance to the recent transcript and question. Embedding-based ranking is out of scope for v1. | P1 |
| PCX-006 | Profile and résumé summary shall always be included when personal context is on and the mode is Say, Ask or Assist, subject to the token budget. | P0 |
| PCX-007 | Personal context shall have a global toggle and a per-session override. | P0 |
| PCX-008 | If text extraction fails or yields under 100 characters (for example a scanned PDF), the system shall tell the user and ask for a text-based file. | P0 |

### 4.9 Context builder and prompts (CTX)

| ID | Requirement | Priority |
|---|---|---|
| CTX-001 | The context builder shall assemble each request from: system prompt for the mode, personal context (if enabled), transcript window, screenshot(s) (if the mode uses them), thread history (if a follow-up), and user text (if any). | P0 |
| CTX-002 | Default transcript windows: Say = last 90 s, Assist = last 120 s, Ask = last 120 s, Recap = full session, Notes = full session. Configurable in advanced settings. | P0 |
| CTX-003 | The builder shall enforce a token budget per tier (default Fast: 8k input tokens, Smart: 32k), trimming in this order: older transcript, reference chunks, résumé, profile. | P0 |
| CTX-004 | For Recap and Notes on sessions longer than the budget, the system shall use rolling summaries: summarise every 10 minutes of transcript in the background with the Fast tier and store the summaries, then combine summaries plus the latest raw transcript. | P1 |
| CTX-005 | Transcript shall be formatted as lines `[mm:ss] Them: ...` / `[mm:ss] You: ...`. | P0 |
| CTX-006 | Prompt templates shall live in `src-tauri/src/context/prompts/*.md`, embedded at compile time, with optional user overrides stored in settings (P2). | P0 |
| CTX-007 | Mode output formats: Say = 1 to 3 short, ready-to-speak options plus optional bullet facts; Assist = direct help focused on what is on screen; Recap = bullet summary; Code = sections "Problem", "Approach", "Code", "Complexity", "Edge cases"; Notes = "Summary", "Key points", "Decisions", "Action items (owner, due if stated)", "Follow-ups". | P0 |
| CTX-008 | Images shall only be sent to models marked as vision-capable in the model config. If the selected model is not vision-capable, the system shall warn and offer to switch tier or send text only. | P0 |

### 4.10 LLM providers (LLM)

#### 4.10.1 Provider abstraction

```rust
#[async_trait::async_trait]
pub trait LlmProvider: Send + Sync {
    fn id(&self) -> ProviderId;
    async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError>;
    async fn test(&self) -> Result<(), LlmError>;
    async fn stream(
        &self,
        req: ChatRequest,
        cancel: tokio_util::sync::CancellationToken,
    ) -> Result<BoxStream<'static, Result<ChatDelta, LlmError>>, LlmError>;
}

pub struct ChatRequest {
    pub model: String,
    pub system: String,
    pub messages: Vec<ChatMessage>,     // role + parts (text | image)
    pub max_output_tokens: u32,
    pub temperature: Option<f32>,
}

pub enum ChatDelta {
    Text(String),
    Usage { input_tokens: u32, output_tokens: u32 },
    Done,
}
```

| ID | Requirement | Priority |
|---|---|---|
| LLM-001 | The system shall implement adapters for: OpenAI, Anthropic, Google Gemini, Azure AI Foundry, OpenCode Go, and a generic OpenAI-compatible adapter used for Groq, DeepSeek, Cerebras, Ollama, LM Studio, OpenRouter and custom base URLs. | P0 |
| LLM-002 | All adapters shall stream responses (SSE or chunked JSON) and emit `ChatDelta::Text` as soon as each chunk arrives. | P0 |
| LLM-003 | The Core shall forward deltas to the UI through a Tauri 2 `ipc::Channel<ResponseEvent>` bound to the request, not through global events, to keep ordering and avoid cross-talk. | P0 |
| LLM-004 | Every request shall be cancellable. Cancelling shall drop the HTTP stream within 200 ms and mark the response as cancelled in the session. | P0 |
| LLM-005 | Only one AI request per panel shall run at a time. A new request shall cancel the previous one unless it is a follow-up in the same thread. | P0 |
| LLM-006 | The user shall configure two tiers (Fast, Smart), each as provider + model + max output tokens + temperature + vision flag. | P0 |
| LLM-007 | Timeouts: connect 10 s, first token 30 s (Smart: 60 s), idle between chunks 30 s. On timeout the user shall see a clear error and a Retry button. | P0 |
| LLM-008 | Errors shall be mapped to user-facing categories: invalid key, quota/rate limit, model not found, content refused, network, server error, timeout. | P0 |
| LLM-009 | On HTTP 429 or 5xx before any token is received, the system shall retry once after the `Retry-After` delay (or 2 s). No automatic retry after tokens have started. | P1 |
| LLM-010 | Token usage, latency to first token and total latency shall be recorded per exchange (local only) for the user's own reference. | P1 |
| LLM-011 | "Test connection" shall send a minimal request (or list models) and report success, latency or the mapped error. | P0 |

#### 4.10.2 OpenCode Go provider

OpenCode Go is served from its own base URL, `https://opencode.ai/inference/go`, and every Go text model can be called through the OpenAI Chat Completions path, with the gateway translating to the model's native API where needed. Authentication is a Bearer token. This lets the Go adapter reuse the OpenAI-compatible adapter and add Go-specific behaviour on top.

| ID | Requirement | Priority |
|---|---|---|
| OCG-001 | The system shall provide a built-in `opencode_go` provider, selectable in Settings without typing a base URL. | P0 |
| OCG-002 | Chat requests shall be sent to `https://opencode.ai/inference/go/openai/v1/chat/completions` with `stream: true` and header `Authorization: Bearer <key>`, using the `openai_compat` streaming parser. | P0 |
| OCG-003 | The model list shall be fetched from `https://opencode.ai/inference/go/v1/models` (OpenAI list shape) when the user opens the model picker, cached for 24 hours, with a manual refresh button and manual model-ID entry as fallback. | P0 |
| OCG-004 | Every Go request shall send `User-Agent: Veilr/<version> (+https://github.com/<owner>/veilr)`, never a generic HTTP library user agent. | P0 |
| OCG-005 | Every Go request shall send `x-opencode-session: <id>`, where `<id>` is stable for one conversation: the AI thread ID for follow-ups, otherwise the Veilr session ID. Requests made outside a session (for example "Test connection") shall use a per-launch UUID. | P0 |
| OCG-006 | The system should read the user's allowance from `https://opencode.ai/inference/go/v1/usage` (same Bearer key) when Settings opens, after each session ends, and at most every 5 minutes while a session is active, and show usage against the 5-hour, weekly and monthly limits. | P1 |
| OCG-007 | When usage reaches 90% of any Go limit, the panel shall show a warning badge. | P1 |
| OCG-008 | When Go returns a limit or quota error, the system shall map it to the "quota/rate limit" category (LLM-008) and, if "fall back on Go limits" is on (default on), retry the request once on the other tier's provider if that provider is not also Go, telling the user it did so. | P1 |
| OCG-009 | Vision support is not reported per model by the Go model list. Each Go model shall default to `vision: false`, and the user may mark a model as vision-capable. "Test connection" shall offer an optional vision check that sends a tiny test image and sets the flag if the model answers correctly. | P1 |
| OCG-010 | When the user selects Go for a tier used by Say, Assist, Ask, Recap or Notes, Settings shall show a one-time notice that Go is designed for coding-agent traffic and that its terms apply. | P0 |
| OCG-011 | Go Free models that only work inside OpenCode (HTTP 403 for other clients) shall be hidden from the model picker when the list marks them as free, or reported clearly if a 403 is returned. | P1 |
| OCG-012 | Go endpoint paths and headers shall be defined as constants in `opencode_go.rs` so they can be updated in one place if OpenCode changes them. | P0 |

### 4.11 Assistance modes (MOD)

| ID | Requirement | Priority |
|---|---|---|
| MOD-001 | **Say**: builds context from the transcript window with emphasis on the latest "Them" segments and streams suggested replies. If there is no "Them" speech in the window, it shall say so instead of guessing. | P0 |
| MOD-002 | **Assist**: captures a screenshot, builds context with transcript and personal context, and streams help. | P0 |
| MOD-003 | **Ask**: focuses the input field; on submit, sends the typed question with transcript (toggle) and screenshot (toggle, default off). | P0 |
| MOD-004 | **Recap**: summarises the session so far (CTX-004 for long sessions). | P0 |
| MOD-005 | **Code**: captures screenshot(s) and requests the structured coding answer in the user's preferred language. Uses the Smart tier by default (configurable). | P0 |
| MOD-006 | **Follow-up**: after any response, the user may type a follow-up that continues the same thread with prior messages included. | P1 |
| MOD-007 | Each response shall show mode, tier, model name and a copy button. | P0 |

### 4.12 Sessions, recovery and notes (SES)

| ID | Requirement | Priority |
|---|---|---|
| SES-001 | A session shall start on "Start session" (tray, panel button or first listen action) and end on "End session" or app quit (with confirmation). | P0 |
| SES-002 | Session state shall be stored with status `active`, `ended` or `recovered`. A heartbeat timestamp shall be updated every 10 s while active. | P0 |
| SES-003 | On launch, any session with status `active` shall be treated as interrupted. The system shall show a recovery prompt: "Resume", "End and generate notes" or "Keep as is". | P0 |
| SES-004 | On end, the system shall generate notes with the Smart tier (configurable) in the background, store them, and notify the user when ready. If generation fails, the session shall still end and notes can be regenerated later. | P0 |
| SES-005 | The library shall list sessions with title, date, duration and first line of summary; support full-text search across transcripts and notes (SQLite FTS5); and allow rename and delete. | P0 |
| SES-006 | Default session titles shall be `Session dd Mon yyyy HH:mm`, and the notes generator shall propose a better title the user can accept. | P1 |
| SES-007 | Export shall produce a Markdown file with metadata, notes, AI exchanges (optional) and the full transcript. | P1 |
| SES-008 | Retention setting: keep forever (default) or delete sessions older than N days, checked at startup. | P2 |
| SES-009 | "Delete all data" shall remove the database, models (optional) and logs, and remove all Veilr keys from Credential Manager after confirmation. | P0 |

### 4.13 Settings and secrets (SET)

| ID | Requirement | Priority |
|---|---|---|
| SET-001 | Non-secret settings shall be stored as JSON in the `settings` table with a schema version, and validated on load with defaults for missing fields. | P0 |
| SET-002 | API keys shall be stored with the `keyring` crate under service `veilr` and account `<provider_id>`. Keys shall be loaded only when needed and never sent to the UI after saving (the UI shows a masked value). | P0 |
| SET-003 | Logs shall redact anything matching key patterns and all `Authorization`, `x-api-key` and `api-key` headers. | P0 |
| SET-004 | Settings sections: Providers, Models (tiers), Transcription, Audio devices, Hotkeys, Personal context, Sessions and privacy, Appearance, Advanced (prompts, budgets, timeouts), About. | P0 |
| SET-005 | Settings export/import shall exclude keys. | P2 |

### 4.14 Onboarding (ONB)

| ID | Requirement | Priority |
|---|---|---|
| ONB-001 | On first launch, the system shall show the onboarding wizard: Welcome and responsible-use notice (must acknowledge), audio devices and level test, transcription choice (local with model download, or cloud with key), AI provider key and tier setup with test, hotkey overview, capture test. | P0 |
| ONB-002 | Each step shall be skippable except the responsible-use acknowledgement. | P1 |

---

## 5. External Interface Requirements

### 5.1 User interface

- Built with React + TypeScript, styled with Tailwind CSS (or CSS modules), Markdown rendered with `react-markdown` plus a code highlighter (for example Shiki or highlight.js).
- Overlay default size 420 x 560 px, minimum 320 x 200 px.
- The overlay root background is transparent; the panel card uses a semi-transparent dark surface with blur where supported.
- All interactive elements are keyboard reachable; text contrast meets WCAG AA at 100% opacity.

### 5.2 IPC contract (UI and Core)

#### 5.2.1 Commands (UI to Core)

| Command | Args | Returns |
|---|---|---|
| `session_start` | `{ title?: string }` | `SessionSummary` |
| `session_end` | `{ id }` | `SessionSummary` |
| `session_list` | `{ query?, limit, offset }` | `SessionSummary[]` |
| `session_get` | `{ id }` | `SessionDetail` |
| `session_rename` / `session_delete` / `session_export` | `{ id, ... }` | `void` / file path |
| `listening_set` | `{ mic: bool, system: bool }` | `ListeningState` |
| `ai_run` | `{ mode, tier?, text?, include_screen?, include_transcript?, thread_id?, on_event: Channel<ResponseEvent> }` | `{ request_id }` |
| `ai_cancel` | `{ request_id }` | `void` |
| `providers_list` / `provider_save` / `provider_test` / `provider_models` | provider config | results |
| `opencode_go_usage` | none | `{ fiveHour, weekly, monthly }` (used and limit for each) |
| `secret_set` / `secret_delete` | `{ provider_id, value? }` | `void` |
| `settings_get` / `settings_set` | `Settings` | `Settings` |
| `devices_list` | none | `AudioDevices` |
| `stt_models_list` / `stt_model_download` / `stt_model_delete` | `{ model_id }` | progress via event |
| `personal_set_profile` / `personal_upload` / `personal_list` / `personal_delete` | file path or text | `PersonalDoc[]` |
| `capture_test` | none | `{ passed: bool, thumbnail_b64 }` |
| `overlay_set` | `{ click_through?, opacity?, layout? }` | `OverlayState` |
| `data_wipe` | `{ include_models: bool }` | `void` |

#### 5.2.2 Events (Core to UI)

| Event | Payload |
|---|---|
| `transcript://segment` | `{ session_id, segment_id, channel, text, is_final, t_start_ms, t_end_ms? }` |
| `audio://levels` | `{ mic_rms, system_rms }` |
| `state://listening` | `ListeningState` |
| `state://session` | `SessionSummary \| null` |
| `state://overlay` | `OverlayState` |
| `hotkey://action` | `{ action }` (for UI-side effects such as focusing the input) |
| `stt://status` | `{ engine, status, message? }` |
| `model://download` | `{ model_id, bytes_done, bytes_total, status }` |
| `notes://ready` | `{ session_id }` |
| `opencode_go://usage` | `{ fiveHour, weekly, monthly, warning: bool }` |
| `error://user` | `{ code, message, action? }` |

#### 5.2.3 Response channel events

```ts
type ResponseEvent =
  | { type: "started"; requestId: string; mode: Mode; tier: Tier; model: string }
  | { type: "delta"; text: string }
  | { type: "usage"; inputTokens: number; outputTokens: number }
  | { type: "done"; firstTokenMs: number; totalMs: number }
  | { type: "cancelled" }
  | { type: "error"; code: ErrorCode; message: string };
```

TypeScript types shall be generated from Rust types (for example with `specta` + `tauri-specta`, or `ts-rs`) so both sides stay in sync.

### 5.3 Hardware interfaces

- Audio input and output endpoints via WASAPI.
- Displays via the OS capture API used by the screen capture crate.

### 5.4 Software and network interfaces

| Interface | Protocol | Notes |
|---|---|---|
| OpenAI | HTTPS REST + SSE | Chat/Responses API, audio transcription |
| Anthropic | HTTPS REST + SSE | Messages API, `x-api-key`, `anthropic-version` headers |
| Google Gemini | HTTPS REST + SSE (`streamGenerateContent?alt=sse`) | Text, image and audio input |
| Azure AI Foundry | HTTPS REST + SSE | Deployment-based URLs, `api-key` header |
| OpenAI-compatible | HTTPS/HTTP REST + SSE | Custom base URL, optional key |
| Deepgram | WSS live streaming | Linear16 PCM 16 kHz, interim results |
| Groq STT | HTTPS REST | OpenAI-compatible transcription endpoint |
| Ollama | HTTP on 127.0.0.1 | Through OpenAI-compatible adapter |
| OpenCode Go | HTTPS REST + SSE | Base `https://opencode.ai/inference/go`; chat at `/openai/v1/chat/completions`, models at `/v1/models`, usage at `/v1/usage`; Bearer auth; `x-opencode-session` and Veilr user agent required (section 4.10.2) |
| GitHub Releases | HTTPS | Updater manifest (P2) and model manifest hosting |

Exact endpoint paths and model names shall be kept in adapter code and verified against current provider docs at implementation time, since they change over time.

All outbound HTTPS shall use `rustls` with the OS certificate store (`rustls-native-certs`) so corporate proxies with custom CAs work. The system should honour `HTTPS_PROXY`.

---

## 6. Data Requirements

### 6.1 Storage locations

| Data | Location |
|---|---|
| Database | `%APPDATA%\com.veilr.app\veilr.db` (Tauri `app_data_dir`) |
| Whisper models | `%APPDATA%\com.veilr.app\models\` |
| Logs | `%LOCALAPPDATA%\com.veilr.app\logs\` (rotating, 7 days, 10 MB max each) |
| Secrets | Windows Credential Manager, service `veilr` |

### 6.2 SQLite schema (v1)

```sql
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;

CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);

CREATE TABLE settings (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  schema_version INTEGER NOT NULL,
  json TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE sessions (
  id TEXT PRIMARY KEY,                 -- UUID v7
  title TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('active','ended','recovered')),
  started_at TEXT NOT NULL,
  ended_at TEXT,
  heartbeat_at TEXT NOT NULL,
  stt_engine TEXT NOT NULL,
  personal_context_on INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE segments (
  id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  channel TEXT NOT NULL CHECK (channel IN ('you','them')),
  t_start_ms INTEGER NOT NULL,
  t_end_ms INTEGER NOT NULL,
  text TEXT NOT NULL,
  engine TEXT NOT NULL,
  is_echo INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX idx_segments_session_time ON segments(session_id, t_start_ms);

CREATE TABLE exchanges (
  id TEXT PRIMARY KEY,
  session_id TEXT REFERENCES sessions(id) ON DELETE CASCADE,
  thread_id TEXT,
  mode TEXT NOT NULL,
  tier TEXT NOT NULL,
  provider TEXT NOT NULL,
  model TEXT NOT NULL,
  user_text TEXT,
  response_text TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('done','cancelled','error')),
  error_code TEXT,
  input_tokens INTEGER,
  output_tokens INTEGER,
  first_token_ms INTEGER,
  total_ms INTEGER,
  created_at TEXT NOT NULL
);

CREATE TABLE rolling_summaries (
  id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  t_from_ms INTEGER NOT NULL,
  t_to_ms INTEGER NOT NULL,
  text TEXT NOT NULL
);

CREATE TABLE notes (
  session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
  suggested_title TEXT,
  markdown TEXT NOT NULL,
  model TEXT NOT NULL,
  created_at TEXT NOT NULL
);

CREATE TABLE personal_docs (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL CHECK (kind IN ('profile','resume','reference')),
  name TEXT NOT NULL,
  text TEXT NOT NULL,
  char_count INTEGER NOT NULL,
  created_at TEXT NOT NULL
);

CREATE TABLE personal_chunks (
  id TEXT PRIMARY KEY,
  doc_id TEXT NOT NULL REFERENCES personal_docs(id) ON DELETE CASCADE,
  ord INTEGER NOT NULL,
  text TEXT NOT NULL
);

CREATE VIRTUAL TABLE fts_segments USING fts5(text, content='segments', content_rowid='rowid');
CREATE VIRTUAL TABLE fts_notes USING fts5(markdown, content='notes', content_rowid='rowid');
CREATE VIRTUAL TABLE fts_chunks USING fts5(text, content='personal_chunks', content_rowid='rowid');
-- plus triggers to keep FTS tables in sync
```

### 6.3 Settings JSON (shape)

```json
{
  "schemaVersion": 1,
  "tiers": {
    "fast":  { "provider": "groq",      "model": "<model-id>", "maxOutputTokens": 600,  "temperature": 0.4, "vision": false },
    "smart": { "provider": "opencode_go", "model": "<go-model-id>", "maxOutputTokens": 2000, "temperature": 0.3, "vision": false }
  },
  "opencodeGo": { "fallbackOnLimits": true, "modeNoticeShown": false, "visionModels": [] },
  "providers": [
    { "id": "openai_compat:ollama", "kind": "openai_compat", "baseUrl": "http://127.0.0.1:11434/v1", "requiresKey": false }
  ],
  "stt": { "engine": "whisper_local", "localModel": "base.en-q5", "language": "en", "vadSilenceMs": 700, "threads": 9 },
  "audio": { "micDeviceId": null, "outputDeviceId": null, "micEnabled": true, "systemEnabled": true },
  "overlay": { "opacity": 0.92, "layout": "expanded", "excludeSettingsFromCapture": true },
  "hotkeys": { "toggleOverlay": "Ctrl+\\", "say": "Ctrl+Enter" },
  "personal": { "enabled": true },
  "coding": { "language": "python", "tier": "smart" },
  "context": { "sayWindowSec": 90, "assistWindowSec": 120, "fastBudgetTokens": 8000, "smartBudgetTokens": 32000 },
  "privacy": { "attachScreenshotsToSession": false, "retentionDays": null },
  "onboardingComplete": false
}
```

---

## 7. Non-Functional Requirements

### 7.1 Performance (measured on reference hardware, section 2.4)

| ID | Requirement |
|---|---|
| PER-001 | Cold start to overlay ready: 2 s or less (excluding whisper model load). |
| PER-002 | Hotkey press to visible panel reaction: 100 ms or less. |
| PER-003 | Time to first token (cloud Fast tier, good network): p50 at most 2 s, p95 at most 4 s, measured from hotkey press. Context building shall take 50 ms or less of that. |
| PER-004 | Cloud STT: end of speech to final segment on panel, p50 at most 1.5 s. |
| PER-005 | Local STT with `base.en` q5: end of utterance to final segment, p50 at most 4 s for utterances up to 10 s. |
| PER-006 | Idle memory (overlay shown, cloud STT, no local model loaded): at most 200 MB total across Core and WebView2 processes. |
| PER-007 | CPU while listening with cloud STT: at most 5% average on the reference CPU. With local STT: at most 40% average during speech. |
| PER-008 | Screenshot capture and encode: 300 ms or less for a 1920 x 1080 display. |
| PER-009 | UI shall render streamed tokens at 60 fps without dropped frames for responses up to 2,000 tokens (batch DOM updates per animation frame). |

### 7.2 Reliability

| ID | Requirement |
|---|---|
| REL-001 | After a crash or power loss, at most the last 5 seconds of finalised transcript may be lost (TRN-002). |
| REL-002 | Audio device loss shall not crash the app; the affected channel shall show "disconnected" and recover when a device is available. |
| REL-003 | Provider failures shall never crash the app or end a session. |
| REL-004 | Panics in worker tasks shall be caught, logged and surfaced as user errors; the affected subsystem shall restart. A global panic hook shall flush the DB writer before exit. |
| REL-005 | A 3 hour session shall run without memory growth above 50 MB beyond the start (transcript kept in DB, in-memory window capped). |

### 7.3 Security and privacy

| ID | Requirement |
|---|---|
| SEC-001 | Tauri capabilities shall grant each window only the commands it needs (overlay cannot call `data_wipe`, for example). |
| SEC-002 | The UI shall be served from bundled assets only; Content Security Policy shall block remote scripts. External links open in the default browser. |
| SEC-003 | No telemetry, analytics or crash reporting shall be sent anywhere. Crash logs stay local; the user may attach them to GitHub issues manually. |
| SEC-004 | Keys handled per SET-002 and SET-003. |
| SEC-005 | Markdown rendering shall sanitise HTML in model output (no raw HTML execution). |
| SEC-006 | Downloaded whisper models shall be checksum-verified before loading. |
| SEC-007 | Local OpenAI-compatible endpoints over plain HTTP shall be allowed only for `localhost`/`127.0.0.1`/`::1`, unless the user explicitly confirms another host. |

### 7.4 Usability and accessibility

| ID | Requirement |
|---|---|
| USA-001 | A new user shall complete onboarding with a cloud provider in under 5 minutes. |
| USA-002 | All error messages shall say what happened and what to do next, in plain English. |
| USA-003 | Panel font size shall be adjustable (12 to 20 px). |
| USA-004 | Status of listening, session and click-through shall be visible at all times in the header. |

### 7.5 Maintainability

| ID | Requirement |
|---|---|
| MNT-001 | Each provider and STT engine shall live in its own module behind the traits in sections 4.5.1 and 4.10.1. Adding a new OpenAI-compatible provider shall need no new Rust code (config only). |
| MNT-002 | `cargo clippy -- -D warnings`, `cargo fmt --check`, ESLint and Prettier shall pass in CI. |
| MNT-003 | Public Rust items shall have doc comments; the repo shall include `ARCHITECTURE.md` and `CONTRIBUTING.md`. |
| MNT-004 | IPC types shall be generated from Rust (section 5.2.3). |

### 7.6 Portability

| ID | Requirement |
|---|---|
| POR-001 | Windows-specific code (WDA, WASAPI loopback, Credential Manager) shall be isolated behind `#[cfg(target_os = "windows")]` modules with traits, so macOS support can be added later without restructuring. |

### 7.7 Licensing

| ID | Requirement |
|---|---|
| LIC-001 | The repository shall include an MIT `LICENSE` and a `THIRD_PARTY_NOTICES` file generated from dependencies (for example with `cargo-about`). |
| LIC-002 | `cargo-deny` shall fail CI on disallowed licenses (CON-05). |
| LIC-003 | Whisper model files are downloaded, not bundled, and their licenses shall be linked in the model picker. |

---

## 8. Error Handling

| Situation | Behaviour |
|---|---|
| No provider configured | Panel shows "Add an AI provider to get started" with a Settings button. |
| Invalid API key (401/403) | Error "Your <Provider> key was rejected." with "Open settings" action. No retry. |
| Rate limit / quota (429) | Error with wait time if known; one retry before first token (LLM-009). |
| Network down | Error "No internet connection." Local STT keeps working; cloud STT retries with backoff. |
| Model not vision-capable | Warning with options: switch tier, send without screenshot, cancel. |
| Mic permission denied | Onboarding and panel show steps to enable mic access in Windows Settings > Privacy > Microphone. |
| Loopback device missing | "System audio unavailable" on the "Them" channel; mic continues. |
| Whisper model missing or corrupt | Offer re-download; fall back to cloud STT if configured. |
| DB write failure | Retry 3 times, then show a persistent warning and keep segments in memory; offer export of the in-memory transcript. |
| WDA call failed | Warning banner "Veilr may be visible in screen shares on this system." with a link to docs. |

---

## 9. Build, Packaging and Release

| ID | Requirement |
|---|---|
| BLD-001 | Build with `cargo tauri build` producing an NSIS installer (`.exe`) and optionally an MSI. |
| BLD-002 | whisper.cpp shall be compiled and statically linked through `whisper-rs` with AVX2 enabled; a non-AVX2 fallback build may be provided later. |
| BLD-003 | GitHub Actions CI on `windows-latest`: fmt, clippy, unit tests, frontend lint and tests, `cargo-deny`, build artefacts on every PR. |
| BLD-004 | Tagged releases (`v*`) shall build and publish installers and SHA-256 checksums to GitHub Releases. |
| BLD-005 | Code signing is optional for v1 (see PRD open questions). If unsigned, the README shall explain the SmartScreen prompt. |
| BLD-006 | Installer size without whisper models: under 25 MB. |
| BLD-007 | Versioning follows SemVer. A `CHANGELOG.md` shall be kept using Keep a Changelog format. |

---

## 10. Testing and Verification

### 10.1 Test levels

| Level | Scope | Tools |
|---|---|---|
| Unit (Rust) | Context builder, token budgeting, chunking, BM25 ranking, SSE parsing, error mapping, settings migration, echo detection | `cargo test`, `insta` snapshots for prompts |
| Provider contract | Each adapter against recorded HTTP/SSE fixtures (no live keys in CI), including OpenCode Go header checks (user agent, `x-opencode-session`) and usage parsing | `wiremock` |
| STT | Local whisper on short WAV fixtures; Deepgram adapter against a mock WebSocket server | `cargo test` (feature-gated for model files) |
| Integration | Session lifecycle, crash recovery (kill process mid-write, relaunch), DB migrations | Rust integration tests |
| UI | Components, streaming renderer, settings forms | Vitest + Testing Library |
| End-to-end | Onboarding, hotkeys, Ask flow | WebdriverIO with `tauri-driver` (Windows) |
| Manual | Capture exclusion in OBS, Windows Snipping Tool, Teams, Google Meet (Chrome), Zoom (each capture mode), Discord | Checklist in `docs/testing/capture-matrix.md` |
| Performance | PER-001 to PER-009 on reference hardware | Scripted runs with `tracing` timings |

### 10.2 Acceptance criteria for v1.0.0

1. All P0 requirements implemented and verified.
2. Capture matrix recorded with results for each tested app and mode.
3. A 60 minute two-person test call completed with: live transcript on both channels, at least 10 AI requests across all modes, notes generated on end, and a forced crash at minute 30 recovered without losing more than 5 s of transcript.
4. PER-003, PER-004, PER-005 and PER-006 targets met at p50.
5. CI green, `cargo-deny` clean, README with install, setup, privacy and responsible-use sections.

---

## 11. Traceability (PRD to SRS)

| PRD feature group | SRS requirements |
|---|---|
| 6.1 Overlay panel (F-OV) | OVL-001 to OVL-012, HKY-001 to HKY-004 |
| 6.2 Audio and transcription (F-AU) | AUD-001 to AUD-009, VAD-001 to VAD-003, STT-001 to STT-011, TRN-001 to TRN-004 |
| 6.3 AI assistance (F-AI) | CTX-001 to CTX-008, LLM-001 to LLM-011, MOD-001 to MOD-007 |
| 6.4 Coding help (F-CD) | SCR-001 to SCR-006, MOD-005, CTX-007 |
| 6.5 Meeting memory (F-MM) | SES-001 to SES-009, CTX-004, REL-001 |
| 6.6 Personal context (F-PC) | PCX-001 to PCX-008 |
| 6.7 Providers and settings (F-PR) | LLM-001, LLM-006, LLM-011, OCG-001 to OCG-012, SET-001 to SET-005 |
| 6.8 Onboarding (F-ON) | ONB-001, ONB-002 |
| 8 Privacy | AUD-009, SCR-004, SEC-001 to SEC-007, SET-002, SET-003 |
| 9 Success metrics | PER-001 to PER-009, REL-001, BLD-006 |

---

## 12. Appendix A: Implementation notes for risky areas

### A.1 Capture exclusion

```rust
#[cfg(target_os = "windows")]
pub fn exclude_from_capture(window: &tauri::WebviewWindow) -> Result<(), WindowError> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_MONITOR,
    };
    let hwnd = HWND(window.hwnd()?.0);
    unsafe {
        if SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE).is_err() {
            SetWindowDisplayAffinity(hwnd, WDA_MONITOR)?;
            return Err(WindowError::FallbackToMonitor);
        }
    }
    Ok(())
}
```

Call this after the window is created and again after any operation that recreates the native window. Exact type wrappers depend on the `windows` crate version; adjust at implementation time.

### A.2 Loopback capture

- Open the default (or chosen) render endpoint with `IAudioClient` in shared mode with `AUDCLNT_STREAMFLAGS_LOOPBACK`, using the endpoint's mix format (usually 48 kHz float stereo).
- When nothing is playing, WASAPI loopback delivers no packets. The capture loop shall treat this as silence (fill timeline gaps) so segment timestamps stay aligned with wall-clock time.
- Downmix to mono and resample with `rubato` in the worker task, not in the capture callback.

### A.3 Echo handling

Headphones are the recommended setup. Without them, STT-011 provides a basic text-level echo filter. True acoustic echo cancellation is out of scope for v1.

### A.4 Streaming render in the UI

Accumulate deltas in a ref and flush to React state once per `requestAnimationFrame`. Re-parse Markdown only on flush. Auto-scroll only if the user is already at the bottom.

---

## 13. Appendix B: Open technical questions

1. Silero VAD (via ONNX Runtime) versus WebRTC VAD: compare accuracy, CPU use and binary size during M1.
2. `xcap` versus `windows-capture` (Windows Graphics Capture): compare speed and multi-monitor reliability during M0.
3. Whether to use the Tauri `contentProtected` window option instead of a direct `SetWindowDisplayAffinity` call, depending on which flag the current Tauri/tao version applies on Windows.
4. Whether Deepgram should share one WebSocket with two channels (multichannel mode) instead of two connections.
5. Whether to ship a tiny whisper model inside the installer (PRD open question 4).
6. The exact JSON shape of OpenCode Go's `/v1/usage` response, and whether the Go model list marks free or vision-capable models. Confirm against a live Go key during M2.
7. Whether Go's native Anthropic (`/anthropic/v1/messages`) or Gemini paths give better streaming or image handling for those model families than the translated Chat Completions path.
