# AGENTS.md

Instructions for any coding agent working in this repository. Read this whole file before writing code.

## What Veilr is

A free, MIT-licensed Windows desktop AI copilot built in Rust with Tauri 2 and a React + TypeScript UI. A transparent overlay, hidden from screen capture, listens to the mic ("You") and system audio ("Them"), transcribes them, reads the screen on demand, and streams AI suggestions. No accounts, no backend, no telemetry. Users bring their own keys.

## Source of truth

| File | Use it for |
|---|---|
| `Veilr_PRD.md` | What the product does and why. User stories, features, priorities (P0/P1/P2). |
| `Veilr_SRS.md` | Exact requirements by ID (`OVL-001`, `LLM-004`, ...), architecture, IPC contract, schema, NFRs. |
| `plan.md` | Order of work, the Track A / Track B split, directory ownership, decisions on open questions, task IDs. |

If these disagree, `plan.md` wins on *how/when* (it records later decisions, such as the Cargo workspace layout), and the SRS wins on *what*. If you can't resolve a conflict, stop and ask.

## Step 1: find your track

Work is split into two tracks that run **in parallel and never depend on each other** (see `plan.md` §1).

- Branch `track-a` or `track-a/*` → you are **Track A (Native & Shell)**.
- Branch `track-b` or `track-b/*` → you are **Track B (Intelligence & Data)**.
- Branch `main` with Phase 0 not done → you are doing **Phase 0**.
- Anything else, or unsure → ask the human which track you're on.

Check with `git branch --show-current`.

## Step 2: pick the next task

1. Open your track's board (`board/track-a.md` or `board/track-b.md`); each task links to its GitHub issue. `plan.md` has the same tasks plus context.
2. Find the first milestone whose box in `plan.md` §10 is unchecked.
3. Do its tasks in order, unless the human names a specific task ID.
4. When all of a milestone's exit criteria pass, tick its box in `plan.md` §10. Don't edit any other part of `plan.md` without asking.

## Ownership rules (the most important rules here)

Each directory belongs to one track. **Never create, edit or delete files in a directory owned by the other track**, even to fix a small bug. Note the problem in your summary to the human instead.

