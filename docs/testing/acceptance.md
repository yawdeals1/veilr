# v1.0.0 acceptance (J-03, J-04, J-05)

What has to pass before tagging `v1.0.0` (SRS §10.2). These checks need a person, real API
keys and, for J-04, a second person on a call. Record each run with its date, build and
result, and don't overwrite older runs.

Use an installer built from `main` after the join (J-01), or `pnpm tauri build`. Start from
a clean profile to test first run: close Veilr, then rename `%APPDATA%\com.veilr.app`.

## J-03: smoke test of every user story (PRD §5)

Result: **Pass**, **Fail** (open an issue and link it) or **n/a** with a reason.

| Story | Check | Date | Result | Notes |
|---|---|---|---|---|
| US-17 | Fresh profile: the onboarding window opens by itself; finish every step, including the capture test. | | | |
| US-18 | Settings → Providers: add a key for each provider you have, **Test connection** passes, the model list loads. A wrong key gives a plain-English error. | | | |
| US-23 | OpenCode Go: one key, pick Go models for Fast and Smart. | | | |
| US-24 | The Go usage shows in the panel header and Settings; the 90 % warning appears when near the limit (if you can reach it). | | | |
| US-19 | Settings → Transcription: switch between local whisper (`base.en`) and a cloud engine; both transcribe. | | | |
| US-06 | Start a session from the tray; speak, and play a video for "Them"; both labels appear live. | | | |
| US-01 | Ctrl+Enter during the call: a suggested reply streams in. | | | |
| US-05 | Answers stream word by word, smoothly. | | | |
| US-02 | Ctrl+Shift+Space, type a question with screen on: the answer uses the screen. | | | |
| US-03 | Ctrl+Shift+Enter: Smart assist uses screen and conversation. | | | |
| US-04 | Ctrl+Shift+M switches Fast/Smart; the header and the answer's model show it. | | | |
| US-07 | Ctrl+Shift+R gives a recap of the session so far. | | | |
| US-11 | Ctrl+Shift+C on a coding problem: approach, code, complexity. Ctrl+Shift+Alt+C queues extra shots first. | | | |
| US-12 | Settings → Models → Coding help: the preferred language changes the language of the code. | | | |
| US-13 | A follow-up question refines the coding answer in the same thread. | | | |
| US-14 | Add a profile and a résumé (PDF/DOCX); "tell me about my background" uses them. | | | |
| US-15 | Add a reference document; a question about it is answered from it. | | | |
| US-16 | Turn personal context off; answers stop using it. | | | |
| US-08 | End the session: "Your meeting notes are ready" appears in the panel; the library shows summary, decisions, action items. | | | |
| US-10 | Library: search, rename, export (Markdown or plain text, with or without AI answers), delete a session. | | | |
| US-09 | During a session, end `veilr.exe` in Task Manager. Relaunch: the recovery prompt opens; resume keeps the transcript. | | | |
| US-20 | Ctrl+\ hides/shows; Ctrl+arrows move; resizing works and is remembered after a restart. | | | |
| US-21 | Ctrl+Shift+T: clicks go through the panel; the badge shows; again to turn off. | | | |
| US-22 | Settings → capture test passes; a Snipping Tool capture doesn't show the panel. | | | |
| Startup | Settings → Appearance → Start Veilr when Windows starts (and the tray item, which follows it); sign out and in: Veilr starts. Turn off: it doesn't. | | | |
| Errors | Pull the network cable mid-answer: a plain-English error with Retry; cloud STT offers local transcription. | | | |
| Wipe | Settings → Privacy → Delete all data: sessions, keys (Credential Manager) and logs are gone. | | | |

## J-04: acceptance run (SRS §10.2)

| Step | Pass when |
|---|---|
| A 60-minute call with two people (Teams, Meet or Zoom), Veilr session running, local or cloud STT. | The transcript keeps up for the whole hour on both channels. |
| At least 10 requests spread over Say, Assist, Ask, Recap, Code and a follow-up. | Every one answers; none hangs. |
| At about minute 30, end `veilr.exe` in Task Manager, then relaunch and resume. | The recovery prompt appears; at most 5 s of transcript is lost. |
| End the session. | Notes are written and shown in the library. |
| The other person checks their view of your screen share during the call. | The panel isn't visible (record in [capture-matrix.md](capture-matrix.md)). |

| Date | Build | Call app | STT | Requests | Crash loss | Notes written | Result |
|---|---|---|---|---|---|---|---|
| | | | | | | | |

## J-05: performance with real providers (SRS §10.2 item 4)

PER-006 is already measured by `pnpm perf` (117 MB, see [performance.md](performance.md));
run it again on the release build. The others need keys:

- **PER-003, time to first token, p50 ≤ 2 s, p95 ≤ 4 s (Fast tier).** In the app, press
  Ctrl+Enter 20 times during a session; or from the command line, run
  `cargo run --release -p veilr-dev -- run say --transcript <file>` 20 times. Each run
  prints `first token N ms`.
- **PER-004, cloud STT, end of speech to final, p50 ≤ 1.5 s.** Settings → Transcription →
  a cloud engine; speak short sentences and time the final against the end of speech, or
  use `cargo run --release -p veilr-dev -- stt --help` with a WAV file.
- **PER-005, local STT, p50 ≤ 4 s.** Already measured: 2.1–2.7 s in the whisper fixture
  test, 2.4 s in the soak run. Confirm with `pnpm perf:soak` (30 minutes, working mic).

| Date | Build | Provider / model | PER-003 p50 / p95 | PER-004 p50 | PER-005 p50 | PER-006 | Result |
|---|---|---|---|---|---|---|---|
| | | | | | | | |
