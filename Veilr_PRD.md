# Veilr: Product Requirements Document (PRD)

| Field | Value |
|---|---|
| Product | Veilr |
| Document | Product Requirements Document |
| Version | 1.1 (Draft, adds OpenCode Go) |
| Date | 26 November 2026 |
| Author | Caleb Mensah |
| Status | Draft for review |
| Companion doc | Veilr_SRS.md (Software Requirements Specification) |
| Reference project | cue (github.com/Blueturboguy07/cue), used as a feature and behaviour reference only |

---

## 1. Overview

### 1.1 Summary

Veilr is a free, open-source, Windows desktop AI copilot written in Rust (Tauri 2). It floats a small, transparent panel over the screen, listens to the user's microphone and the meeting's audio, reads the screen on demand, and streams helpful suggestions from an AI model of the user's choice in real time. The panel is designed to stay out of screen shares so the user can see it while others in the call cannot.

Veilr is a ground-up Rust rebuild inspired by cue and Cluely. It keeps everything local: no accounts, no hosted backend, no telemetry. Users bring their own API keys, or run transcription and models locally.

### 1.2 Problem

During live conversations (sales calls, client meetings, technical discussions, lectures, standups) people often need quick help: a good reply, a fact, a summary of what was just said, or a breakdown of a problem on screen. Existing tools in this space are either:

- Closed, paid subscriptions that send audio and screen data to the vendor's servers, or
- Open-source but built on Electron, which is heavy on RAM and CPU, especially on mid-range laptops without a GPU.

### 1.3 Vision

A lightweight, private, fast copilot that feels like a quiet voice behind a veil: always there, never in the way, and never visible to anyone but you.

### 1.4 Why this project (portfolio angle)

Veilr is a public portfolio project. It demonstrates:

- Systems programming in Rust (audio capture, Win32 window APIs, async streaming, FFI with whisper.cpp)
- Real-time pipelines (audio to text to LLM to UI with low latency)
- Clean provider abstraction across many AI APIs
- Desktop product design and packaging for real users

---

## 2. Goals and Non-Goals

### 2.1 Goals (v1)

| ID | Goal |
|---|---|
| G1 | Ship a stable Windows 10/11 build that installs from a GitHub Release in under 2 minutes. |
| G2 | Deliver live, streaming suggestions from conversation audio and the screen with a first token in under 2 seconds on cloud providers. |
| G3 | Support bring-your-own-key access to many AI providers through one consistent interface. |
| G4 | Offer both local (whisper.cpp) and cloud transcription, selectable by the user. |
| G5 | Keep the overlay hidden from screen capture using OS-enforced window flags. |
| G6 | Store all user data locally, with no accounts and no telemetry. |
| G7 | Use noticeably less memory than an equivalent Electron app. |
| G8 | Publish under the MIT license with clean, documented, contributor-friendly code. |

### 2.2 Non-Goals (v1)

- macOS or Linux support (planned later, see Section 11).
- User accounts, cloud sync, team features or payments.
- A Veilr-hosted AI or transcription service.
- A mobile app.
- Speaker diarization beyond the two built-in channels ("You" and "Them").
- Training or fine-tuning any model.
- Guaranteed invisibility on every capture tool. Hiding relies on an OS flag and some apps or capture modes may ignore it.

---

## 3. Target Users

### 3.1 Primary personas

**P1. The professional on calls**
Consultant, salesperson, account manager or founder who spends hours on Zoom, Google Meet or Teams. Wants quick, well-phrased replies, facts and a clean recap after each call.

**P2. The developer**
Engineer in technical discussions, pair sessions or debugging calls. Wants to screenshot a problem and get an approach, code and complexity analysis instantly.

**P3. The student**
Watches lectures, joins study groups and online classes. Wants live notes, explanations of what's on screen and a recap at the end.

**P4. The privacy-conscious power user**
Wants AI help but refuses to send data to an unknown vendor. Prefers local transcription, their own API keys, or a local Ollama model.

**P5. The open-source contributor**
Rust or frontend developer who finds the repo on GitHub, wants to read clean code, file issues or add a provider.

---

## 4. Responsible Use Position

Veilr is a productivity and accessibility tool. The project will:

