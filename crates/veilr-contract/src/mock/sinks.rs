//! Sink mocks.

use std::sync::{Arc, Mutex};

use tokio::sync::Notify;

use crate::{CoreEvent, EventSink, ResponseEvent, ResponseSink, TranscriptEvent, TranscriptSink};

/// Drops every event.
#[derive(Debug, Default, Clone, Copy)]
pub struct NullEventSink;

impl EventSink for NullEventSink {
    fn emit(&self, _ev: CoreEvent) {}
}

/// Keeps every event, for tests.
#[derive(Debug, Default)]
pub struct RecordingEventSink {
    events: Mutex<Vec<CoreEvent>>,
}

impl RecordingEventSink {
    /// A new, empty sink.
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Everything emitted so far.
    pub fn events(&self) -> Vec<CoreEvent> {
        self.events.lock().map(|e| e.clone()).unwrap_or_default()
    }
}

impl EventSink for RecordingEventSink {
    fn emit(&self, ev: CoreEvent) {
        if let Ok(mut e) = self.events.lock() {
            e.push(ev);
        }
    }
}

/// Keeps every transcript event, for tests.
#[derive(Debug, Default)]
pub struct RecordingTranscriptSink {
    events: Mutex<Vec<TranscriptEvent>>,
}

impl RecordingTranscriptSink {
    /// A new, empty sink.
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Everything pushed so far.
    pub fn events(&self) -> Vec<TranscriptEvent> {
        self.events.lock().map(|e| e.clone()).unwrap_or_default()
    }
}

impl TranscriptSink for RecordingTranscriptSink {
    fn push(&self, ev: TranscriptEvent) {
        if let Ok(mut e) = self.events.lock() {
            e.push(ev);
        }
    }
}

/// Collects response events and lets a test wait for the terminal one.
#[derive(Debug, Default)]
pub struct CollectingResponseSink {
    events: Mutex<Vec<ResponseEvent>>,
    done: Notify,
}

impl CollectingResponseSink {
    /// A new, empty sink.
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Everything received so far.
    pub fn events(&self) -> Vec<ResponseEvent> {
        self.events.lock().map(|e| e.clone()).unwrap_or_default()
    }

    /// Wait until a terminal event (`Done`, `Cancelled`, `Error`) arrives.
    pub async fn wait_terminal(&self) -> Vec<ResponseEvent> {
        loop {
            let notified = self.done.notified();
            let events = self.events();
            if events.last().is_some_and(ResponseEvent::is_terminal) {
                return events;
            }
            notified.await;
        }
    }
}

impl ResponseSink for CollectingResponseSink {
    fn send(&self, ev: ResponseEvent) {
        let terminal = ev.is_terminal();
        if let Ok(mut e) = self.events.lock() {
            e.push(ev);
        }
        if terminal {
            self.done.notify_waiters();
        }
    }
}
