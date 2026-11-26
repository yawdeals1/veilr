//! Audio frames handed from the capture pipeline to STT engines.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Sample rate of every [`AudioFrame`] (AUD-003).
pub const STT_SAMPLE_RATE_HZ: u32 = 16_000;

/// A block of 16 kHz mono f32 audio for one channel.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AudioFrame {
    /// Samples at [`STT_SAMPLE_RATE_HZ`], mono, range -1.0..=1.0.
    pub samples: Vec<f32>,
    /// Time of the first sample, in ms since the session started.
    #[ts(type = "number")]
    pub t_ms: u64,
}

/// Input to an STT stream. Carries VAD utterance boundaries so utterance-based cloud
/// engines know where to cut (plan.md §2, "STT input carries utterance markers").
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum SttInput {
    /// More audio.
    Frame(AudioFrame),
    /// VAD decided the current utterance ended.
    #[serde(rename_all = "camelCase")]
    UtteranceEnd {
        /// End of the utterance, in ms since the session started.
        #[ts(type = "number")]
        t_end_ms: u64,
    },
}
