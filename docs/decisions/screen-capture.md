# Decision: screen capture with `xcap`

| | |
|---|---|
| Task | A1-09 (SRS-B2) |
| Requirements | SCR-001..005, PER-008, CON-05 |
| Date | 26 November 2026 |
| Status | Decided (two-monitor check still to be run on real hardware, see below) |
| Versions checked | `xcap` 0.9.10, `windows-capture` 2.0.1, Windows 11 (build 26300) |

## Question

Which crate takes Veilr's on-demand screenshots (Assist, Code): `xcap` or `windows-capture`?
Criteria from plan.md §2: speed of one 1080p capture, and multi-monitor reliability.

## Licences (CON-05)

| Crate | Licence | Windows deps |
|---|---|---|
| `xcap` 0.9.10 | Apache-2.0 | `windows` 0.62 (the version Tauri and `src-tauri` already use), `image`, `log`, `scopeguard`, `thiserror`, `widestring` |
| `windows-capture` 2.0.1 | MIT | its own `windows` bindings, encoder stack |

Both are allowed.

## Method

A throwaway bench (not committed) took 30 full-monitor screenshots per backend, each
into an owned CPU buffer, and timed each one. "Session per screenshot" matches how
Veilr captures: one image on a hotkey, no capture session left running.

- `xcap::Monitor::capture_image()`. With default features xcap 0.9 uses GDI `BitBlt`;
  its Windows Graphics Capture path is behind the opt-in `wgc` feature.
- `windows-capture` Windows Graphics Capture (WGC): start a session, copy the first
  frame, stop. No cursor, no yellow border.
- `windows-capture` DXGI Desktop Duplication: open a duplication, take the first
  non-empty frame, drop it.

Machine: Intel Iris Xe laptop, one monitor, 1920×1080 at 125 % scaling, release build.

## Results (two runs)

| Backend | First | p50 | p95 | Max |
|---|---|---|---|---|
| xcap (GDI) | 41.6 / 33.9 ms | **33.4 / 33.2 ms** | 36.6 / 36.6 ms | 41.6 / 38.2 ms |
| windows-capture DXGI | 54.1 / 35.3 ms | 48.7 / 44.9 ms | 58.8 / 56.6 ms | 62.1 / 65.1 ms |
| windows-capture WGC | 191.6 / 145.2 ms | 146.3 / 115.9 ms | 167.2 / 137.6 ms | 191.6 / 145.2 ms |

No backend failed in 180 captures. Encoding and downscaling are not included; they are
the same for every backend (A4-06).

## Multi-monitor

- Only one monitor was attached to the test machine, so **the two-monitor test has not
  been run yet.** Both crates enumerate monitors with position, size, scale and primary
  flag, which is all A4-06 needs to pick "the monitor the overlay is on".
- To finish the check: attach a second monitor (ideally with different scaling and a
  negative origin, left or above the primary), run the same bench, and add the numbers
  here. A4-06's unit tests cover choosing the monitor; this check covers the capture call.

## Decision

**`xcap`**, used for one-shot monitor captures in `crates/veilr-screen` (A4-06):

- Fastest on a 1080p screenshot (p50 about 33 ms, against 45–49 ms for DXGI and
  116–146 ms for WGC with a new session per image), and well inside PER-008.
- GDI capture respects `WDA_EXCLUDEFROMCAPTURE` (checked in [wda.md](wda.md)), so the
  overlay is not in Veilr's own screenshots. WGC also draws a yellow capture border on
  Windows 10 builds where it can't be turned off; GDI never does.
- It shares the `windows` 0.62 crate with the app shell, so there is no second copy of
  the bindings, and it has a much smaller dependency tree than `windows-capture`.
- If a later need appears (for example HDR or DRM-protected content shows as black with
  GDI), turn on xcap's `wgc` feature, or move that case to `windows-capture` DXGI, behind
  the same `ScreenSource` trait.

`cargo deny check` runs again when the dependency is added in A4-06.

## A4-06 result (capture + downscale + encode, PER-008)

`cargo test -p veilr-screen --release --test live_capture -- --ignored --nocapture`, same
machine, 10 captures each of the 1920×1080 primary monitor:

| Format | Output | p50 | Max |
|---|---|---|---|
| JPEG 85 | 1920×1080, ~200 KB | 91 ms | 101 ms |
| PNG (fast compression) | 1920×1080, ~460 KB | 104 ms | 119 ms |

Well inside the 300 ms budget. `cargo deny check` passes with `xcap` and `image`.
