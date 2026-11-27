//! Audio capture wiring (A2): one [`AudioEngine`] for the app, driven by settings and the
//! session.
//!
//! - Capture runs only while a session is active (SES-001); nothing is opened at launch.
//! - `AudioSettings` changes (device ids, per-channel enable) are applied live (AUD-008,
//!   F-AU-07): only the channel that changed is reopened.
//! - Frames go to a [`NullFrameSink`] until A3 adds VAD and STT.
//! - Pause/resume (`listening_set`, the Ctrl+Shift+L hotkey) keeps streams open and
//!   only stops frames (AUD-007). Device loss and default-device changes are handled
//!   inside the engine (AUD-005, REL-002).
//!
//! Engine calls open devices and join threads, so they run on the blocking pool, one at
//! a time, from a single task that watches both inputs.

use std::sync::Arc;

use tauri::{AppHandle, Listener, Manager};
use tokio::sync::watch;
use veilr_audio::{AudioEngine, NullFrameSink};
use veilr_contract::events::names;
use veilr_contract::{AudioSettings, Settings};

use crate::app_state::AppState;
use crate::events::TauriEventSink;

/// Shared handle to the app's audio engine (managed Tauri state).
pub type Audio = Arc<AudioEngine>;

/// Creates the engine, manages it, and starts following settings and the session.
pub fn init(app: &AppHandle) -> Audio {
    let engine: Audio = Arc::new(AudioEngine::new(
        veilr_audio::platform(),
        Arc::new(NullFrameSink),
        Arc::new(TauriEventSink::new(app.clone())),
    ));
    app.manage(engine.clone());

    let (active_tx, active_rx) = watch::channel(false);
    let active_tx = Arc::new(active_tx);

    // `state://session` carries the active session or `null`.
    let tx = active_tx.clone();
    app.listen_any(names::STATE_SESSION, move |ev| {
        let _ = tx.send(ev.payload().trim() != "null");
    });

    let state = app.state::<AppState>().inner().clone();
    let settings_rx = state.settings.subscribe();
    let e = engine.clone();
    tauri::async_runtime::spawn(async move {
        // A session can already be active at launch (recovery resumes one).
        if state.sessions.active().await.is_some() {
            let _ = active_tx.send(true);
        }
        follow(e, settings_rx, active_rx).await;
    });
    engine
}

/// Applies every settings or session change to the engine, in order.
async fn follow(
    engine: Audio,
    mut settings: watch::Receiver<Settings>,
    mut active: watch::Receiver<bool>,
) {
    let mut applied_audio: Option<AudioSettings> = None;
    let mut applied_active = false;
    loop {
        let audio = settings.borrow_and_update().audio.clone();
        let want_active = *active.borrow_and_update();
        if applied_audio.as_ref() != Some(&audio) {
            let e = engine.clone();
            let a = audio.clone();
            run_blocking(move || e.configure(&a)).await;
            applied_audio = Some(audio);
        }
        if want_active != applied_active {
            let e = engine.clone();
            run_blocking(move || e.set_active(want_active)).await;
            applied_active = want_active;
            tracing::info!(active = want_active, "audio capture follows the session");
        }
        tokio::select! {
            r = settings.changed() => if r.is_err() { break },
            r = active.changed() => if r.is_err() { break },
        }
    }
}

/// The pause/resume hotkey (F-AU-08, AUD-007): toggles both channels off the calling
/// thread. The engine emits `state://listening` as soon as the flags flip.
pub fn toggle_paused(app: &AppHandle) {
    let Some(engine) = app.try_state::<Audio>().map(|a| a.inner().clone()) else {
        return;
    };
    tauri::async_runtime::spawn(async move {
        run_blocking(move || {
            let s = engine.toggle_paused();
            tracing::info!(mic = ?s.mic, system = ?s.system, "listening toggled");
        })
        .await;
    });
}

async fn run_blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) {
    if let Err(e) = tauri::async_runtime::spawn_blocking(f).await {
        tracing::warn!(error = %e, "audio engine call failed");
    }
}
