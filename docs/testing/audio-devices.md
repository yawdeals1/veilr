# Manual check: audio device changes, pause and WAV dump (A2-06 to A2-08)

These steps need real hardware, so they are not in CI. Unit tests cover the same logic against a fake backend (`crates/veilr-audio/src/engine/tests.rs`). Live WASAPI checks run with:

```powershell
cargo test -p veilr-audio --test live_wasapi -- --ignored --nocapture --test-threads=1
```

## Setup

```powershell
$env:RUST_LOG = "info,veilr_audio=debug"
pnpm tauri dev --features debug-wav
```

Start a session so capture is active. The header shows **listening**.

## A2-06: plug and unplug (AUD-005, REL-002)

| # | Do | Expect |
|---|---|---|
| 1 | Settings → Audio, both devices on "Default". Plug in USB or 3.5 mm headphones. | Within 2 s the log shows `default audio device changed; reopening`. The header stays **listening** and audio comes from the new device. |
| 2 | Unplug the headphones. | Within 2 s capture moves back to the speakers or built-in mic. No crash, and the session stays active. |
| 3 | Select the headset mic by name in Settings, then unplug it. | Within 2 s the header shows **You: disconnected** and one error message appears. No further errors appear while it stays unplugged. |
| 4 | Plug the headset back in. | Within 2 s **You: disconnected** goes away and the log shows `audio device is back; capture resumed`. |

## A2-07: pause (AUD-007, F-AU-08)

| # | Do | Expect |
|---|---|---|
| 1 | Press Ctrl+Shift+L. | The header shows **paused** at once (under 200 ms) and the level meters drop to 0. |
| 2 | Talk for 10 s. | The WAV dump doesn't grow (there's no transcript until A3). |
| 3 | Press Ctrl+Shift+L again, or click **Resume**. | The header shows **listening**. The device is not reopened (no `audio capture started` log line). |

## A2-08: WAV dump (AUD-009)

1. Open `%TEMP%\veilr-debug-wav` (or `$env:VEILR_DEBUG_WAV_DIR`). Each stream has a `you-*.wav` and a `them-*.wav` file.
2. Play them. They should be clean 16 kHz mono with no clicks or gaps. A device change starts a new file.
3. `pnpm tauri build --features debug-wav` must fail with the `debug-wav ... dev builds only` error. A normal `pnpm tauri build` writes no audio files.