- State clearly in the README and onboarding that using a hidden assistant in proctored exams, job interviews, recorded meetings or anywhere it breaks rules, laws or consent requirements is the user's responsibility and may violate those rules.
- Not market Veilr as a way to cheat on exams or interviews.
- Remind users that recording or transcribing other people may require their consent depending on local law.
- Be honest that screen-share hiding is best-effort and not guaranteed.

---

## 5. User Stories

### 5.1 Live assistance

| ID | As a... | I want to... | So that... |
|---|---|---|---|
| US-01 | professional | press one hotkey and get a suggested reply to what the other person just said | I can respond confidently without a long pause |
| US-02 | user | ask a typed question about my screen or the conversation | I get targeted help without leaving the call |
| US-03 | user | trigger "smart assist" that looks at my screen and recent conversation together | Veilr helps with whatever is in front of me |
| US-04 | user | switch between a fast model and a smarter model with a toggle | I can trade speed for quality when it matters |
| US-05 | user | see responses stream in word by word | I can start reading before the answer is done |

### 5.2 Meeting memory

| ID | As a... | I want to... | So that... |
|---|---|---|---|
| US-06 | professional | see a live transcript labelled "You" and "Them" | I can scroll back to what was said |
| US-07 | user | ask for a recap at any time during the meeting | I can catch up after zoning out |
| US-08 | user | get meeting notes with a summary, action items and follow-ups when I end a session | I don't have to write notes manually |
| US-09 | user | have my transcript recovered if the app crashes | I never lose a meeting |
| US-10 | user | browse, search, rename, export and delete past sessions | my history stays useful and under my control |

### 5.3 Coding help

| ID | As a... | I want to... | So that... |
|---|---|---|---|
| US-11 | developer | screenshot a coding problem with a hotkey | I get an approach, working code and time/space complexity |
| US-12 | developer | choose the target programming language | the code matches what I'm working in |
| US-13 | developer | ask follow-up questions about the solution | I can refine it without starting over |

### 5.4 Personal context

| ID | As a... | I want to... | So that... |
|---|---|---|---|
| US-14 | user | upload my résumé or write a short profile about myself | answers about my background sound like me and are accurate |
| US-15 | user | add reference documents (product sheet, pricing notes, project brief) | Veilr can answer using my material |
| US-16 | user | turn personal context on or off per session | I control when it's used |

### 5.5 Setup and control

| ID | As a... | I want to... | So that... |
|---|---|---|---|
| US-17 | new user | finish setup in a guided first-run flow | I'm productive in minutes |
| US-18 | user | add API keys for any supported provider and test them | I know they work before a meeting |
| US-19 | user | pick local or cloud transcription | I can choose between privacy and speed |
| US-23 | OpenCode Go subscriber | paste my Go key once and pick any Go model for the Fast and Smart tiers | I can use the subscription I already pay for instead of separate per-token keys |
| US-24 | OpenCode Go subscriber | see how much of my Go allowance is left | I don't hit a limit in the middle of a meeting |
| US-20 | user | hide, show, move and resize the panel with hotkeys | it never blocks what I'm doing |
| US-21 | user | make the panel click-through | I can click things behind it |
| US-22 | user | check whether the panel is hidden from capture | I trust it before sharing my screen |

---

## 6. Feature Requirements (v1)

Priority: **P0** = must ship in v1, **P1** = should ship in v1, **P2** = nice to have.

### 6.1 Overlay panel

| ID | Requirement | Priority |
|---|---|---|
| F-OV-01 | Frameless, transparent, always-on-top panel that does not appear in the taskbar. | P0 |
| F-OV-02 | Panel excluded from screen capture using the Windows `WDA_EXCLUDEFROMCAPTURE` display affinity. | P0 |
| F-OV-03 | Click-through mode toggled by hotkey, with a visible indicator when active. | P0 |
| F-OV-04 | Show/hide, move and resize via hotkeys and drag handle. | P0 |
| F-OV-05 | Adjustable opacity and compact/expanded layouts. | P1 |
| F-OV-06 | Remembers position, size and layout per monitor. | P1 |
| F-OV-07 | "Capture test" tool that takes a screenshot and shows whether the panel appears in it. | P1 |
| F-OV-08 | Light and dark themes. | P2 |

### 6.2 Audio capture and transcription

