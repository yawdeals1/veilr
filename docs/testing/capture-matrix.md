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
| Snipping Tool: rectangle | Win+Shift+S, drag a rectangle over the panel. | The content behind the panel shows. |
| Snipping Tool: full screen | Win+Shift+S, full-screen mode. | Same. |
| Snipping Tool: window | Win+Shift+S, window mode, hover the panel. | The panel can't be picked, or the snip is empty or black. |
| Snipping Tool: video | Snipping Tool, Record, over the panel, 5 s. | The panel isn't in the recording. |
| Settings / Library windows | Open Settings from the tray, repeat the Snipping Tool rectangle check. | Hidden while `overlay.excludeSettingsFromCapture` is on (default). |

Fallback checks (debug builds only), so the warning paths are covered too:

- `VEILR_FORCE_CAPTURE_FALLBACK=monitor`: expect a **black box** where the panel is, and the black-box banner on the panel.
- `VEILR_FORCE_CAPTURE_FALLBACK=fail`: expect the panel to be **visible** in captures, with the "can't be hidden" banner.

## Results

### Automated proxy: Windows capture APIs

These are the APIs that screen capture and screen-sharing tools are built on: GDI
`BitBlt`, DXGI Desktop Duplication and Windows Graphics Capture. Each was checked by grabbing the whole monitor with the panel shown and then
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

### Snipping Tool

Run by script: Win+Shift+S, then a mouse drag, with the snip read back from the
clipboard and inspected. The panel was visible on screen, with exclusion `excluded`.

| Date | Windows | Check | Click-through | Result | Notes |
|---|---|---|---|---|---|
| 26 Nov 2026 | 11, 26H2 (26300) | Rectangle over the panel plus margin (636×780) | off | **Pass**: the window behind the panel shows, no panel and no black box | dev build |
| 26 Nov 2026 | 11, 26H2 (26300) | Rectangle covering the whole screen (1912×1072), standing in for full-screen mode | off | **Pass**: panel area shows the window behind it | dev build |
| _pending_ | | Window mode, video, click-through on, Settings/Library windows | | | not run yet |

### Recording and conferencing apps (A5-08, SRS §10.2 item 2)

These need a person: a meeting needs a **second participant** (a second account on a phone
or another PC) to look at what the share actually sends. The sender's own preview isn't
enough, because some apps draw it locally.

For each row: share the **entire screen** with the panel visible over recognisable
content, and check on the receiving side. Then share **just the window behind the panel**
(where the app offers window sharing): the panel must not appear on top of it either. Do
each with click-through off and on. Record the app version, and anything odd (flicker, a
black box, the panel appearing for a moment when sharing starts).

Result values: **Pass** (panel absent, content behind it visible), **Black box** (panel
area blacked out: a partial pass, record it), **Fail** (panel visible).

| Date | Windows | App and version | Capture mode | Screen share | Window share | Click-through on | Notes |
|---|---|---|---|---|---|---|---|
| _pending_ | | OBS Studio | Display Capture: Windows 10 (1903 and up) / WGC | | n/a | | Also try Window Capture of the window behind |
| _pending_ | | OBS Studio | Display Capture: DXGI Desktop Duplication | | n/a | | |
| _pending_ | | OBS Studio | Display Capture: BitBlt (legacy) | | n/a | | Pick the mode in the source's properties |
| _pending_ | | Snipping Tool | Window mode, video | | | | Rows still open from the table above |
| _pending_ | | Microsoft Teams (new) | Share content → Screen | | | | |
| _pending_ | | Google Meet in Chrome | Present → Entire screen | | | | Also Present → A window |
| _pending_ | | Google Meet in Chrome | Present → A tab | n/a | n/a | n/a | The panel isn't in a tab; expect Pass, record it once |
| _pending_ | | Zoom Workplace | Screen capture mode: Automatically select | | | | Mode is set in Zoom Settings → Share screen → Advanced → Screen capture mode |
| _pending_ | | Zoom Workplace | Advanced capture with window filtering | | | | |
| _pending_ | | Zoom Workplace | Advanced capture without window filtering | | | | |
| _pending_ | | Zoom Workplace | Legacy operating systems | | | | Oldest path; a black box is likely |
| _pending_ | | Discord | Screen share → Screens | | | | Also the "Applications" tab |

## Known limits

- Capture exclusion needs Windows 10 version 2004 or later. Older builds fall back to
  `WDA_MONITOR` (black box) and the panel says so.
- Hardware capture cards and phone cameras pointed at the screen can't be blocked.
- Conferencing apps can capture in ways the API checks above don't cover; their rows
  above are the record. Screen-share hiding stays **best-effort**.
