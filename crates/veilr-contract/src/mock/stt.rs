//! `MockSttEngine`: emits scripted partial/final segments while audio flows.

use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::mpsc;

use crate::{Channel, SttConfig, SttEngine, SttEngineId, SttEvent, SttInput, SttStream, UserError};

const YOU: &[&str] = &[
    "Thanks for having me today.",
    "I worked on the data pipeline for two years.",
    "Could you say more about the team structure?",
];
const THEM: &[&str] = &[
    "Welcome, let's get started.",
    "Can you walk me through a project you're proud of?",
    "How would you handle a production outage?",
];

/// Scripted [`SttEngine`]. It drains the audio it's given and, every `interval`, emits a
/// partial followed by a final line from a fixed script for the channel.
#[derive(Debug, Clone)]
pub struct MockSttEngine {
    id: SttEngineId,
    interval: Duration,
}

impl MockSttEngine {
    /// A mock registered under `id` (Track A registers it for cloud engine ids).
    pub fn new(id: SttEngineId, interval: Duration) -> Self {
        Self { id, interval }
    }
}

impl Default for MockSttEngine {
    fn default() -> Self {
        Self::new(SttEngineId::Deepgram, Duration::from_secs(4))
    }
}

#[async_trait]
impl SttEngine for MockSttEngine {
    fn id(&self) -> SttEngineId {
        self.id
    }

    async fn start(&self, channel: Channel, _cfg: SttConfig) -> Result<SttStream, UserError> {
        let (audio_tx, mut audio_rx) = mpsc::channel::<SttInput>(64);
        let (events_tx, events_rx) = mpsc::channel::<SttEvent>(64);
        let interval = self.interval;
        let script = match channel {
            Channel::You => YOU,
            Channel::Them => THEM,
        };

        tokio::spawn(async move {
            let mut tick = tokio::time::interval(interval);
            tick.tick().await; // first tick is immediate
            let mut i = 0usize;
            let mut t_ms = 0u64;
            loop {
                tokio::select! {
                    input = audio_rx.recv() => match input {
                        Some(SttInput::Frame(f)) => t_ms = f.t_ms,
                        Some(SttInput::UtteranceEnd { t_end_ms }) => t_ms = t_end_ms,
                        None => break, // stream ended
                    },
                    _ = tick.tick() => {
                        let text = script[i % script.len()];
                        let half: String = text.split(' ').take(3).collect::<Vec<_>>().join(" ");
                        let start = t_ms.saturating_sub(2000);
                        if events_tx.send(SttEvent::Partial { channel, text: half, t_start_ms: start }).await.is_err() {
                            break;
                        }
                        if events_tx
                            .send(SttEvent::Final { channel, text: text.into(), t_start_ms: start, t_end_ms: t_ms.max(start + 1) })
                            .await
                            .is_err()
                        {
                            break;
                        }
                        i += 1;
                    }
                }
            }
        });

        Ok(SttStream {
            audio_tx,
            events_rx,
        })
    }
}