| ID | Requirement | Priority |
|---|---|---|
| F-AU-01 | Capture the microphone as the "You" channel. | P0 |
| F-AU-02 | Capture system audio (WASAPI loopback) as the "Them" channel. | P0 |
| F-AU-03 | Keep the two channels separate end to end, so every transcript line is labelled by speaker. | P0 |
| F-AU-04 | Local transcription with whisper.cpp, with a choice of model size. | P0 |
| F-AU-05 | Cloud transcription with at least Deepgram (streaming) and OpenAI. | P0 |
| F-AU-06 | Gemini and Groq transcription options. | P1 |
| F-AU-07 | Device pickers for mic and output device, with live level meters. | P0 |
| F-AU-08 | Pause/resume listening with a hotkey and a clear on-panel indicator. | P0 |
| F-AU-09 | Voice activity detection to skip silence and reduce cost and CPU. | P1 |
| F-AU-10 | In-app download of whisper models with progress and checksum check. | P1 |

### 6.3 AI assistance

| ID | Requirement | Priority |
|---|---|---|
| F-AI-01 | "What should I say?": suggests a reply based on recent "Them" and "You" transcript. | P0 |
| F-AI-02 | "Smart assist": uses a fresh screenshot plus recent transcript to help with what's on screen. | P0 |
| F-AI-03 | "Ask anything": typed question with optional screen and conversation context. | P0 |
| F-AI-04 | "Recap": summary of the conversation so far. | P0 |
| F-AI-05 | Streaming responses rendered word by word with Markdown and code highlighting. | P0 |
| F-AI-06 | Fast/smart model toggle, each mapped to a user-chosen provider and model. | P0 |
| F-AI-07 | Cancel an in-progress response with a hotkey. | P0 |
| F-AI-08 | Copy any response with one click or hotkey. | P1 |
| F-AI-09 | Conversation thread inside a session so follow-ups keep context. | P1 |
| F-AI-10 | Editable prompt presets per mode (advanced settings). | P2 |

### 6.4 Coding help

| ID | Requirement | Priority |
|---|---|---|
| F-CD-01 | Hotkey to capture the screen (or a selected region) and send it as a coding problem. | P0 |
| F-CD-02 | Structured answer: problem restatement, approach, code, time and space complexity, edge cases. | P0 |
| F-CD-03 | Preferred language setting (Python, JavaScript/TypeScript, Java, C++, Rust, Go and others). | P0 |
| F-CD-04 | Multi-screenshot capture for problems that span more than one screen. | P1 |
| F-CD-05 | Region selection instead of full screen. | P2 |

### 6.5 Meeting memory

| ID | Requirement | Priority |
|---|---|---|
| F-MM-01 | Session model: start, pause, end. Each session has a transcript, AI exchanges and notes. | P0 |
| F-MM-02 | Transcript saved to disk continuously, so it survives crashes and power loss. | P0 |
| F-MM-03 | On next launch, detect unfinished sessions and offer to recover or finalise them. | P0 |
| F-MM-04 | On session end, generate notes: summary, key points, decisions, action items, follow-ups. | P0 |
| F-MM-05 | Session library: list, search, rename, delete. | P0 |
| F-MM-06 | Export a session as Markdown or plain text. | P1 |
| F-MM-07 | Auto-delete sessions older than a user-set number of days. | P2 |

### 6.6 Personal context

| ID | Requirement | Priority |
|---|---|---|
| F-PC-01 | Free-text "About me" profile. | P0 |
| F-PC-02 | Résumé upload (PDF, DOCX, TXT, MD), parsed to text and stored locally. | P0 |
| F-PC-03 | Additional reference documents (PDF, TXT, MD) up to a size limit. | P1 |
| F-PC-04 | Toggle to include personal context globally and per session. | P0 |
| F-PC-05 | Simple relevance selection so only the most relevant chunks of large documents are sent. | P1 |

### 6.7 Providers and settings

| ID | Requirement | Priority |
|---|---|---|
| F-PR-01 | BYOK support for OpenAI, Anthropic, Google Gemini, Groq, DeepSeek, Cerebras, Azure AI Foundry, OpenCode Go and any OpenAI-compatible endpoint (for example Ollama, OpenRouter, LM Studio). | P0 |
| F-PR-02 | API keys stored in Windows Credential Manager, never in plain text files. | P0 |
| F-PR-03 | "Test connection" button per provider. | P0 |
| F-PR-04 | Model list fetched from the provider where its API allows, with manual entry as fallback. | P1 |
| F-PR-05 | Rebindable global hotkeys. | P0 |
| F-PR-06 | Launch at Windows startup (off by default). | P2 |
| F-PR-07 | Settings import/export (excluding keys). | P2 |
| F-PR-08 | OpenCode Go as a first-class provider: one key gives access to the Go model catalogue (GLM, Kimi, DeepSeek, Qwen, MiniMax, GPT, Claude Haiku, Gemini and others), with the model list fetched live from Go. | P0 |
| F-PR-09 | OpenCode Go usage display in Settings and the panel header tooltip: how much of the 5-hour, weekly and monthly allowance is used, with a warning near the limit. | P1 |

