# Decisions: screenshots, capture test, hotkey answers, capabilities (A4-06..A4-12)

| | |
|---|---|
| Tasks | A4-06 .. A4-12 |
| Requirements | SCR-001..005, PER-008, OVL-008..010, HKY-002, HKY-003, SEC-001, SEC-002, USA-003, F-OV-08 |
| Date | 27 November 2026 |
| Status | Decided |

## Coding help screenshot queue (SCR-005)

- The add-screenshot hotkey (`hotkeys.queueShot`, default `Ctrl+Shift+Alt+C`, `null` = off)
  captures the screen into an in-memory queue. The next Code request sends the queued shots,
  oldest first, plus one of the current screen: at most `MAX_SHOTS_PER_REQUEST` = 4, so the
  queue holds 3.
- It reaches the Assistant through a new **default method** on the contract's
  `ScreenSource`: `capture_batch(opts)`. The default takes one fresh shot, so sources without
  a queue (mocks, `veilr-dev`'s image file) need no change. Track B's Assistant should call
  `capture_batch` for Code and `capture` for Assist.
- The fresh shot is taken first; if it fails, the queue is kept.
- Until the join, `src-tauri/src/app_state.rs` wraps the mock Assistant so Assist and Code
  really capture (and log count and size) before the mock answers. J-01 removes the wrapper.

## Capture test (OVL-010)

- The Core sets `data-capture-test` on the overlay's `<html>` with `WebviewWindow::eval`;
  `overlay.css` then paints the whole window magenta (`MARKER_RGB`). No new event was needed.
- Verdict from the overlay's rectangle in the capture (inset 12 px, every 4th pixel):
  more than 2 % marker = **visible**; at least 95 % pure black = **black box**
  (`WDA_MONITOR`); otherwise **hidden** (pass). A desktop that is pure black right behind the
  panel would read as a black box; dark themes in real apps are not pure black.
- Checked on this machine (`VEILR_CAPTURE_TEST_ON_START=1`, debug builds):

  | Exclusion | Verdict | Marker | Black | Result |
  |---|---|---|---|---|
  | `WDA_EXCLUDEFROMCAPTURE` | hidden | 0 % | 0 % | pass |
  | forced `WDA_MONITOR` | black box | 0 % | 100 % | fail |
  | forced off | visible | 100 % | 0 % | fail |

## Hotkey-started answers in the panel (HKY-003)

- New command `ai_attach { onEvent: Channel<ResponseEvent> }`: the overlay registers one
  long-lived channel; requests a hotkey starts stream into it. A generation counter means only
  the newest hotkey request writes there, so a replaced request's late `cancelled` can't end
  the new answer. Additive change to `src/lib/ipc.ts`.

## Capabilities (SEC-001, SEC-002)

- `build.rs` generates `allow-<command>` for every command in `src-tauri/src/command_list.rs`;
  `src-tauri/capabilities/<window>.json` grants each window its own set. The overlay cannot
  call `data_wipe`, `secret_*`, `settings_set`, `provider_save`, `personal_*`,
  `session_delete` or `session_export`. A test keeps the list, the handler and the files in step.
- Every window gets an `on_navigation` / `on_new_window` guard: bundled pages load; `http(s)`
  and `mailto` links open in the default browser (`ShellExecuteW`); anything else is blocked.
- CSP adds `object-src 'none'; base-uri 'none'; frame-src 'none'; form-action 'none'`.

## Placement, font size, theme (OVL-008, USA-003, F-OV-08)

- Placements are saved 700 ms after the panel stops moving, most recent first, at most 8
  monitors. `MonitorPlacement` gained optional `layout` and `opacityPct` (whole percent, so the
  type stays `Eq`).
- `OverlayState` gained `fontSizePx` and `theme`; the Core follows `Settings.overlay` through
  the settings watcher, so the Settings window only needs `settings_set`.
- Light theme overrides every shared colour token for the overlay. In the dark theme the
  overlay also lightens `accent` and `danger` and darkens `accent-fg`: over a bright desktop
  the shared values were 4.1:1, 3.8:1 and 3.1:1 (button text), below WCAG AA. Code blocks stay
  dark in both themes to match the Shiki theme. `theme.test.ts` checks every text token at
  4.5:1 over black and white backdrops.
