//! `veilr-dev stt`: run a cloud STT engine end to end on a WAV file (B3-10).
//!
//! The file is read into memory, converted to 16 kHz mono f32 (AUD-003), cut into
//! 100 ms frames and fed to the engine exactly as the audio pipeline would. Finals
//! print to stdout as `[start - end] channel: text`; partials and errors go to stderr.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context};
use clap::ValueEnum;
use veilr_contract::{AudioFrame, Channel, SttConfig, SttEngine, SttEngineId, SttEvent, SttInput};
use veilr_store::KeyringSecretsService;
use veilr_stt_cloud::{
    key_id, DeepgramEngine, GeminiTranscriber, KeySource, MemoryKeys, OpenAiTranscriber,
    UtteranceEngine,
};

/// Target sample rate.
const RATE: u32 = veilr_contract::STT_SAMPLE_RATE_HZ;
/// Frame length fed to the engine.
const FRAME_MS: u64 = 100;

/// Cloud engines, as typed on the command line.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum EngineArg {
    /// Deepgram live streaming.
    Deepgram,
    /// OpenAI transcription.
    Openai,
    /// Groq Whisper.
    Groq,
    /// Gemini audio input.
    Gemini,
}

impl From<EngineArg> for SttEngineId {
    fn from(e: EngineArg) -> Self {
        match e {
            EngineArg::Deepgram => SttEngineId::Deepgram,
            EngineArg::Openai => SttEngineId::OpenAi,
            EngineArg::Groq => SttEngineId::Groq,
            EngineArg::Gemini => SttEngineId::Gemini,
        }
    }
}

/// Speaker side, as typed on the command line.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ChannelArg {
    /// Microphone.
    You,
    /// System audio.
    Them,
}

/// Arguments of `veilr-dev stt`.
#[derive(Debug, clap::Args)]
pub struct SttArgs {
    /// Engine to run.
    #[arg(long, value_enum)]
    pub engine: EngineArg,
    /// WAV file (any rate and channel count; converted to 16 kHz mono).
    #[arg(long, value_name = "FILE")]
    pub wav: PathBuf,
    /// Language code, or `auto` (STT-010).
    #[arg(long, default_value = "en")]
    pub language: String,
    /// Model id [default: the engine's default].
    #[arg(long)]
    pub model: Option<String>,
    /// Channel label for the output.
    #[arg(long, value_enum, default_value = "them")]
    pub channel: ChannelArg,
    /// Send an utterance marker every N ms, like the VAD would (0 = only at the end;
    /// utterance engines still cut at 15 s).
    #[arg(long, default_value_t = 0, value_name = "MS")]
    pub utterance_ms: u64,
    /// Feed audio at real-time speed instead of as fast as possible.
    #[arg(long)]
    pub realtime: bool,
    /// Endpoint override (tests, gateways): REST base URL, or the WebSocket URL for
    /// Deepgram.
    #[arg(long, value_name = "URL")]
    pub base_url: Option<String>,
    /// Credential Manager account holding the key [default: deepgram, openai,
    /// openai_compat:groq or gemini].
    #[arg(long, value_name = "ID")]
    pub key_id: Option<String>,
}

/// Reads a WAV file into 16 kHz mono f32.
pub fn read_wav_16k_mono(path: &Path) -> anyhow::Result<Vec<f32>> {
    let mut r = hound::WavReader::open(path)
        .with_context(|| format!("couldn't read {} as a WAV file", path.display()))?;
    let spec = r.spec();
    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample.clamp(1, 32) - 1)) as f32;
            r.samples::<i32>()
                .map(|s| s.map(|v| v as f32 * scale))
                .collect::<Result<_, _>>()?
        }
    };
    let ch = usize::from(spec.channels.max(1));
    let mono: Vec<f32> = interleaved
        .chunks(ch)
        .map(|c| c.iter().sum::<f32>() / c.len() as f32)
        .collect();
    Ok(resample_linear(&mono, spec.sample_rate, RATE))
}

/// Linear-interpolation resampler; good enough for a dev tool (the app uses rubato).
pub fn resample_linear(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() || from == 0 {
        return input.to_vec();
    }
    let ratio = f64::from(from) / f64::from(to);
    let n = (input.len() as f64 / ratio).floor() as usize;
    (0..n)
        .map(|i| {
            let pos = i as f64 * ratio;
            let j = pos.floor() as usize;
            let frac = (pos - j as f64) as f32;
            let a = input[j.min(input.len() - 1)];
            let b = input[(j + 1).min(input.len() - 1)];
            a + (b - a) * frac
        })
        .collect()
}