### 6.8 Onboarding

| ID | Requirement | Priority |
|---|---|---|
| F-ON-01 | First-run wizard: welcome and responsible-use notice, mic permission and device check, transcription choice, AI provider and key, hotkey overview, capture test. | P0 |
| F-ON-02 | Skip and revisit any step from Settings. | P1 |

---

## 7. User Experience

### 7.1 Panel layout

```
+--------------------------------------------------+
| [Veilr]  ● Listening   Fast|Smart   [_] [⚙] [x]  |
+--------------------------------------------------+
|  Response area (streaming Markdown)              |
|                                                  |
+--------------------------------------------------+
|  Live transcript (collapsible)                   |
|   Them: ...                                      |
|   You:  ...                                      |
+--------------------------------------------------+
| [Say] [Assist] [Recap] [Code]  | Ask anything... |
+--------------------------------------------------+
```

- Compact mode shows only the header and the response area.
- The header always shows listening state, active model tier and click-through state.

### 7.2 Default hotkeys

All hotkeys are global and rebindable.

| Action | Default |
|---|---|
| Show / hide panel | Ctrl + \ |
| What should I say? | Ctrl + Enter |
| Smart assist | Ctrl + Shift + Enter |
| Ask anything (focus input) | Ctrl + Shift + Space |
| Recap | Ctrl + Shift + R |
| Coding help (screenshot) | Ctrl + Shift + C |
| Toggle fast / smart model | Ctrl + Shift + M |
| Pause / resume listening | Ctrl + Shift + L |
| Toggle click-through | Ctrl + Shift + T |
| Cancel response | Esc (when panel focused) / Ctrl + Shift + X |
| Move panel | Ctrl + Arrow keys |

### 7.3 Main windows

1. **Overlay panel**: the main surface during use.
2. **Settings window**: providers, transcription, audio devices, hotkeys, personal context, privacy, appearance. Normal window, visible in the taskbar while open.
3. **Session library**: past sessions, transcripts, notes, export.
4. **Onboarding wizard**: first run only.
5. **System tray icon**: show/hide, start/end session, settings, quit.

### 7.4 States the user must always be able to see

- Whether Veilr is listening (and on which channels).
- Whether a session is active.
- Whether click-through is on.
- Which model tier (fast or smart) is active.
- Errors in plain language (for example "Deepgram key rejected, check Settings").

---

## 8. Privacy and Data

- No accounts, no Veilr servers, no analytics or telemetry of any kind.
- Audio, screenshots and text go only to the providers the user chooses. With local transcription and a local model, nothing leaves the machine.
- API keys live in Windows Credential Manager.
- Transcripts, notes, settings and personal context live in the app data folder on the user's machine.
- Raw audio is not saved to disk by default. An optional "save audio" setting may be added later.
- Screenshots are kept in memory and discarded after the request unless the user chooses to attach them to the session.
- The user can delete any session, or wipe all data from Settings.

---

## 9. Success Metrics

As a portfolio and open-source project, success is measured by quality and adoption rather than revenue.

| Metric | Target |
|---|---|
| Time to first token (cloud provider, fast model) | Under 2 seconds at p50 |
| Cloud transcription delay (speech end to text on panel) | Under 1.5 seconds at p50 |
| Local transcription delay (base.en on an i7-1255U, CPU only) | Under 4 seconds at p50 |
| Idle memory use (no local whisper model loaded) | Under 200 MB |
| Installer size (without whisper models) | Under 25 MB |
| Crash-free sessions | Over 99% |
| Transcript loss after crash | 5 seconds of speech or less |
| GitHub stars in first 6 months | 500+ |
| External contributors in first 6 months | 5+ |

---

## 10. Release Plan

