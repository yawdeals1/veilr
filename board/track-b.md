# Veilr board: Track B: Intelligence & Data

Coordinator board for **Track B** only. Track B and Track A run in parallel and **never depend on each other**, so this board can be handed to its own coordinator.

**Scope:** Everything that is pure logic, network or storage: LLM providers (including OpenCode Go), cloud STT, context building and prompts, personal context, SQLite, sessions, recovery, notes, settings and secrets, plus the Settings, Library and Onboarding windows.

**Independence rule:** Never depends on `tauri` or any Track A crate. Talks to the app only through contract traits (`EventSink`, `ScreenSource`, `ResponseSink`). Back end is tested with `cargo test` and the `veilr-dev` CLI; UI windows run in a browser with `pnpm dev` against `ipc-mock`.

**Before starting:** Phase 0 (shared contract crate `veilr-contract`, mocks, UI scaffold, CI) must be merged to `main`. After that, nothing on this board waits on the other track.

**GitHub:** issues labelled [`track-b`](https://github.com/yawdeals1/veilr/issues?q=label%3Atrack-b) · [milestones](https://github.com/yawdeals1/veilr/milestones)

## How to run this board

1. Work on branch `track-b` (or `track-b/<task-id>`). Agents read `AGENTS.md` first.
2. Milestones run in order. Inside a milestone, tasks run top to bottom unless noted.
3. A milestone is done when its exit criteria pass. Close its GitHub milestone and tick it below.
4. Only touch the paths this track owns:

   - `crates/veilr-llm/`
   - `crates/veilr-stt-cloud/`
   - `crates/veilr-context/`
   - `crates/veilr-store/`
   - `crates/veilr-dev/`
   - `src/windows/settings/`
   - `src/windows/library/`
   - `src/windows/onboarding/`
   - `src/lib/ipc-mock/data.ts`
   - `docs/providers.md`

## Progress

- [x] **B1** Storage, settings and secrets (5 issues)
- [x] **B2** LLM core (10 issues)
- [ ] **B3** OpenCode Go and cloud STT (10 issues)
- [ ] **B4** Context builder, personal context and Assistant (9 issues)
- [ ] **B5** Sessions, recovery and notes (6 issues)
- [ ] **B6** Settings, Library and Onboarding windows (9 issues)

Total: 6 milestones, 49 issues.

## B1: Storage, settings and secrets

**Exit criteria:** Integration tests cover migrations, batched segment writes committed within 2 s, FTS search, settings round-trip with defaults for missing fields, keys in Credential Manager.

| Issue | Task | Size | Requirements |
|---|---|---|---|
| [#45](https://github.com/yawdeals1/veilr/issues/45) | **B1-01** SQLite schema, migrations and FTS | M | SRS §6.2 |
| [#46](https://github.com/yawdeals1/veilr/issues/46) | **B1-02** Single DB writer task with batching | M | TRN-002, REL-001, SRS §8 |
| [#47](https://github.com/yawdeals1/veilr/issues/47) | **B1-03** SettingsService implementation | S | SET-001 |
| [#48](https://github.com/yawdeals1/veilr/issues/48) | **B1-04** SecretsService with Windows Credential Manager | S | SET-002, CON-07 |
| [#49](https://github.com/yawdeals1/veilr/issues/49) | **B1-05** veilr-dev CLI skeleton | S | dev tooling |

- [x] **B1-01 SQLite schema, migrations and FTS**
  - What: In `veilr-store`: `rusqlite` (bundled), WAL, foreign keys, migration runner with `schema_migrations`, v1 schema from SRS §6.2 including FTS5 tables and sync triggers.
  - Done when: Fresh DB migrates to v1; FTS search finds inserted segments and notes.
- [x] **B1-02 Single DB writer task with batching**
  - What: One task owns the connection and receives writes over `mpsc`; batched transactions committed within 2 s; 3 retries then a persistent warning, in-memory fallback and export offer. Expose `flush()` for the panic hook.
  - Done when: Test shows segments committed within 2 s; simulated write failure triggers fallback.
- [x] **B1-03 SettingsService implementation**
  - What: Settings JSON in the `settings` table with schema version, validation, defaults for missing fields, and a `watch` channel for subscribers.
  - Done when: Round-trip test; missing fields get defaults; migration from a v0 fixture.
- [x] **B1-04 SecretsService with Windows Credential Manager**
  - What: `keyring` with service `veilr`, account `<provider_id>`. Key read is crate-private; the UI only ever learns set / not set.
  - Done when: Key saved and read back in an ignored integration test; never appears in DB or logs.
- [x] **B1-05 veilr-dev CLI skeleton**
  - What: `veilr-dev settings show`, `veilr-dev key set <provider>`, temp app data dir by default.
  - Done when: `cargo run -p veilr-dev -- --help` lists commands; both commands work.

## B2: LLM core

**Exit criteria:** OpenAI, Anthropic, Gemini and one OpenAI-compatible provider stream through `veilr-dev chat --provider X`; wiremock fixtures cover streaming, errors, timeouts, cancel.

| Issue | Task | Size | Requirements |
|---|---|---|---|
| [#50](https://github.com/yawdeals1/veilr/issues/50) | **B2-01** LlmProvider trait and HTTP client | S | LLM-002, SRS §5.4 |
| [#51](https://github.com/yawdeals1/veilr/issues/51) | **B2-02** SSE parser | S | LLM-002 |
| [#52](https://github.com/yawdeals1/veilr/issues/52) | **B2-03** OpenAI-compatible adapter and provider presets | M | LLM-001, MNT-001, SEC-007 |
| [#53](https://github.com/yawdeals1/veilr/issues/53) | **B2-04** Anthropic adapter | M | LLM-001 |
| [#54](https://github.com/yawdeals1/veilr/issues/54) | **B2-05** Gemini adapter | M | LLM-001 |
| [#55](https://github.com/yawdeals1/veilr/issues/55) | **B2-06** Azure AI Foundry adapter | S | LLM-001 |
| [#56](https://github.com/yawdeals1/veilr/issues/56) | **B2-07** Error mapping, timeouts and retry | M | LLM-007, LLM-008, LLM-009 |
| [#57](https://github.com/yawdeals1/veilr/issues/57) | **B2-08** Cancellation within 200 ms | S | LLM-004 |
| [#58](https://github.com/yawdeals1/veilr/issues/58) | **B2-09** Test connection, model list and ProviderService | S | LLM-011, F-PR-03, F-PR-04 |
| [#59](https://github.com/yawdeals1/veilr/issues/59) | **B2-10** Provider contract tests and docs | M | SRS §10.1 |

- [x] **B2-01 LlmProvider trait and HTTP client**
  - What: In `veilr-llm`: the `LlmProvider` trait (SRS §4.10.1), `ChatRequest`/`ChatMessage`/`ChatDelta`, `reqwest` with rustls + OS certificate store, `HTTPS_PROXY` support.
  - Done when: Trait and types compile with doc comments; client honours proxy env var.
- [x] **B2-02 SSE parser**
  - What: SSE parsing with `eventsource-stream`, tested across chunk boundaries.
  - Done when: Tests with events split at every byte boundary pass.
- [x] **B2-03 OpenAI-compatible adapter and provider presets**
  - What: One adapter plus config presets for OpenAI, Groq, DeepSeek, Cerebras, Ollama, LM Studio, OpenRouter and custom base URLs. New compat providers need config only. Plain HTTP allowed only for localhost unless the user confirms.
  - Done when: Streams against fixtures; a non-local http URL is refused without confirmation.
- [x] **B2-04 Anthropic adapter**
  - What: Messages API streaming with `x-api-key`, `anthropic-version`, image parts.
  - Done when: Fixture tests for text, image and error responses.
- [x] **B2-05 Gemini adapter**
  - What: `streamGenerateContent?alt=sse` with inline images.
  - Done when: Fixture tests for text, image and error responses.
- [x] **B2-06 Azure AI Foundry adapter**
  - What: Deployment-based URLs with `api-key` header.
  - Done when: Fixture tests pass.
- [x] **B2-07 Error mapping, timeouts and retry**
  - What: Map errors to `ErrorCode`. Timeouts: connect 10 s, first token 30 s (Smart 60 s), idle 30 s. One retry on 429/5xx before first token, honouring `Retry-After` (else 2 s).
  - Done when: Tests for each error category, each timeout and retry-only-before-first-token.
- [x] **B2-08 Cancellation within 200 ms**
  - What: Cancel via `CancellationToken`, dropping the HTTP stream.
  - Done when: Slow mock server test: stream dropped within 200 ms of cancel.
- [x] **B2-09 Test connection, model list and ProviderService**
  - What: `test()` and `list_models()` per adapter with manual model entry fallback; implement `ProviderService`.
  - Done when: Test connection reports success with latency or the mapped error.
- [x] **B2-10 Provider contract tests and docs**
  - What: `wiremock` tests with recorded fixtures for every adapter; write `docs/providers.md`.
  - Done when: All adapter contract tests pass in CI with no live keys.

## B3: OpenCode Go and cloud STT

**Exit criteria:** Go adapter passes header/usage fixture tests and works with a live key in `veilr-dev`; Deepgram streams a WAV fixture to text via a mock WebSocket server and live; OpenAI/Groq/Gemini STT transcribe utterances.

| Issue | Task | Size | Requirements |
|---|---|---|---|
| [#60](https://github.com/yawdeals1/veilr/issues/60) | **B3-01** OpenCode Go adapter | M | OCG-001, OCG-002, OCG-004, OCG-005, OCG-012, F-PR-08 |
| [#61](https://github.com/yawdeals1/veilr/issues/61) | **B3-02** OpenCode Go model list | S | OCG-003, OCG-011 |
| [#62](https://github.com/yawdeals1/veilr/issues/62) | **B3-03** OpenCode Go usage and 90% warning | S | OCG-006, OCG-007, F-PR-09, SRS-B6 |
| [#63](https://github.com/yawdeals1/veilr/issues/63) | **B3-04** Go limit fallback | S | OCG-008 |
| [#64](https://github.com/yawdeals1/veilr/issues/64) | **B3-05** Go vision flag and vision check | S | OCG-009 |
| [#65](https://github.com/yawdeals1/veilr/issues/65) | **B3-06** Deepgram live streaming STT | M | STT-004, F-AU-05 |
| [#66](https://github.com/yawdeals1/veilr/issues/66) | **B3-07** OpenAI transcription STT | S | STT-005, F-AU-05 |
| [#67](https://github.com/yawdeals1/veilr/issues/67) | **B3-08** Groq and Gemini STT | S | STT-006, F-AU-06 |
| [#68](https://github.com/yawdeals1/veilr/issues/68) | **B3-09** Cloud STT backoff and switch-to-local | S | STT-009, STT-010 |
| [#69](https://github.com/yawdeals1/veilr/issues/69) | **B3-10** veilr-dev stt command | S | dev tooling |

- [ ] **B3-01 OpenCode Go adapter**
  - What: `opencode_go.rs` wraps `openai_compat`: base URL and paths as constants, Bearer auth, Veilr `User-Agent`, `x-opencode-session` (thread id, else session id, else per-launch UUID).
  - Done when: Fixture test asserts headers and URL on every request.
- [ ] **B3-02 OpenCode Go model list**
  - What: Fetch `/v1/models`, cache 24 h, manual refresh, hide OpenCode-only free models, clear message on 403.
  - Done when: Cache and refresh tested; 403 mapped to a clear error.
- [ ] **B3-03 OpenCode Go usage and 90% warning**
  - What: Confirm the real `/v1/usage` shape with a live key and record a fixture. Poll per OCG-006; emit warning via `EventSink` at 90%.
  - Done when: Parser tested against the recorded fixture; warning fires at 90%.
- [ ] **B3-04 Go limit fallback**
  - What: Limit error → `RateLimited`; if enabled, retry once on the other tier's non-Go provider and tell the user.
  - Done when: Test: Go 429 falls back once and emits the notice.
- [ ] **B3-05 Go vision flag and vision check**
  - What: Default `vision: false`, user flag, optional check sending a tiny image.
  - Done when: Vision check sets the flag when the model answers correctly.
- [ ] **B3-06 Deepgram live streaming STT**
  - What: In `veilr-stt-cloud`: one WebSocket per channel, linear16 16 kHz, interim results mapped to `Partial`.
  - Done when: Mock WebSocket server test passes; live test transcribes a WAV.
- [ ] **B3-07 OpenAI transcription STT**
  - What: On `UtteranceEnd`, encode the utterance as WAV, POST, emit `Final`.
  - Done when: Fixture test passes.
- [ ] **B3-08 Groq and Gemini STT**
  - What: Groq (OpenAI-compatible) and Gemini (audio input) on the same utterance path.
  - Done when: Fixture tests pass for both.
- [ ] **B3-09 Cloud STT backoff and switch-to-local**
  - What: Retry with 1, 2, 4, 8 s backoff (max 30 s) and offer a 'switch to local' `UserAction`. Language setting.
  - Done when: Backoff timing tested; error carries the switch action.
- [ ] **B3-10 veilr-dev stt command**
  - What: `veilr-dev stt --engine <id> --wav file.wav` runs an engine end to end.
  - Done when: Command prints segments for a fixture WAV.

## B4: Context builder, personal context and Assistant

**Exit criteria:** `veilr-dev run <mode> --transcript fixture.json` streams a real answer for every mode; prompt snapshots pass; token budget trimming is tested; résumé text is used when relevant.

| Issue | Task | Size | Requirements |
|---|---|---|---|
| [#70](https://github.com/yawdeals1/veilr/issues/70) | **B4-01** Transcript store and TranscriptSink | M | TRN-001, TRN-004, REL-005 |
| [#71](https://github.com/yawdeals1/veilr/issues/71) | **B4-02** Echo detection | S | STT-011 |
| [#72](https://github.com/yawdeals1/veilr/issues/72) | **B4-03** Prompt templates with snapshots | M | CTX-006, CTX-007 |
| [#73](https://github.com/yawdeals1/veilr/issues/73) | **B4-04** Context builder and token budgets | M | CTX-001, CTX-002, CTX-003, CTX-005, PER-003 |
| [#74](https://github.com/yawdeals1/veilr/issues/74) | **B4-05** Personal context: profile, résumé and reference docs | M | PCX-001, PCX-002, PCX-003, PCX-008, F-PC-01..03 |
| [#75](https://github.com/yawdeals1/veilr/issues/75) | **B4-06** Chunking and BM25 relevance | S | PCX-004, PCX-005, PCX-006, PCX-007, F-PC-04, F-PC-05 |
| [#76](https://github.com/yawdeals1/veilr/issues/76) | **B4-07** Assistant service (all modes) | L | MOD-001..006, CTX-008, LLM-005, LLM-006, LLM-010, HKY-004 |
| [#77](https://github.com/yawdeals1/veilr/issues/77) | **B4-08** Say guard when no 'Them' speech | S | MOD-001 |
| [#78](https://github.com/yawdeals1/veilr/issues/78) | **B4-09** veilr-dev run <mode> | S | dev tooling |

- [ ] **B4-01 Transcript store and TranscriptSink**
  - What: In-memory segment list with windowed reads (last N s, last N segments, full) and token cap; `TranscriptSink` impl that persists finals via the DB writer; in-memory window capped for long sessions.
  - Done when: Windowed read tests; memory stays flat in a 3-hour synthetic run.
- [ ] **B4-02 Echo detection**
  - What: 'You' final vs 'Them' within 2 s with normalised similarity at or above 0.85 → `is_echo`, excluded from AI context.
  - Done when: Unit tests for match, near-miss and timing window.
- [ ] **B4-03 Prompt templates with snapshots**
  - What: `prompts/*.md` via `include_str!` for Say, Assist, Ask, Recap, Code, Notes, Follow-up, rolling summary and title suggestion. Say gives 1 to 3 ready-to-speak sentences then optional bullet facts.
  - Done when: `insta` snapshots for every assembled prompt.
- [ ] **B4-04 Context builder and token budgets**
  - What: Assemble system + personal + transcript (`[mm:ss] Them: ...`) + images + thread + user text. Default windows per mode. Budget per tier with `tiktoken-rs`; trim older transcript → chunks → résumé → profile.
  - Done when: Trim-order tests; build time under 50 ms on a large fixture.
- [ ] **B4-05 Personal context: profile, résumé and reference docs**
  - What: Profile (4,000 chars), résumé upload (PDF/DOCX/TXT/MD, 5 MB, text only stored), up to 10 reference docs (10 MB each), clear message when extraction yields under 100 chars. Implement `PersonalService`.
  - Done when: Parsing tests for each format; scanned PDF fixture shows the message.
- [ ] **B4-06 Chunking and BM25 relevance**
  - What: 500-token chunks with 50 overlap; BM25 via FTS5 picks top 3; global toggle and per-session override.
  - Done when: Ranking test returns the expected chunk for a query.
- [ ] **B4-07 Assistant service (all modes)**
  - What: Mode → tier (Code defaults to Smart), screenshot via injected `ScreenSource` when needed, vision check with switch/text-only/cancel, one request per panel (new cancels old unless follow-up), threads, record each exchange with tokens and latencies.
  - Done when: Tests with mock provider and mock `ScreenSource` for every mode and the cancel rule.
- [ ] **B4-08 Say guard when no 'Them' speech**
  - What: If the window has no 'Them' speech, say so instead of guessing.
  - Done when: Unit test with a You-only transcript.
- [ ] **B4-09 veilr-dev run <mode>**
  - What: Run any mode from a fixture transcript and an image file used as `ScreenSource`.
  - Done when: Command streams a real answer for each mode.

## B5: Sessions, recovery and notes

**Exit criteria:** Integration test kills a child process mid-write, relaunches and recovers with at most 5 s of transcript lost; notes generate on end; export matches SES-007.

| Issue | Task | Size | Requirements |
|---|---|---|---|
| [#79](https://github.com/yawdeals1/veilr/issues/79) | **B5-01** SessionService: lifecycle and heartbeat | M | SES-001, SES-002, SES-006, F-MM-01 |
| [#80](https://github.com/yawdeals1/veilr/issues/80) | **B5-02** Crash recovery | M | SES-003, F-MM-03, SRS §10.2 item 3 |
| [#81](https://github.com/yawdeals1/veilr/issues/81) | **B5-03** Rolling summaries for long sessions | M | CTX-004 |
| [#82](https://github.com/yawdeals1/veilr/issues/82) | **B5-04** End-of-session notes | S | SES-004, SES-006, F-MM-04 |
| [#83](https://github.com/yawdeals1/veilr/issues/83) | **B5-05** Session list, search, rename, delete, export | S | SES-005, SES-007, F-MM-05, F-MM-06 |
| [#84](https://github.com/yawdeals1/veilr/issues/84) | **B5-06** Retention and delete all data | S | SES-008, SES-009, F-MM-07 |

- [ ] **B5-01 SessionService: lifecycle and heartbeat**
  - What: Start/end/active, statuses, heartbeat every 10 s, default title `Session dd Mon yyyy HH:mm`.
  - Done when: Lifecycle tests; heartbeat updates in DB.
- [ ] **B5-02 Crash recovery**
  - What: Sessions still `active` on launch are interrupted. `pending_recovery` and `resolve_recovery` (Resume / End and generate notes / Keep as is).
  - Done when: Integration test kills a child process mid-write and recovers with ≤5 s loss.
- [ ] **B5-03 Rolling summaries for long sessions**
  - What: Summarise every 10 minutes with the Fast tier in the background; Recap/Notes combine summaries + latest raw transcript.
  - Done when: Test with a 60-minute fixture stays within budget.
- [ ] **B5-04 End-of-session notes**
  - What: Generate notes with the Smart tier in the background, emit `notes://ready`, allow regenerate on failure, propose a title.
  - Done when: Session still ends when notes fail; regenerate works.
- [ ] **B5-05 Session list, search, rename, delete, export**
  - What: FTS search, get, rename, delete; Markdown and plain text export.
  - Done when: Export output matches a snapshot.
- [ ] **B5-06 Retention and delete all data**
  - What: Delete sessions older than N days at startup; 'delete all data' removes DB, logs, optional models and all Veilr keys.
  - Done when: Tests confirm everything is removed.

## B6: Settings, Library and Onboarding windows

**Exit criteria:** All three windows work fully in the browser against `ipc-mock` with Vitest coverage of forms; no direct `invoke` calls outside `ipc.ts`.

| Issue | Task | Size | Requirements |
|---|---|---|---|
| [#85](https://github.com/yawdeals1/veilr/issues/85) | **B6-01** Settings window shell | S | SET-004 |
| [#86](https://github.com/yawdeals1/veilr/issues/86) | **B6-02** Providers and model tiers UI | M | F-PR-01..04, F-PR-08, F-PR-09, OCG-010, LLM-006 |
| [#87](https://github.com/yawdeals1/veilr/issues/87) | **B6-03** Transcription and audio devices UI | M | F-AU-04..10, LIC-003 |
| [#88](https://github.com/yawdeals1/veilr/issues/88) | **B6-04** Hotkeys editor | S | HKY-002 |
| [#89](https://github.com/yawdeals1/veilr/issues/89) | **B6-05** Remaining settings sections | M | F-PC-*, SES-008, SES-009, F-AI-10 |
| [#90](https://github.com/yawdeals1/veilr/issues/90) | **B6-06** Settings import/export (no keys) | S | SET-005 (P2) |
| [#91](https://github.com/yawdeals1/veilr/issues/91) | **B6-07** Session library window | M | SES-005, F-MM-05, F-MM-06 |
| [#92](https://github.com/yawdeals1/veilr/issues/92) | **B6-08** Onboarding wizard | M | ONB-001, ONB-002, F-ON-01, F-ON-02 |
| [#93](https://github.com/yawdeals1/veilr/issues/93) | **B6-09** Crash recovery prompt | S | SES-003 |

- [ ] **B6-01 Settings window shell**
  - What: Sections: Providers, Models, Transcription, Audio devices, Hotkeys, Personal context, Sessions and privacy, Appearance, Advanced, About.
  - Done when: All sections navigable in the browser with mock data.
- [ ] **B6-02 Providers and model tiers UI**
  - What: Add provider, masked key, test connection, model picker (live list, refresh, manual entry), vision flag, OpenCode Go opt-in notice for non-Code modes, Go usage meters.
  - Done when: Vitest covers add/test/save flows and the Go notice.
- [ ] **B6-03 Transcription and audio devices UI**
  - What: Engine choice, whisper model list/download/delete with progress and license links, mic/output pickers, live level meters, per-channel enable, VAD silence slider, language.
  - Done when: Download progress and level meters render from mock events.
- [ ] **B6-04 Hotkeys editor**
  - What: Capture a key combo, show conflicts and OS errors from the command result.
  - Done when: Vitest covers conflict display.
- [ ] **B6-05 Remaining settings sections**
  - What: Personal context, Sessions and privacy (retention, attach screenshots, delete all data with confirm), Appearance, Advanced (windows, budgets, timeouts, prompt overrides), About (version, licenses, responsible use).
  - Done when: Every field saves through `settings_set` in the mock.
- [ ] **B6-06 Settings import/export (no keys)**
  - What: Export and import settings JSON excluding keys.
  - Done when: Exported file contains no key material.
- [ ] **B6-07 Session library window**
  - What: List, search, detail view (transcript, exchanges, notes), rename, delete, export, regenerate notes.
  - Done when: Vitest covers search and rename.
- [ ] **B6-08 Onboarding wizard**
  - What: Responsible-use notice (required), devices + level test, transcription choice + model download, provider key + tier setup + test, hotkey overview, capture test. All steps skippable except the notice; revisit from Settings.
  - Done when: Full wizard completes in the browser with mocks; notice cannot be skipped.
- [ ] **B6-09 Crash recovery prompt**
  - What: Dialog offering Resume / End and generate notes / Keep as is. Component in `src/windows/onboarding/recovery/`.
  - Done when: Each choice calls `resolve_recovery` with the right value in the mock.
