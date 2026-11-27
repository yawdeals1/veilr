# Decision: one WASAPI backend (`wasapi` crate) for both mic and loopback

| | |
|---|---|
| Task | A2-01, A2-02 (with A2-03 to A2-05 built on it) |
| Requirements | AUD-001 to AUD-004, AUD-006, AUD-008, SRS A.2, POR-001 |
| Date | 27 November 2026 |
| Status | Decided |
| Versions checked | `wasapi` 0.27.0, `ringbuf` 0.6.0, `rubato` 4.0.0, Windows 11 (build 26300) |

## Question

`plan.md` A2-01 names `cpal` for the mic and A2-02 names the `wasapi` crate for loopback. Should the mic use `cpal`, or should both channels use `wasapi`?

## Findings

- **Default device role.** AUD-001 asks for the Windows *default communications* device. On WASAPI, `cpal`'s `default_input_device()` returns the `eConsole` default, and there is no way to ask for `eCommunications`. `wasapi` has `get_default_device_for_role(Direction::Capture, Role::Communications)`.
- **Device ids.** Settings store `mic_device_id` / `output_device_id` and `devices_list` returns `AudioDevice.id`. With `wasapi`, both channels use the same stable endpoint id (`IMMDevice::GetId`), and `DeviceEnumerator::get_device(id)` opens it directly. Using `cpal` for the mic and `wasapi` for loopback would mean two id schemes, plus a name-matching layer between them.
- **Same API underneath.** On Windows, `cpal` is a wrapper around WASAPI shared mode, so AUD-001 ("WASAPI shared mode") is met either way. One backend means one capture loop, one COM setup, one error mapping, and one set of real-time rules to review.
- **Licenses.** `wasapi` is MIT; `ringbuf`, `rubato` and `audioadapter-buffers` are MIT OR Apache-2.0. `cargo deny check` passes.

## Decision

Both channels use `wasapi` 0.27 in event-driven shared mode with `autoconvert`, asking for f32 at the endpoint's mix rate and channel count. Loopback is the same client opened on a render endpoint (`AUDCLNT_STREAMFLAGS_LOOPBACK`). Defaults: mic = `Role::Communications`, output = `Role::Console`. `cpal` is not a dependency.

The OS layer sits behind the `AudioBackend` trait (`crates/veilr-audio/src/backend.rs`, POR-001). The engine tests run against a fake backend.

## Real-time rules (AUD-004)

The spec calls it a "callback", but with `wasapi` it is a per-stream thread that waits on the device event, with a 20 ms timeout. In the loop body:

- **No allocation.** The byte buffer, the f32 buffer, the ring (2 s at the device format) and the silence block are all allocated before `start_stream`.
- **No locks.** `ringbuf` SPSC push. A full ring drops whole frames and adds to an atomic counter. The worker logs the counter.
- **No blocking.** The only wait is the device event.
- **No logging in our code.** `wasapi::read_from_device` has a `log::trace!` inside it. Its `log::max_level()` check rejects that call before any formatting, because the app filters at `info`.

## Gap-fill (SRS A.2)

`GapFiller` (`gapfill.rs`) counts the frames a stream produces. When no packet has arrived for 60 ms, it pushes silence up to the wall-clock position. Silence is only inserted while the device is idle, never between packets that are still flowing. So device-clock drift never cuts into speech, and any drift that has built up is corrected at the next quiet stretch. Unit test: a 60 s gap stays within 1 ms of the clock. Live test: idle loopback gave 2.01 s of audio in 2 s.

## Measured on this machine (Realtek, 48 kHz stereo endpoints)

`cargo test -p veilr-audio --test live_wasapi -- --ignored --nocapture --test-threads=1`:

- Devices list with one default per role.
- Mic: 93,120 of 96,000 expected samples in the first second (stream start-up included), 0 dropped.
- Loopback with nothing playing: 2.010 s of audio in 2 s of wall time.
- Engine end to end: mic 3.00 s and system 3.04 s of 16 kHz audio in 3 s. Level events arrive at 10 Hz.