fn build_engine(args: &SttArgs, keys: Arc<dyn KeySource>) -> anyhow::Result<Arc<dyn SttEngine>> {
    let http = veilr_llm::build_client(&veilr_llm::HttpOptions::from_env())?;
    let base = args.base_url.as_deref();
    let err = |e: veilr_stt_cloud::SttError| anyhow!("{e}");
    Ok(match args.engine {
        EngineArg::Deepgram => Arc::new(match base {
            Some(u) => DeepgramEngine::with_url(keys, u).map_err(err)?,
            None => DeepgramEngine::new(keys).map_err(err)?,
        }),
        EngineArg::Openai | EngineArg::Groq => {
            let t = if matches!(args.engine, EngineArg::Openai) {
                OpenAiTranscriber::openai(keys, http)
            } else {
                OpenAiTranscriber::groq(keys, http)
            };
            let t = match base {
                Some(u) => t.with_base_url(u).map_err(err)?,
                None => t,
            };
            Arc::new(UtteranceEngine::new(t))
        }
        EngineArg::Gemini => {
            let t = GeminiTranscriber::new(keys, http);
            let t = match base {
                Some(u) => t.with_base_url(u).map_err(err)?,
                None => t,
            };
            Arc::new(UtteranceEngine::new(t))
        }
    })
}

/// `mm:ss.mmm`.
fn clock(ms: u64) -> String {
    format!(
        "{:02}:{:02}.{:03}",
        ms / 60_000,
        (ms / 1000) % 60,
        ms % 1000
    )
}

/// Runs the command.
pub async fn run(args: &SttArgs, keyring_service: &str) -> anyhow::Result<()> {
    let samples = read_wav_16k_mono(&args.wav)?;
    if samples.is_empty() {
        bail!("{} has no audio", args.wav.display());
    }
    let engine_id: SttEngineId = args.engine.into();
    let engine_account = key_id(engine_id).ok_or_else(|| anyhow!("not a cloud engine"))?;
    let account = args.key_id.as_deref().unwrap_or(engine_account);
    let secrets = KeyringSecretsService::with_service(keyring_service);
    let key = secrets
        .read_key(account)
        .context("couldn't read the key from Credential Manager")?
        .ok_or_else(|| {
            anyhow!("No key stored for {account}. Store it with `veilr-dev key set {account}`.")
        })?;
    // The engine looks the key up under its own account name.
    let keys: Arc<dyn KeySource> = Arc::new(MemoryKeys::new().with(engine_account, &key));
    drop(key);
    let engine = build_engine(args, keys)?;

    let channel = match args.channel {
        ChannelArg::You => Channel::You,
        ChannelArg::Them => Channel::Them,
    };
    let label = match channel {
        Channel::You => "you",
        Channel::Them => "them",
    };
    let cfg = SttConfig {
        language: args.language.clone(),
        model: args.model.clone(),
        threads: None,
        vocabulary: Vec::new(),
    };
    let mut stream = engine
        .start(channel, cfg)
        .await
        .map_err(|e| anyhow!("{}", e.message))?;

    let audio_tx = stream.audio_tx;
    let realtime = args.realtime;
    let utterance_ms = args.utterance_ms;
    let total_ms = samples.len() as u64 * 1000 / u64::from(RATE);
    let feeder = tokio::spawn(async move {
        let per_frame = (u64::from(RATE) * FRAME_MS / 1000) as usize;
        let mut since_marker = 0u64;
        for (i, chunk) in samples.chunks(per_frame).enumerate() {
            let t_ms = i as u64 * FRAME_MS;
            let frame = SttInput::Frame(AudioFrame {
                samples: chunk.to_vec(),
                t_ms,
            });
            if audio_tx.send(frame).await.is_err() {
                return;
            }
            since_marker += FRAME_MS;
            if utterance_ms > 0 && since_marker >= utterance_ms {
                since_marker = 0;
                let end = SttInput::UtteranceEnd {
                    t_end_ms: t_ms + FRAME_MS,
                };
                if audio_tx.send(end).await.is_err() {
                    return;
                }
            }
            if realtime {
                tokio::time::sleep(Duration::from_millis(FRAME_MS)).await;
            } else {
                tokio::task::yield_now().await;
            }
        }
        let _ = audio_tx
            .send(SttInput::UtteranceEnd { t_end_ms: total_ms })
            .await;
        // Dropping the sender ends the stream; the engine flushes and closes events.
    });

    let mut finals = 0usize;
    let mut errors = Vec::new();
    while let Some(ev) = stream.events_rx.recv().await {
        match ev {
            SttEvent::Partial {
                text, t_start_ms, ..
            } => eprintln!("  ... [{}] {text}", clock(t_start_ms)),
            SttEvent::Final {
                text,
                t_start_ms,
                t_end_ms,
                ..
            } => {
                finals += 1;
                println!(
                    "[{} - {}] {label}: {text}",
                    clock(t_start_ms),
                    clock(t_end_ms)
                );
            }
            SttEvent::Error(e) => {
                eprintln!("error: {}", e.message);
                errors.push(e.message);
            }
        }
    }
    feeder.abort();
    if finals == 0 {
        match errors.last() {
            Some(e) => bail!("no transcript: {e}"),
            None => eprintln!("(no speech recognised)"),
        }
    }
    eprintln!("[{finals} segment(s), {} of audio]", clock(total_ms));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_and_clock() {
        let x: Vec<f32> = (0..48).map(|i| i as f32).collect();
        let y = resample_linear(&x, 48_000, 16_000);
        assert_eq!(y.len(), 16);
        assert_eq!(y[1], 3.0);
        assert_eq!(resample_linear(&x, 16_000, 16_000).len(), 48);
        assert_eq!(clock(61_234), "01:01.234");
    }
}
