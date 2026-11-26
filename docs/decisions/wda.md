# Decision: capture exclusion via direct `SetWindowDisplayAffinity`

| | |
|---|---|
| Task | A1-02 (SRS-B3) |
| Requirements | OVL-002, OVL-003, SRS A.1 |
| Date | 26 November 2026 |
| Status | Decided |
| Versions checked | `tauri` 2.12.7, `tao` 0.37.3, `windows` 0.62.2, Windows 11 (build 26300) |

## Question

Use Tauri's `contentProtected` / `set_content_protected`, or call `SetWindowDisplayAffinity` ourselves?

## Findings

1. **`contentProtected` does set the right flag.** In `tao` 0.37.3,
   `platform_impl/windows/window.rs` `set_content_protection(true)` calls
   `SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)` (not just `WDA_MONITOR`).
2. **But it throws the result away** (`let _ = SetWindowDisplayAffinity(...)`). On
   Windows builds older than 2004, where `WDA_EXCLUDEFROMCAPTURE` fails, we would never
   find out, so we couldn't fall back to `WDA_MONITOR` or warn the user, which OVL-002 requires.
3. A direct call through the `windows` crate returns a `Result`, so the fallback chain in
   SRS A.1 is a few lines. Tauri hands out the `HWND` with `WebviewWindow::hwnd()`, and the
   `windows` version we depend on (0.62) is the same one Tauri uses, so no conversion is needed.
4. Display affinity isn't part of the window styles, so tao rewriting `GWL_EXSTYLE` (it
   does that on every flag change, for example click-through) doesn't clear it. Checked on
   the running app: affinity stays `0x11` after hide/show and click-through toggles.

## Decision

**Direct `SetWindowDisplayAffinity` call** (`src-tauri/src/wm/capture.rs`), as plan.md §2
recommended:

- Try `WDA_EXCLUDEFROMCAPTURE`. If that fails, try `WDA_MONITOR` and report
  `CaptureExclusion::MonitorFallback`. If both fail, report `CaptureExclusion::Failed`.
- On fallback or failure, emit `CoreEvent::UserError` (`ErrorCode::CaptureExclusion`) and
  set `OverlayState.captureExclusion`. The overlay shows a persistent banner from the
  state, so the warning isn't lost if the event fires before the page listens.
- The overlay is created **hidden**, excluded, and only then shown, so its first frame
  is never captured. Exclusion is re-applied on every show, which also covers a recreated
  native window.
- Settings, Library and Onboarding are excluded when
  `overlay.excludeSettingsFromCapture` is on (default) (OVL-003).
- The fallback logic sits behind a `DisplayAffinity` trait with unit tests for all three
  outcomes.

## How it was verified

On Windows 11 with the dev build (`pnpm tauri dev`):

| Check | Result |
|---|---|
| `GetWindowDisplayAffinity` on the overlay | `0x11` (`WDA_EXCLUDEFROMCAPTURE`) |
| Full-screen GDI capture (`CopyFromScreen`) with the overlay visible | overlay absent from the image |
| `VEILR_FORCE_CAPTURE_FALLBACK=monitor` | affinity `0x1`, overlay is a black box in the capture, warning logged and banner shown |
| `VEILR_FORCE_CAPTURE_FALLBACK=fail` | affinity `0x0`, overlay visible in the capture with the "can't be hidden" banner |
| Settings / Library / Onboarding | affinity `0x11` |

`VEILR_FORCE_CAPTURE_FALLBACK` is read only in debug builds.

OBS (Display Capture and Window Capture) and Snipping Tool are manual checks; their
results go in `docs/testing/capture-matrix.md` (A1-10).

## Related findings for OVL-001 / OVL-005

- **No-activate.** tao rebuilds `GWL_EXSTYLE` from its own flags on every change, so a
  `WS_EX_NOACTIVATE` set with `SetWindowLongPtr` would be lost the first time click-through
  is toggled. We use `focusable(false)` instead, which makes tao include
  `WS_EX_NOACTIVATE` itself. For Ask, the overlay is made focusable and focused, and set
  back to non-focusable when it loses focus.
- **Taskbar.** tao's `skip_taskbar` calls `ITaskbarList::DeleteTab` once, at creation,
  while the window is still hidden, and Windows adds the tab back when the window is
  shown. We call `set_skip_taskbar(true)` again after every show.
- **Window creation from commands.** Building a webview window from a sync (main-thread)
  Tauri command deadlocks in WebView2 on Windows, so `window_open` is async and runs only
  the native steps on the main thread.
