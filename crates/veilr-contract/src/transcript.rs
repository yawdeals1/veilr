//! Transcript segments (SRS §4.5, §4.6).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{SegmentId, SessionId, SttEngineId};

/// Which side of the conversation a piece of audio or text came from.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Channel {
    /// The user's microphone.
    You,
    /// System audio (the other people on the call).
    Them,
}

/// A finalised piece of transcript (STT-007).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Segment {
    /// Unique id of this segment.
    pub id: SegmentId,
    /// Session the segment belongs to.
    pub session_id: SessionId,
    /// Speaker side.
    pub channel: Channel,
    /// Start, in ms since the session started.
    #[ts(type = "number")]
    pub t_start_ms: u64,
    /// End, in ms since the session started.
    #[ts(type = "number")]
    pub t_end_ms: u64,
    /// Final text.
    pub text: String,
    /// Engine that produced the text.
    pub engine: SttEngineId,
    /// True when this "You" segment is probably an echo of "Them" (STT-011).
    pub is_echo: bool,
}

/// What the audio pipeline pushes into a [`crate::TranscriptSink`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum TranscriptEvent {
    /// Interim text that will be replaced by a final segment (STT-008).
    #[serde(rename_all = "camelCase")]
    Partial {
        /// Speaker side.
        channel: Channel,
        /// Interim text so far.
        text: String,
        /// Start, in ms since the session started.
        #[ts(type = "number")]
        t_start_ms: u64,
    },
    /// A finalised segment.
    Final(Segment),
}
