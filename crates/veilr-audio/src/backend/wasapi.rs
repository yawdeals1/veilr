//! WASAPI shared-mode capture (AUD-001, AUD-002, AUD-004, SRS A.2).
//!
//! Each stream runs on its own thread with its own COM apartment. The thread opens the
//! endpoint, reports the format and hands back the worker end of the ring, then loops:
//! wait for the device event (20 ms timeout), copy every packet into a pre-allocated
//! buffer, convert bytes to f32 in place and push into the lock-free ring. When the
//! device delivers nothing (loopback while nothing plays), [`GapFiller`] pushes silence
//! so the timeline stays on the wall clock.
//!
//! Real-time rules for the loop body (AUD-004): every buffer is allocated before the
//! stream starts, the ring is lock-free, nothing blocks except the device wait, and our
//! code never logs there. The only log calls are `trace!` inside `wasapi` itself, which
//! the `log` max-level check rejects (the app filters at `info`) without formatting.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Instant;

use ::wasapi::{
    deinitialize, initialize_mta, AudioCaptureClient, AudioClient, DeviceEnumerator, Direction,
    Handle, Role, SampleType, StreamMode, WasapiError, WaveFormat,
};
use veilr_contract::{AudioDevice, AudioDevices};

use super::{AudioBackend, CaptureError, CaptureHandle, Endpoint, OpenedStream, StreamFormat};
use crate::gapfill::GapFiller;
use crate::ring::{ring, RingReader, RingWriter};

/// Device buffer requested from WASAPI: 100 ms, in 100 ns units.
const BUFFER_HNS: i64 = 1_000_000;
/// Longest wait for a device event before checking for gaps and the stop flag.
const WAIT_MS: u32 = 20;

/// WASAPI implementation of [`AudioBackend`].
pub struct WasapiBackend;

impl AudioBackend for WasapiBackend {
    fn list_devices(&self) -> Result<AudioDevices, CaptureError> {
        // Own thread so COM can be initialised as MTA whatever the caller's apartment is.
        thread::Builder::new()
            .name("veilr-audio-list".into())
            .spawn(|| {
                let _com = Com::init();
                list_devices()
            })
            .map_err(|e| CaptureError::Os(e.to_string()))?
            .join()
            .map_err(|_| CaptureError::Os("device listing thread panicked".into()))?
    }

    fn open(
        &self,
        endpoint: Endpoint,
        device_id: Option<&str>,
    ) -> Result<OpenedStream, CaptureError> {
        let stop = Arc::new(AtomicBool::new(false));
        let alive = Arc::new(AtomicBool::new(true));
        type Setup = Result<(StreamFormat, Option<String>, RingReader), CaptureError>;
        let (tx, rx) = mpsc::sync_channel::<Setup>(1);
        let id = device_id.map(str::to_owned);
        let (t_stop, t_alive) = (stop.clone(), alive.clone());
        let name = match endpoint {
            Endpoint::Mic => "veilr-capture-mic",
            Endpoint::Loopback => "veilr-capture-loopback",
        };
        let thread = thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let _com = Com::init();
                let stream = match Stream::open(endpoint, id.as_deref()) {
                    Ok(s) => s,
                    Err(e) => {
                        t_alive.store(false, Ordering::Release);
                        let _ = tx.send(Err(e));
                        return;
                    }
                };
                let (writer, reader) = ring(stream.format.sample_rate, stream.format.channels);
                if tx
                    .send(Ok((stream.format, stream.device_id.clone(), reader)))
                    .is_err()
                {
                    t_alive.store(false, Ordering::Release);
                    return;
                }
                drop(tx);
                if let Err(e) = stream.run(writer, &t_stop) {
                    tracing::warn!(?endpoint, error = %e, "audio capture stream ended");
                }
                t_alive.store(false, Ordering::Release);
            })
            .map_err(|e| CaptureError::Os(e.to_string()))?;
        let handle = CaptureHandle::new(stop, alive, thread);
        match rx.recv() {
            Ok(Ok((format, device_id, reader))) => Ok(OpenedStream {
                device_id,
                format,
                reader,
                handle,
            }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(CaptureError::Os(
                "capture thread exited during setup".into(),
            )),
        }
    }

    fn default_device_id(&self, endpoint: Endpoint) -> Option<String> {
        // Called from the engine's supervisor thread every 500 ms: no thread per call.
        let _com = Com::init();
        let dir = direction(endpoint);
        DeviceEnumerator::new()
            .and_then(|en| en.get_default_device_for_role(dir, default_role(dir)))
            .and_then(|d| d.get_id())
            .ok()
    }
}

/// Per-thread COM initialisation (MTA), undone on drop when it succeeded.
struct Com {
    owned: bool,
}

impl Com {
    fn init() -> Self {
        // S_OK and S_FALSE (already initialised) both need a matching uninitialise.
        // RPC_E_CHANGED_MODE (the thread is already STA) leaves COM usable and must not be
        // balanced. Any other failure surfaces on first use.
        Com {
            owned: initialize_mta().is_ok(),
        }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.owned {
            deinitialize();
        }
    }
}

