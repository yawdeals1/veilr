# Capture matrix

Is the Veilr overlay hidden from screen capture (OVL-002, OVL-003)? This file holds the
manual test procedure (SRS §10.1) and dated results. Add a row each time a check is run;
don't overwrite old rows. Screen-share hiding is **best-effort**: record failures plainly.

## Procedure

Setup:

1. Run the build under test (`pnpm tauri dev` or the installed app). The overlay
   appears at the top right. Put something recognisable behind it, for example a
   full-screen Notepad with large text.
2. Note the Windows version (`winver`) and the capture tool's version.
3. Note the overlay's `captureExclusion` state. The panel shows a banner if it's
   anything other than `excluded`.

For each tool below, with the overlay **visible and not click-through**, then again with
**click-through on** (Ctrl+Shift+T):

| Tool | How to check | Pass |
|---|---|---|
| OBS: Display Capture | Add a Display Capture source for the overlay's monitor. Try each capture method OBS offers (Automatic, DXGI Desktop Duplication, Windows 10 (1903 and up)). Look at the preview, and record 5 s to check the file. | The content behind the panel shows; no panel, no black box. |
| OBS: Window Capture | Add a Window Capture source and look for "[veilr.exe]: Veilr" in the window list. If it's listed, pick it with each capture method (BitBlt, Windows 10 (1903 and up)). | The panel isn't listed, or the source is empty or black. Its content is never visible. |
| Snipping Tool: rectangle | Win+Shift+S, drag a rectangle over the panel. | The content behind the panel shows. |
| Snipping Tool: full screen | Win+Shift+S, full-screen mode. | Same. |
| Snipping Tool: window | Win+Shift+S, window mode, hover the panel. | The panel can't be picked, or the snip is empty or black. |
| Snipping Tool: video | Snipping Tool, Record, over the panel, 5 s. | The panel isn't in the recording. |
| Settings / Library windows | Open Settings from the tray, repeat the Display Capture and Snipping Tool rectangle checks. | Hidden while `overlay.excludeSettingsFromCapture` is on (default). |

Fallback checks (debug builds only), so the warning paths are covered too:

- `VEILR_FORCE_CAPTURE_FALLBACK=monitor`: expect a **black box** where the panel is, and the black-box banner on the panel.
- `VEILR_FORCE_CAPTURE_FALLBACK=fail`: expect the panel to be **visible** in captures, with the "can't be hidden" banner.

## Results

### Automated proxy: Windows capture APIs

These are the APIs that capture tools are built on: GDI `BitBlt`, used by BitBlt-mode
tools; DXGI Desktop Duplication and Windows Graphics Capture, used by OBS Display
Capture. Each was checked by grabbing the whole monitor with the panel shown and then
hidden, and **looking at the "shown" image**. A pixel diff of the panel area was too
noisy because the windows behind it kept changing.

| Date | Windows | Build | Exclusion | GDI BitBlt | DXGI Duplication | Windows Graphics Capture |
|---|---|---|---|---|---|---|
| 26 Nov 2026 | 11, 26H2 (26300) | dev, A1-06..A1-08 | `excluded` (affinity `0x11`) | Pass: panel absent | Pass: panel absent | Pass: panel absent |
| 26 Nov 2026 | 11, 26H2 (26300) | dev, `VEILR_FORCE_CAPTURE_FALLBACK=fail` (control) | `failed` (affinity `0x0`) | not inspected | not inspected | Panel visible, with "can't be hidden" banner, as expected |

The control shows the method does detect the panel when it isn't excluded. (For the
excluded run all three "shown" images were inspected.)

Machine: Intel Iris Xe laptop, one 1920×1080 monitor at 125 %. The bench is the A1-09
spike (see [../decisions/screen-capture.md](../decisions/screen-capture.md)).

### Manual: OBS and Snipping Tool

| Date | Windows | Tool and version | Check | Click-through | Result | Tester / notes |
|---|---|---|---|---|---|---|
| _pending_ | | OBS Studio | Display Capture (each method) | off / on | | OBS isn't installed on the dev machine |
| _pending_ | | OBS Studio | Window Capture (BitBlt, WGC) | off / on | | |
| _pending_ | | Snipping Tool | Rectangle / full screen / window / video | off / on | | |
| _pending_ | | OBS + Snipping Tool | Settings and Library windows | n/a | | |

## Known limits

- Capture exclusion needs Windows 10 version 2004 or later. Older builds fall back to
  `WDA_MONITOR` (black box) and the panel says so.
- Hardware capture cards and phone cameras pointed at the screen can't be blocked.
- Some conferencing apps capture in ways not covered here (Zoom, Teams and Meet share
  checks are added when they're run).
