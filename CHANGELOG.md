# Changelog

All notable changes to Veilr are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.0] - 2026-12-11

### Added

- Word corrections (Settings > Transcription): list names and terms transcription gets
  wrong, with the ways it mishears them. Veilr passes the correct spellings to the speech
  engine as vocabulary hints (Whisper, Deepgram Nova-3, OpenAI, Groq, Gemini), fixes the
  misheard words in the transcript before notes are written, lists them for the notes
  model, and fixes them again in the finished notes and suggested title.
- "Fix a word" in the session library: select a wrong word in the notes or transcript,
  type the right spelling, and Veilr saves the correction and regenerates the notes.

## [0.1.1] - 2026-12-10

No app changes since 0.1.0.

### Changed

- The source repository is now public.
- `scripts/publish-release.ps1` works on Windows PowerShell 5.1.

## [0.1.0] - 2026-12-02

The first release.

### Added

- Overlay panel that stays on top, is hidden from screen capture on Windows 10 2004 and
  later (best-effort, with a black-box fallback and a warning), supports click-through,
  compact and expanded layouts, opacity, themes and font size, and can be moved with
  hotkeys.
- Global, rebindable hotkeys for What should I say, Smart assist, Ask anything, Recap,
  Coding help (with a screenshot queue), model tier toggle, pause/resume listening,
  click-through, cancel, show/hide and move.
- Microphone and system-audio capture (WASAPI) with device hot-swap, voice activity
  detection, and live You/Them transcripts.
- Local transcription with whisper.cpp (model downloads with resume and checksum checks),
  and cloud transcription with Deepgram, OpenAI, Groq and Gemini.
- AI providers: OpenAI, Anthropic, Google Gemini, Azure AI Foundry, OpenCode Go (with usage
  display and fallback) and any OpenAI-compatible endpoint, with fast and smart tiers,
  streaming, timeouts, retries and cancel.
- Context building within token budgets from the transcript, rolling summaries, personal
  context (profile, résumé, reference documents) and screenshots.
- Sessions with crash recovery, AI-written notes when a session ends, and a session library
  with search, rename, export and delete.
- Settings, session library and first-run onboarding windows, including a capture test and
  the responsible-use notice.
- Launch at startup from Settings or the tray menu (off by default).
- Privacy controls: retention, delete all data; API keys in Windows Credential Manager;
  redacted logs; no telemetry.
- NSIS installer (per-user, under 25 MB), GitHub release workflow with checksums, E2E
  suite and a performance harness.

[Unreleased]: https://github.com/yawdeals1/veilr/compare/v0.2.0...main
[0.2.0]: https://github.com/yawdeals1/veilr/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/yawdeals1/veilr/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/yawdeals1/veilr/releases/tag/v0.1.0
