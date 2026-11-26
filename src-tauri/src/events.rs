//! [`EventSink`] over Tauri's event system: every [`CoreEvent`] goes to every webview
//! under its SRS §5.2.2 name.

use tauri::{AppHandle, Emitter};
use veilr_contract::{CoreEvent, EventSink};

/// Emits core events to the UI with `app.emit`.
pub struct TauriEventSink {
    app: AppHandle,
}

impl TauriEventSink {
    /// A sink emitting through `app`.
    pub fn new(app: AppHandle) -> Self {
        Self { app }
    }
}

impl EventSink for TauriEventSink {
    fn emit(&self, ev: CoreEvent) {
        if let Err(e) = self.app.emit(ev.name(), ev.payload()) {
            tracing::warn!(event = ev.name(), error = %e, "failed to emit event");
        }
    }
}
