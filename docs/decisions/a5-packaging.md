# Decision: installer, releases, logging and E2E (A5-01 to A5-04)

| | |
|---|---|
| Task | A5-01, A5-02, A5-03, A5-04 |
| Requirements | BLD-001, BLD-004, BLD-006, SET-003, REL-004, SRS §6.1, SRS §10.1 |
| Date | 27 November 2026 |
| Status | Decided |

## Installer (A5-01)

- NSIS only (`bundle.targets = ["nsis"]`), app id `com.veilr.app`, per-machine install (`installMode: perMachine`) into `C:\Program Files\Veilr`, with one UAC prompt at install and update. Changed from per-user on 2 December 2026 at the maintainer's request. Settings, models and logs stay per-user in `%APPDATA%`/`%LOCALAPPDATA%`. The MIT license is shown on the installer's license page.
- WebView2: `embedBootstrapper` (silent). The installer carries the small bootstrapper (about 1.8 MB), which downloads the runtime only on machines that lack it. Windows 11 and up-to-date Windows 10 already have it. `offlineInstaller` would add about 127 MB and break BLD-006.
- **Size gate (BLD-006):** the `installer` job in `release.yml` fails if any NSIS `.exe` is over 25,000,000 bytes (decimal MB, the stricter reading). `ci.yml` is frozen from Phase 0, so the gate runs in `release.yml`, which triggers on every PR that touches the app, not only on tags.

## Releases (A5-02)

- `v*` tag → build, size gate, E2E, then a **draft** GitHub Release with the installer, one `<installer>.sha256` per file (`sha256sum` format) and `SHA256SUMS.txt`. A maintainer publishes the draft after a smoke test (the build is unsigned, PRD-5).
- A tag with a suffix (`v0.1.0-rc.1`) is marked pre-release. The tag's version core must equal `version` in `src-tauri/tauri.conf.json`, or the job fails.
- Checksums are written with `Get-FileHash` on the runner, so they need no extra tool.

## Logs and panic hook (A5-03)

- Files in `%LOCALAPPDATA%\com.veilr.app\logs`, named `veilr.YYYY-MM-DD.log` (UTC date). At 10 MB a file continues as `veilr.YYYY-MM-DD.1.log`, `.2.log` and so on. Files whose last write is over 7 days old are deleted at startup and at each rotation.
- **Own writer, not `tracing-appender`.** `tracing-appender` rotates by time only and has no size cap, and its non-blocking worker only flushes when its guard is dropped, which a panic hook can't do without stopping logging for the rest of the process. `src-tauri/src/logging.rs` is a small synchronous writer behind a mutex. Log volume is low, and audio callbacks never log (AUD-004).
- Every line passes through the contract redaction layer (`redacting_fmt_layer`), on the console too. A test writes a fake `sk-test-000…` key and checks the file holds `[REDACTED]`.
- **Panic hook** (`src-tauri/src/panic.rs`): logs the panic (thread, location, message, all redacted), runs every registered flush hook, then the default hook. The log file registers one. The contract has no flush trait, so the registry is a plain list of callbacks: **J-02 registers Track B's DB writer `flush()` with `veilr_lib::panic::register_flush`**, with no contract change. Hooks run inside the panic hook, so they must not panic and must not block (use `try_lock`).
- Restarting a crashed subsystem (the rest of REL-004) is per subsystem and isn't part of this task.

## E2E (A5-04)

- WebdriverIO 10 + `tauri-driver` + the `msedgedriver` that matches the installed WebView2 (`src-tauri/e2e/fetch-msedgedriver.ps1`). The specs live in `src-tauri/e2e/` (Track A paths). Run `pnpm e2e`.
- The app under test is a debug build (`pnpm tauri build --debug --no-bundle`) started with `VEILR_E2E=1`. In debug builds that variable seeds the mock settings with both tiers on a mock provider, so AI hotkeys stream the mock answer instead of showing the setup prompt. Release builds ignore it. It goes away with the mocks at the join.
- Global hotkeys are pressed with real OS key input (`SendKeys`), because WebDriver key actions go into the page and never reach `RegisterHotKey`. Don't type while the suite runs, and close any running Veilr first (single instance).
- Flows: Say hotkey → mock answer streams and finishes; Ask typed in the panel → answer; click-through hotkey on and off, checked through `overlay_get` and the header badge.
- CI: the `e2e` job in `release.yml`, beside the installer job.
- `pnpm-workspace.yaml` turns off the install scripts of `edgedriver`, `geckodriver` and `esbuild`, which the WebdriverIO packages pull in. pnpm 11 fails `pnpm install` on scripts it hasn't been told about, and none of them are needed.

## Releases and auto-update (2 December 2026)

- The source repo is private, so installers are published to the public repo **`yawdeals1/veilr-releases`**. A `v*` tag creates a **draft** release there (needs the `RELEASES_TOKEN` secret: a token with Contents read/write on that repo). Publishing the draft makes it official.
- Auto-update uses `tauri-plugin-updater`. Tag builds pass `--config src-tauri/tauri.release.conf.json` (`createUpdaterArtifacts`) and sign the installer with the minisign key in the `TAURI_SIGNING_PRIVATE_KEY` / `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` secrets. The public key and the endpoint `https://github.com/yawdeals1/veilr-releases/releases/latest/download/latest.json` are in `tauri.conf.json`. `latest` skips drafts and pre-releases, so only official releases reach users.
- The app checks a minute after launch and every six hours (`src-tauri/src/updater.rs`), waits until no session is active, then runs the installer in passive mode and restarts. Debug, mock, E2E and perf builds don't check; `VEILR_NO_UPDATE=1` turns it off.
- **The private key must be backed up.** Losing it means installed copies can never update again (they'd need a manual reinstall with a new public key).