| Milestone | Scope | Exit criteria |
|---|---|---|
| M0: Spike | Tauri overlay with capture exclusion, click-through, global hotkey; mic and loopback capture to WAV. | Panel hidden in OBS and Windows Snipping Tool test; both channels recorded cleanly. |
| M1: Transcription | Local whisper.cpp and Deepgram streaming; live transcript in panel. | Two-channel live transcript works for a 30 minute call. |
| M2: AI core | Provider layer (OpenAI, Anthropic, Gemini, OpenAI-compatible), streaming, Say, Ask, Assist, Recap, fast/smart toggle. | All four modes stream correctly on three providers. |
| M3: Memory | SQLite sessions, crash recovery, end-of-session notes, library, export. | Kill the process mid-call and recover the transcript. |
| M4: Coding and context | Coding help, résumé and docs, remaining providers. | Coding answers follow the structured format; résumé used when relevant. |
| M5: Polish and release | Onboarding, settings, tray, signed installer, README, docs, CI. | v1.0.0 published on GitHub Releases. |

---

## 11. Future (post-v1)

- macOS support (ScreenCaptureKit audio, `NSWindowSharingNone`).
- Linux support (best effort).
- Meeting app detection that auto-starts a session.
- Calendar connection for meeting titles and attendees.
- Plugin system for custom modes and prompts.
- Local vision model support for screen understanding without the cloud.
- Optional saved audio with playback synced to the transcript.

---

## 12. Risks and Mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| Some capture tools ignore `WDA_EXCLUDEFROMCAPTURE` (for example certain Zoom capture modes). | Panel visible to others. | Capture test tool, clear docs on Zoom settings, honest "best-effort" wording. |
| Local whisper is slow on CPU-only laptops. | Laggy transcript. | Default to tiny.en/base.en, VAD, recommend cloud for live use. |
| Echo: with speakers, the mic also picks up meeting audio. | Duplicate lines under "You". | Recommend headphones; simple duplicate detection between channels. |
| Provider API changes break streaming. | Broken modes. | Isolated provider adapters with tests against recorded responses. |
| Misuse in exams or interviews. | Reputation and ethics. | Responsible-use notice, no marketing in that direction. |
| Tauri webview transparency or always-on-top quirks on some Windows builds. | Visual glitches. | Test on Windows 10 22H2 and Windows 11 23H2+, fallback to solid background option. |
| OpenCode Go is designed for coding-agent traffic. Its docs ask third-party clients to send typical coding-agent traffic, use their own user agent and send a stable session ID. Meeting-copilot requests (Say, Recap, Notes) are not coding-agent traffic. | Requests could be limited or the key flagged; Go could change its rules. | Follow Go's client rules (own user agent, `x-opencode-session` header). Show a note when Go is picked for non-coding modes. Recommend Go first for Code mode and keep another provider configured as a fallback. Recheck Go's terms before each release. |
| OpenCode Go allowance limits (5-hour, weekly, monthly). | Requests fail mid-meeting. | Usage display (F-PR-09) and automatic fallback to the other tier's provider when Go returns a limit error (configurable). |

---

## 13. Open Questions

1. Should v1 include an optional "auto-suggest" mode that proposes a reply automatically when the other person stops talking, or keep everything on-demand?
2. Should sessions start automatically when Veilr is launched, or only by an explicit "Start session" action?
3. Which default prompts and tone should "What should I say?" use (concise bullet points versus a ready-to-speak sentence)?
4. Should the installer bundle a tiny whisper model so local transcription works offline out of the box, at the cost of a larger download?
5. Code signing: is a paid certificate worth it for v1, or ship unsigned with SmartScreen instructions?
6. OpenCode Go: should Veilr allow Go for every mode, or default it to Code mode only (with an opt-in for other modes) given Go's coding-agent focus?

---

## 14. Glossary

| Term | Meaning |
|---|---|
| BYOK | Bring your own key: the user supplies their own provider API key. |
| Loopback capture | Recording the audio that the computer is playing, such as the other people in a call. |
| WDA_EXCLUDEFROMCAPTURE | Windows display affinity flag that removes a window from screen capture output. |
| VAD | Voice activity detection: deciding when someone is speaking. |
| Session | One meeting or working period, with its transcript, AI exchanges and notes. |
| Fast / Smart model | Two user-configured models: a quick, cheap one and a slower, more capable one. |
| OpenCode Go | A low-cost OpenCode subscription that gives one API key access to a set of open and frontier models through OpenCode's gateway. |
