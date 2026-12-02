# Changelog

All notable changes to Veilr are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

The first release, planned as 1.0.0.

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

[Unreleased]: https://github.com/yawdeals1/veilr/commits/main