fn direction(endpoint: Endpoint) -> Direction {
    match endpoint {
        Endpoint::Mic => Direction::Capture,
        Endpoint::Loopback => Direction::Render,
    }
}

fn os(e: WasapiError) -> CaptureError {
    CaptureError::Os(e.to_string())
}

fn default_role(dir: Direction) -> Role {
    match dir {
        // AUD-001: the default communications device, the one calls use.
        Direction::Capture => Role::Communications,
        // AUD-002: the default output device.
        Direction::Render => Role::Console,
    }
}

fn list_devices() -> Result<AudioDevices, CaptureError> {
    let en = DeviceEnumerator::new().map_err(os)?;
    let list = |dir: Direction| -> Result<Vec<AudioDevice>, CaptureError> {
        let default_id = en
            .get_default_device_for_role(dir, default_role(dir))
            .and_then(|d| d.get_id())
            .ok();
        let collection = en.get_device_collection(dir).map_err(os)?;
        let count = collection.get_nbr_devices().map_err(os)?;
        let mut out = Vec::with_capacity(count as usize);
        for i in 0..count {
            let Ok(dev) = collection.get_device_at_index(i) else {
                continue;
            };
            let Ok(id) = dev.get_id() else { continue };
            let name = dev.get_friendlyname().unwrap_or_else(|_| id.clone());
            out.push(AudioDevice {
                is_default: default_id.as_deref() == Some(id.as_str()),
                id,
                name,
            });
        }
        Ok(out)
    };
    Ok(AudioDevices {
        inputs: list(Direction::Capture)?,
        outputs: list(Direction::Render)?,
    })
}

/// An initialised, not yet started, shared-mode capture client.
struct Stream {
    client: AudioClient,
    capture: AudioCaptureClient,
    event: Handle,
    format: StreamFormat,
    buffer_frames: usize,
    /// Endpoint id of the opened device.
    device_id: Option<String>,
}

impl Stream {
    fn open(endpoint: Endpoint, device_id: Option<&str>) -> Result<Self, CaptureError> {
        let en = DeviceEnumerator::new().map_err(os)?;
        let dir = direction(endpoint);
        let device = match device_id {
            Some(id) => en
                .get_device(id)
                .map_err(|_| CaptureError::DeviceNotFound)?,
            None => en
                .get_default_device_for_role(dir, default_role(dir))
                .map_err(|_| CaptureError::NoDevice)?,
        };
        if device.get_direction() != dir {
            return Err(CaptureError::DeviceNotFound);
        }
        let opened_id = device.get_id().ok();
        let mut client = device.get_iaudioclient().map_err(os)?;
        let mix = client.get_mixformat().map_err(os)?;
        let sample_rate = mix.get_samplespersec();
        let channels = mix.get_nchannels();
        // Same rate and layout as the engine mix, as f32; autoconvert covers int mixes.
        let wanted = WaveFormat::new(
            32,
            32,
            SampleType::Float,
            sample_rate as usize,
            channels as usize,
            None,
        );
        let mode = StreamMode::EventsShared {
            autoconvert: true,
            buffer_duration_hns: BUFFER_HNS,
        };
        // Direction::Capture on a render device turns on AUDCLNT_STREAMFLAGS_LOOPBACK.
        client
            .initialize_client(&wanted, Direction::Capture, mode, None)
            .map_err(os)?;
        let event = client.set_get_eventhandle().map_err(os)?;
        let buffer_frames = client.get_buffer_size().map_err(os)? as usize;
        let capture = client.get_audiocaptureclient().map_err(os)?;
        Ok(Self {
            client,
            capture,
            event,
            format: StreamFormat {
                sample_rate,
                channels,
            },
            buffer_frames,
            device_id: opened_id,
        })
    }

    /// The capture loop. Returns when `stop` is set or the device fails.
    fn run(self, mut writer: RingWriter, stop: &AtomicBool) -> Result<(), WasapiError> {
        let ch = self.format.channels as usize;
        // Everything the loop touches is allocated here, before the stream starts.
        let mut bytes = vec![0u8; self.buffer_frames * ch * 4];
        let mut samples = vec![0f32; self.buffer_frames * ch];
        let mut gap = GapFiller::new(self.format.sample_rate);

        self.client.start_stream()?;
        let start = Instant::now();
        let result = (|| {
            while !stop.load(Ordering::Acquire) {
                // A timeout just means no packet yet (normal for idle loopback).
                let _ = self.event.wait_for_event(WAIT_MS);
                while let Some(n) = self.capture.get_next_packet_size()? {
                    if n == 0 {
                        break;
                    }
                    let (frames, _info) = self.capture.read_from_device(&mut bytes)?;
                    let len = frames as usize * ch;
                    for (dst, src) in samples[..len].iter_mut().zip(bytes.chunks_exact(4)) {
                        *dst = f32::from_le_bytes([src[0], src[1], src[2], src[3]]);
                    }
                    writer.push(&samples[..len]);
                    gap.on_packet(u64::from(frames), start.elapsed());
                }
                let fill = gap.fill(start.elapsed());
                if fill > 0 {
                    writer.push_silence(fill as usize * ch);
                }
            }
            Ok(())
        })();
        let _ = self.client.stop_stream();
        result
    }
}
