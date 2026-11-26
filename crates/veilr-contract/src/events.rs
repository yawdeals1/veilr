//! Core-to-UI events (SRS §5.2.2).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{
    AudioLevels, DownloadProgress, GoUsageEvent, HotkeyActionEvent, ListeningState,
    NotesReadyEvent, OverlayState, SessionSummary, SttStatusEvent, TranscriptSegmentEvent,
    UserError,
};

/// Event names, exactly as emitted to the webview.
pub mod names {
    /// [`super::CoreEvent::TranscriptSegment`].
    pub const TRANSCRIPT_SEGMENT: &str = "transcript://segment";
    /// [`super::CoreEvent::AudioLevels`].
    pub const AUDIO_LEVELS: &str = "audio://levels";
    /// [`super::CoreEvent::Listening`].
    pub const STATE_LISTENING: &str = "state://listening";
    /// [`super::CoreEvent::Session`].
    pub const STATE_SESSION: &str = "state://session";
    /// [`super::CoreEvent::Overlay`].
    pub const STATE_OVERLAY: &str = "state://overlay";
    /// [`super::CoreEvent::Hotkey`].
    pub const HOTKEY_ACTION: &str = "hotkey://action";
    /// [`super::CoreEvent::SttStatus`].
    pub const STT_STATUS: &str = "stt://status";
    /// [`super::CoreEvent::ModelDownload`].
    pub const MODEL_DOWNLOAD: &str = "model://download";
    /// [`super::CoreEvent::NotesReady`].
    pub const NOTES_READY: &str = "notes://ready";
    /// [`super::CoreEvent::GoUsage`].
    pub const OPENCODE_GO_USAGE: &str = "opencode_go://usage";
    /// [`super::CoreEvent::UserError`].
    pub const ERROR_USER: &str = "error://user";

    /// Every event name.
    pub const ALL: [&str; 11] = [
        TRANSCRIPT_SEGMENT,
        AUDIO_LEVELS,
        STATE_LISTENING,
        STATE_SESSION,
        STATE_OVERLAY,
        HOTKEY_ACTION,
        STT_STATUS,
        MODEL_DOWNLOAD,
        NOTES_READY,
        OPENCODE_GO_USAGE,
        ERROR_USER,
    ];
}

/// Every event the Core sends to the UI. Track A's `EventSink` emits
/// [`CoreEvent::payload`] under [`CoreEvent::name`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[serde(tag = "event", content = "payload", rename_all = "snake_case")]
#[ts(export)]
pub enum CoreEvent {
    /// `transcript://segment`
    TranscriptSegment(TranscriptSegmentEvent),
    /// `audio://levels`
    AudioLevels(AudioLevels),
    /// `state://listening`
    Listening(ListeningState),
    /// `state://session` (`None` = no active session)
    Session(Option<SessionSummary>),
    /// `state://overlay`
    Overlay(OverlayState),
    /// `hotkey://action`
    Hotkey(HotkeyActionEvent),
    /// `stt://status`
    SttStatus(SttStatusEvent),
    /// `model://download`
    ModelDownload(DownloadProgress),
    /// `notes://ready`
    NotesReady(NotesReadyEvent),
    /// `opencode_go://usage`
    GoUsage(GoUsageEvent),
    /// `error://user`
    UserError(UserError),
}

impl CoreEvent {
    /// The event name to emit under.
    pub fn name(&self) -> &'static str {
        use names::*;
        match self {
            CoreEvent::TranscriptSegment(_) => TRANSCRIPT_SEGMENT,
            CoreEvent::AudioLevels(_) => AUDIO_LEVELS,
            CoreEvent::Listening(_) => STATE_LISTENING,
            CoreEvent::Session(_) => STATE_SESSION,
            CoreEvent::Overlay(_) => STATE_OVERLAY,
            CoreEvent::Hotkey(_) => HOTKEY_ACTION,
            CoreEvent::SttStatus(_) => STT_STATUS,
            CoreEvent::ModelDownload(_) => MODEL_DOWNLOAD,
            CoreEvent::NotesReady(_) => NOTES_READY,
            CoreEvent::GoUsage(_) => OPENCODE_GO_USAGE,
            CoreEvent::UserError(_) => ERROR_USER,
        }
    }

    /// The payload as JSON, ready for `app.emit`.
    pub fn payload(&self) -> serde_json::Value {
        let r = match self {
            CoreEvent::TranscriptSegment(p) => serde_json::to_value(p),
            CoreEvent::AudioLevels(p) => serde_json::to_value(p),
            CoreEvent::Listening(p) => serde_json::to_value(p),
            CoreEvent::Session(p) => serde_json::to_value(p),
            CoreEvent::Overlay(p) => serde_json::to_value(p),
            CoreEvent::Hotkey(p) => serde_json::to_value(p),
            CoreEvent::SttStatus(p) => serde_json::to_value(p),
            CoreEvent::ModelDownload(p) => serde_json::to_value(p),
            CoreEvent::NotesReady(p) => serde_json::to_value(p),
            CoreEvent::GoUsage(p) => serde_json::to_value(p),
            CoreEvent::UserError(p) => serde_json::to_value(p),
        };
        // Payloads are plain data with string keys; serialisation can't fail.
        r.unwrap_or(serde_json::Value::Null)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HotkeyAction, Tier};

    #[test]
    fn names_and_payloads() {
        let ev = CoreEvent::Hotkey(HotkeyActionEvent {
            action: HotkeyAction::ToggleClickThrough,
        });
        assert_eq!(ev.name(), "hotkey://action");
        assert_eq!(
            ev.payload(),
            serde_json::json!({ "action": "toggle_click_through" })
        );

        let ev = CoreEvent::Overlay(OverlayState {
            tier: Tier::Smart,
            ..Default::default()
        });
        assert_eq!(ev.payload()["tier"], "smart");
        assert_eq!(ev.payload()["clickThrough"], false);
    }

    /// `src/lib/ipc.ts` must listen under exactly these names.
    #[test]
    fn ipc_ts_knows_every_event_name() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../src/lib/ipc.ts");
        let src = std::fs::read_to_string(path).unwrap();
        for name in names::ALL {
            assert!(
                src.contains(&format!("\"{name}\"")),
                "src/lib/ipc.ts is missing event {name}"
            );
        }
    }
}
