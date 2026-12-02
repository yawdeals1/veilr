# Contributing to Veilr

Thanks for helping. Veilr is MIT licensed; by contributing you agree your work is released
under the same license.

## Before you start

- Read [ARCHITECTURE.md](ARCHITECTURE.md) for how the pieces fit, and
  [Veilr_SRS.md](Veilr_SRS.md) for the requirements (IDs like `LLM-004`).
- For anything bigger than a bug fix, open an issue first so we can agree on the approach.
- Coding agents: [AGENTS.md](AGENTS.md) has the full rules and is the source of truth.

## Set up

You need Rust stable (`rust-toolchain.toml`), Node.js with pnpm, the Visual Studio C++
build tools, CMake and LLVM on `PATH` (whisper.cpp builds from source), and WebView2.

```powershell
pnpm install
pnpm tauri dev                         # the full app, with your real settings and keys
$env:VEILR_MOCK = "1"; pnpm tauri dev  # the app on mock services (no keys needed)
pnpm dev                               # the UI alone in a browser, on src/lib/ipc-mock
cargo run -p veilr-dev -- --help       # the services from the command line
```

## Checks

Run these before you open a pull request; CI runs the same ones.

```powershell
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check
pnpm lint
pnpm test
pnpm e2e                               # E2E against the real app (needs tauri-driver)
```

Optional: `cargo test -p veilr-stt-local --features whisper-fixture-tests --release`
(downloads whisper models), and `pnpm perf` for the performance numbers.

## Rules

- **Licenses.** Dependencies must be MIT, Apache-2.0, BSD, ISC, Zlib, MPL-2.0 or similar.
  No GPL, AGPL or LGPL. `cargo deny check` and `pnpm licenses:check` enforce this. After
  changing dependencies, regenerate `THIRD_PARTY_NOTICES` with `pnpm notices`.
- **Secrets.** API keys go only through `SecretsService` (Windows Credential Manager).
  Never into files, logs, SQLite, error messages, fixtures or the UI. Test fixtures use fake
  keys like `sk-test-000`.
- **Privacy.** No telemetry, analytics or crash reporting. Raw audio never touches the disk;
  screenshots stay in memory. Only call endpoints the user configured.
- **Logging.** Use `tracing`; never log transcript, personal context, request bodies or
  keys at `info` or above.
- **Errors.** Library errors use `thiserror`; at service boundaries convert to
  `veilr_contract::UserError` with a plain-English message that says what happened and what
  to do next. No `unwrap()`/`expect()` outside tests.
- **Audio callbacks** never allocate, lock, log or block. Blocking work goes in
  `spawn_blocking`.
- **UI.** Windows call the backend only through `src/lib/ipc.ts`. IPC types are generated
  from `crates/veilr-contract` (`pnpm bindings`); never hand-write them. Model output is
  rendered with `react-markdown` and `rehype-sanitize`, never `dangerouslySetInnerHTML`.
- **Docs.** Every public Rust item has a doc comment. Record design decisions in
  `docs/decisions/`.
- **Tests.** New logic gets unit tests; prompts get `insta` snapshots; provider adapters
  get `wiremock` tests from recorded fixtures (never live keys).
- **Responsible use.** Don't add features or wording aimed at cheating on exams or
  interviews or at hiding from proctoring software. Describe screen-share hiding as
  best-effort.

## Commits and pull requests

- Start the commit message with the task or issue it addresses and list requirement IDs,
  for example `LLM-007: retry once before the first token`.
- Keep pull requests focused, and add a line to `CHANGELOG.md` under **Unreleased** for
  anything a user would notice.

## Releases

Versions follow SemVer. Tagging `vX.Y.Z` (matching `version` in `src-tauri/tauri.conf.json`)
runs `.github/workflows/release.yml`, which builds the installer, checks its size, runs the
E2E suite and creates a **draft** release with checksums. A maintainer smoke-tests it and
publishes it.
