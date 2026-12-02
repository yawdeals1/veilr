//! Speech-to-text wiring (A3): the whisper model manager, the engine registry and the
//! audio-to-transcript pipeline.
//!
//! - [`ModelManager`] stores models in `<app data>\models` (`%APPDATA%\com.veilr.app\models`,
//!   SRS §6 storage table) and backs the `stt_model_*` commands.
//! - [`SttRegistry`] maps each `SttEngineId` to an engine: local whisper and Track B's
//!   cloud engines (the contract's `MockSttEngine` for cloud ids when running on mocks).
//! - [`Pipeline`] is the audio engine's `FrameSink`; `audio.rs` starts and stops it with
//!   the session.

pub mod pipeline;
pub mod registry;

use std::path::PathBuf;
use std::sync::Arc;

use tauri::{AppHandle, Manager};
use veilr_contract::{EventSink, SttEngine, TranscriptSink};
use veilr_stt_local::ModelManager;

pub use pipeline::{Pipeline, SessionStt};
pub use registry::SttRegistry;

/// Shared model manager (managed Tauri state).
pub type Models = Arc<ModelManager>;

/// Where whisper models live.
pub fn models_dir(app: &AppHandle) -> PathBuf {
    match app.path().app_data_dir() {
        Ok(d) => d.join("models"),
        Err(e) => {
            // Only fails without a user profile; keep working from the current dir.
            tracing::warn!(error = %e, "no app data directory; storing models next to the app");
            PathBuf::from("models")
        }
    }
}

/// Creates and manages the model manager, and builds the pipeline the audio engine
/// feeds.
pub fn init(
    app: &AppHandle,
    events: Arc<dyn EventSink>,
    transcript: Arc<dyn TranscriptSink>,
    cloud: Vec<Arc<dyn SttEngine>>,
) -> Arc<Pipeline> {
    let models: Models = Arc::new(ModelManager::new(models_dir(app), events.clone()));
    app.manage(models.clone());

    let mut registry = SttRegistry::new();
    #[cfg(feature = "whisper")]
    registry.register(Arc::new(veilr_stt_local::WhisperEngine::new(models)));
    #[cfg(not(feature = "whisper"))]
    {
        drop(models);
        tracing::warn!("built without the whisper feature: local transcription is unavailable");
    }
    // Track B's cloud engines (J-01); the scripted mocks when running on mocks.
    if cloud.is_empty() {
        registry.register_cloud_mocks();
    } else {
        for engine in cloud {
            registry.register(engine);
        }
    }

    Arc::new(Pipeline::new(Arc::new(registry), events, transcript))
}
