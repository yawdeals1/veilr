//! The `SttEngine` registry, keyed by `SttEngineId` (A3-05).
//!
//! Track A registers the local whisper engine. Until the join (J), the cloud ids map to
//! the contract's `MockSttEngine`; at J Track B's real engines replace those entries.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use veilr_contract::mock::MockSttEngine;
use veilr_contract::{SttEngine, SttEngineId};

/// Every engine the pipeline can start.
#[derive(Default, Clone)]
pub struct SttRegistry {
    engines: HashMap<SttEngineId, Arc<dyn SttEngine>>,
}

impl SttRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `engine` under its own id, replacing any engine already there.
    pub fn register(&mut self, engine: Arc<dyn SttEngine>) {
        self.engines.insert(engine.id(), engine);
    }

    /// Adds the contract's scripted mock for every cloud engine id (pre-join).
    pub fn register_cloud_mocks(&mut self) {
        for id in [
            SttEngineId::Deepgram,
            SttEngineId::OpenAi,
            SttEngineId::Groq,
            SttEngineId::Gemini,
        ] {
            self.register(Arc::new(MockSttEngine::new(id, Duration::from_secs(4))));
        }
    }

    /// The engine for `id`.
    pub fn get(&self, id: SttEngineId) -> Option<Arc<dyn SttEngine>> {
        self.engines.get(&id).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_ids_resolve_to_their_mock() {
        let mut r = SttRegistry::new();
        assert!(r.get(SttEngineId::Deepgram).is_none());
        r.register_cloud_mocks();
        for id in [
            SttEngineId::Deepgram,
            SttEngineId::OpenAi,
            SttEngineId::Groq,
            SttEngineId::Gemini,
        ] {
            assert_eq!(r.get(id).map(|e| e.id()), Some(id));
        }
        assert!(r.get(SttEngineId::WhisperLocal).is_none());
    }
}