| Owner | Paths |
|---|---|
| Track A | `src-tauri/`, `crates/veilr-audio/`, `crates/veilr-stt-local/`, `crates/veilr-screen/`, `src/windows/overlay/`, `src/lib/ipc-mock/overlay.ts`, `.github/workflows/release.yml`, `docs/testing/`, `docs/decisions/` (A's spikes) |
| Track B | `crates/veilr-llm/`, `crates/veilr-stt-cloud/`, `crates/veilr-context/`, `crates/veilr-store/`, `crates/veilr-dev/`, `src/windows/settings/`, `src/windows/library/`, `src/windows/onboarding/`, `src/lib/ipc-mock/data.ts`, `docs/providers.md` |
| Frozen (Phase 0) | `crates/veilr-contract/`, `src/lib/ipc.ts`, `src/lib/bindings/` (generated), `src/components/ui/`, root `Cargo.toml` workspace section, `.github/workflows/ci.yml`, `deny.toml` |

Adding a dependency to *your own* crate's `Cargo.toml` or a package to `package.json` is fine. Mention it in your summary.

### Cross-track rules

- **Track B crates must never depend on `tauri`** or on any Track A crate. They talk to the app through contract traits (`EventSink`, `ScreenSource`, `ResponseSink`).
- **Track A must never depend on Track B crates** until step J (the join). Until then, `src-tauri/src/app_state.rs` uses the mocks from `veilr-contract` (feature `mock`).
- **UI code calls the backend only through `src/lib/ipc.ts`.** Never call `invoke` or `listen` directly in a window.
- If you need something from the other track, **use the mock** and move on. Never wait, never implement the other side.

### Changing the contract (`crates/veilr-contract`)

- **Additive** changes (new enum variant, new optional field with a serde default, new DTO): allowed, in a separate commit that touches only `crates/veilr-contract/` and the regenerated `src/lib/bindings/`. Update the matching mock. Tell the human so it gets merged to `main` for the other track.
- **Breaking** changes (renaming, removing, changing a signature or a field's type): **stop and ask the human first.**

## Hard constraints

- **License (CON-05):** dependencies must be MIT, Apache-2.0, BSD, ISC, Zlib, MPL-2.0 or similar. **No GPL/AGPL/LGPL.** `cargo deny check` must pass. Check a crate's license before adding it.
- **No cue code (CON-06):** cue (github.com/Blueturboguy07/cue) is GPL-3.0 and is a behaviour reference only. Never copy, paste or translate its source. Don't fetch its source files to "see how they did it".
- **Secrets (CON-07, SET-002, SET-003):** API keys never go into plain-text files, logs, SQLite, error messages, test fixtures or the UI after saving. Keys live in Windows Credential Manager via `keyring`. All logging goes through the redaction layer. Test fixtures use fake keys like `sk-test-000`.
- **Privacy (AUD-009, SCR-004, SEC-003):** never write raw audio to disk outside the `debug-wav` dev feature. Screenshots stay in memory. No telemetry, analytics or crash reporting, ever.
- **Network:** only call endpoints the user configured. Use `reqwest` with rustls and the OS certificate store.
- **Endpoint details change.** Verify provider endpoint paths, headers and model ids against current provider docs when implementing an adapter; keep them as constants in the adapter file.

## Code conventions

### Rust

- Stable toolchain, edition 2021. Async with Tokio.
- Errors: `thiserror` for library error types; convert to `veilr_contract::UserError` at service boundaries with a plain-English message that says what happened and what to do next (USA-002). `anyhow` only in `veilr-dev` and tests.
- No `unwrap()` / `expect()` outside tests and startup code that truly can't fail. No `panic!` in worker tasks.
- Audio callbacks: no allocation, no locks, no logging, no blocking (AUD-004).
- Blocking work (whisper inference, file parsing) goes in `spawn_blocking`.
- Windows-only code sits behind `#[cfg(target_os = "windows")]` modules with a trait in front (POR-001).
- Every public item has a doc comment (MNT-003).
- Logging with `tracing`. Never log request bodies that might contain transcript, personal context or keys at `info` or above.

### TypeScript / React

- Strict TypeScript. Types for IPC come from `src/lib/bindings/` (generated by `ts-rs`). Never hand-write a type that mirrors a Rust type.
- Tailwind for styling, using shared primitives from `src/components/ui/`. Components specific to a window live in that window's folder.
- Model output is rendered with `react-markdown` + `rehype-sanitize`. Never `dangerouslySetInnerHTML` (SEC-005).
- Streaming text: buffer in a ref, flush once per `requestAnimationFrame` (SRS A.4).

## Commands

```powershell
# Rust
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p <crate>                 # one crate
cargo deny check

# Regenerate TS bindings from the contract (ts-rs exports on test)
cargo test -p veilr-contract

# UI
pnpm install
pnpm dev                              # browser, uses ipc-mock (Track B UI work)
pnpm lint
pnpm test

# App
pnpm tauri dev                        # full app (Track A)
pnpm tauri build                      # installer

# Track B dev CLI
cargo run -p veilr-dev -- --help
```

On this machine the shell is PowerShell; use `;` not `&&` to chain commands.

## Testing expectations

- New logic gets unit tests. Prompts get `insta` snapshots. Provider adapters get `wiremock` contract tests from recorded fixtures (never live keys in tests or CI).
- Tests needing whisper model files or live keys are behind a cargo feature or `#[ignore]` and documented.
- UI: Vitest + Testing Library for components and forms.
- Before saying a task is done, run fmt, clippy, the tests for the crates you touched, and `pnpm lint && pnpm test` if you touched UI. Report the real results, including failures.

## Definition of done for a task

1. Meets the SRS requirements listed for it in `plan.md`.
2. fmt, clippy (`-D warnings`), tests and lint pass.
3. Only files in your track's directories changed (plus additive contract changes, called out separately).
4. Public items documented. Any decision made during a spike is written in `docs/decisions/<topic>.md`.
5. Commit message starts with the task ID and lists requirement IDs, for example:
   `A2-02: WASAPI loopback capture with silence gap-fill (AUD-002, SRS A.2)`

## When to stop and ask the human

- A breaking contract change seems needed.
- The SRS, PRD and plan contradict each other in a way that changes behaviour.
- A needed dependency's license is unclear or not on the allowed list.
- A task needs a live API key, real hardware test (OBS, Zoom, headphones) or a purchase.
- You'd need to touch the other track's files.

## Responsible use

Veilr is a productivity and accessibility tool. Don't add features or copy aimed at cheating on exams or interviews, or at hiding from proctoring software. Keep screen-share hiding described as best-effort.
