//! Speech-to-text engine types (SRS §4.5.1).

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use ts_rs::TS;

use crate::{Channel, SttInput, UserError};

/// Every STT engine Veilr knows about.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SttEngineId {
    /// Local whisper.cpp via `whisper-rs` (Track A).
    #[default]
    WhisperLocal,
    /// Deepgram live streaming (Track B).
    Deepgram,
    /// OpenAI transcription (Track B).
    #[serde(rename = "openai")]
    OpenAi,
    /// Groq Whisper endpoint (Track B).
    Groq,
    /// Gemini audio input (Track B).
    Gemini,
}

/// Per-stream engine configuration.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SttConfig {
    /// BCP-47-ish language code, for example `"en"` (STT-010).
    pub language: String,
    /// Engine-specific model id (whisper model id, cloud model name).
    pub model: Option<String>,
    /// CPU threads for local inference; `None` = physical cores minus one.
    pub threads: Option<u16>,
    /// Words to recognise (names, jargon), from [`crate::SttSettings::vocabulary`].
    /// Engines pass them as hints; they don't guarantee the spelling.
    #[serde(default)]
    pub vocabulary: Vec<String>,
}

/// Output of an STT stream.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum SttEvent {
    /// Interim text.
    #[serde(rename_all = "camelCase")]
    Partial {
        /// Speaker side.
        channel: Channel,
        /// Interim text.
        text: String,
        /// Start, in ms since the session started.
        #[ts(type = "number")]
        t_start_ms: u64,
    },
    /// Final text for one utterance.
    #[serde(rename_all = "camelCase")]
    Final {
        /// Speaker side.
        channel: Channel,
        /// Final text.
        text: String,
        /// Start, in ms since the session started.
        #[ts(type = "number")]
        t_start_ms: u64,
        /// End, in ms since the session started.
        #[ts(type = "number")]
        t_end_ms: u64,
    },
    /// The engine failed; the pipeline decides whether to retry (STT-009).
    Error(UserError),
}

/// A running STT session for one channel. Drop `audio_tx` to end the stream; the engine
/// then flushes remaining text and closes `events_rx`.
#[derive(Debug)]
pub struct SttStream {
    /// Send audio and utterance markers here.
    pub audio_tx: mpsc::Sender<SttInput>,
    /// Receive partial/final text and errors here.
    pub events_rx: mpsc::Receiver<SttEvent>,
}
