# Veilr

A free, open-source AI copilot for Windows. A small transparent panel sits on top of your
other windows, listens to your microphone ("You") and to the other side of a call ("Them"),
transcribes both, reads your screen when you ask, and streams suggestions from the AI
provider you choose.

- **No accounts, no Veilr servers, no telemetry.** You bring your own API keys.
- **Hidden from screen capture** on Windows 10 version 2004 and later (best-effort, see
  [Screen-share hiding](#screen-share-hiding)).
- **MIT licensed.** Built in Rust with Tauri 2 and a React + TypeScript UI.

## What it does

| Press | What you get |
|---|---|
| **Ctrl + Enter** | *What should I say?* A suggested reply based on the last part of the conversation. |
| **Ctrl + Shift + Enter** | *Smart assist.* Looks at the conversation and your screen and helps with whatever is going on. |
| **Ctrl + Shift + Space** | *Ask anything.* Type a question; optionally include the transcript and a screenshot. |
| **Ctrl + Shift + R** | *Recap.* A summary of the conversation so far. |
| **Ctrl + Shift + C** | *Coding help.* Screenshots the problem on screen and explains or solves it. **Ctrl + Shift + Alt + C** queues extra screenshots first. |
| **Ctrl + Shift + M** | Switch between your fast and smart model. |
| **Ctrl + Shift + L** | Pause or resume listening. |
| **Ctrl + Shift + T** | Click-through on or off (the panel ignores the mouse). |
| **Ctrl + Shift + X** / **Esc** | Stop the current answer. |
| **Ctrl + \\** | Show or hide the panel. **Ctrl + arrows** move it (**Ctrl + Shift + arrows** in small steps). |

Every hotkey can be changed in **Settings → Hotkeys**.

Also:

- **Meeting memory.** Each session is saved with its transcript and your AI exchanges.
  When you end a session, Veilr writes notes (summary, decisions, action items). Browse,
  search, rename, export or delete sessions in the **Session library**.
- **Personal context.** Add a short profile, your résumé and reference documents; Veilr
  uses the relevant parts in its answers. Turn it off any time.
- **Crash recovery.** If Veilr stops in the middle of a session, it offers to resume or
  close it at the next launch, with at most a few seconds lost.

### Providers

- **AI:** OpenAI, Anthropic, Google Gemini, Azure AI Foundry, OpenCode Go, and any
  OpenAI-compatible endpoint (Groq, OpenRouter, a local Ollama or LM Studio server, and so
  on). Set a *fast* and a *smart* model; each can use a different provider.
- **Transcription:** local [whisper.cpp](https://github.com/ggerganov/whisper.cpp) on your
  CPU (nothing leaves your machine; models are downloaded in Settings), or Deepgram, OpenAI,
  Groq or Gemini.

## Install

Veilr runs on 64-bit Windows 10 (version 2004 or later) and Windows 11.

1. Download `Veilr_<version>_x64-setup.exe` from the
   [Releases page](https://github.com/yawdeals1/veilr/releases), and check it against
   `SHA256SUMS.txt`.
2. Run it. It installs for your user account only, so it doesn't ask for admin rights.

**Windows will probably warn you.** Veilr isn't code-signed yet, so SmartScreen shows
"Windows protected your PC". Click **More info**, check the file name, then **Run anyway**.
Your browser may also say the file "isn't commonly downloaded"; choose **Keep**. The full
steps, including how to check the checksum and what to do about Smart App Control, are in
[docs/install.md](docs/install.md).

## Setup

The first launch opens a short setup wizard:

1. Read the responsible-use notice (below).
2. Pick your microphone and the speakers or headset you hear calls through.
3. Choose transcription: download a local whisper model (`base.en` is a good start) or
   enter a cloud key.
4. Add an AI provider and its API key, and pick a fast and a smart model. Keys are stored
   in Windows Credential Manager, never in a file.
5. Check the hotkeys and run the capture test, which confirms the panel is hidden from
   screenshots on your machine.

You can rerun it from **Settings → About**. To start Veilr when you sign in, turn on
**Settings → Appearance → Start Veilr when Windows starts**, or tick **Launch at startup** in
the tray menu (off by default).

Start a session from the tray menu (**Start session**). Veilr only listens while a session is
running.

## Privacy

- No accounts, no Veilr servers, no analytics, telemetry or crash reporting of any kind.
- Audio, transcripts, screenshots and text go **only** to the providers you configure, with
  your own keys. With local transcription and a local model, nothing leaves your computer.
- API keys live in Windows Credential Manager and never appear in files, logs or the UI.
- Sessions, notes, settings and personal context are stored on your machine in
  `%APPDATA%\com.veilr.app`; logs in `%LOCALAPPDATA%\com.veilr.app\logs`. Log lines are
  redacted.
- Raw audio is never written to disk. Screenshots stay in memory and are dropped after the
  request.
- Delete any session in the library, or everything (database, keys, logs and optionally
  models) with **Settings → Privacy → Delete all data**.

## Responsible use

Veilr is a productivity and accessibility tool. **Using a hidden assistant in proctored
exams, job interviews, recorded meetings, or anywhere it breaks rules, laws or consent
requirements is your responsibility and may violate those rules.** Recording or
transcribing other people may require their consent where you live: ask first.

### Screen-share hiding

Veilr asks Windows to leave the panel out of screenshots, recordings and screen shares
(`SetWindowDisplayAffinity` with `WDA_EXCLUDEFROMCAPTURE`). This works for the common
capture APIs, but it is **best-effort, not a guarantee**: some apps capture differently,
older Windows versions show a black box instead, and nothing can hide the panel from a
camera pointed at your screen. The panel warns you when hiding isn't working. Test results
are in [docs/testing/capture-matrix.md](docs/testing/capture-matrix.md).

## Build from source

You need Rust (stable, see `rust-toolchain.toml`), Node.js with pnpm, the Visual Studio C++
build tools, CMake and LLVM (for whisper.cpp), and the WebView2 runtime.

```powershell
pnpm install
pnpm tauri dev          # run the app
pnpm tauri build        # NSIS installer in target/release/bundle/nsis
```

[CONTRIBUTING.md](CONTRIBUTING.md) has the checks to run and the project rules;
[ARCHITECTURE.md](ARCHITECTURE.md) explains how the pieces fit together.

## License

[MIT](LICENSE). Third-party licenses are listed in [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES).
Whisper models are downloaded from Hugging Face under their own licenses, linked in the
model picker.
