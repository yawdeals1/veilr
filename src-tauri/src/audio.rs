//! Audio capture wiring (A2, A3): one [`AudioEngine`] for the app, driven by settings and
//! the session, feeding the transcription [`Pipeline`].
//!
//! - Capture runs only while a session is active (SES-001); nothing is opened at launch.
//! - `AudioSettings` changes (device ids, per-channel enable) are applied live (AUD-008,
//!   F-AU-07): only the channel that changed is reopened.
//! - Frames go to the STT pipeline (A3-05): VAD, then the engine from `stt.engine`. The
//!   pipeline starts with the session and restarts when `SttSettings` change during one.
//!   Segment times are ms since the session started (STT-007).
//! - Pause/resume (`listening_set`, the Ctrl+Shift+L hotkey) keeps streams open and
//!   only stops frames (AUD-007). Device loss and default-device changes are handled
//!   inside the engine (AUD-005, REL-002).
//!
//! Engine calls open devices and join threads, so they run on the blocking pool, one at
//! a time, from a single task that watches both inputs.

use std::sync::Arc;

use tauri::{AppHandle, Listener, Manager};
use tokio::sync::watch;
use veilr_audio::AudioEngine;
use veilr_contract::events::names;
use veilr_contract::{AudioSettings, Channel, SessionId, SessionSummary, Settings, SttSettings};

use crate::app_state::AppState;
use crate::events::TauriEventSink;
use crate::stt::{self, Pipeline, SessionStt};

/// Shared handle to the app's audio engine (managed Tauri state).
pub type Audio = Arc<AudioEngine>;

/// Creates the engine and the STT pipeline, manages the engine, and starts following
/// settings and the session.
pub fn init(app: &AppHandle) -> Audio {
    let state = app.state::<AppState>().inner().clone();
    let events = Arc::new(TauriEventSink::new(app.clone()));
    let pipeline = stt::init(
        app,
        events.clone(),
        state.transcript.clone(),
        state.cloud_stt.clone(),
    );
    let engine: Audio = Arc::new(AudioEngine::new(
        veilr_audio::platform(),
        pipeline.clone(),
        events,
    ));
    app.manage(engine.clone());

    let (session_tx, session_rx) = watch::channel::<Option<SessionSummary>>(None);
    let session_tx = Arc::new(session_tx);

    // `state://session` carries the active session or `null`.
    let tx = session_tx.clone();
    app.listen_any(names::STATE_SESSION, move |ev| {
        match serde_json::from_str::<Option<SessionSummary>>(ev.payload()) {
            Ok(s) => {
                let _ = tx.send(s);
            }
            Err(e) => tracing::warn!(error = %e, "unreadable state://session payload"),
        }
    });

    let settings_rx = state.settings.subscribe();
    let e = engine.clone();
    tauri::async_runtime::spawn(async move {
        // A session can already be active at launch (recovery resumes one).
        if let Some(s) = state.sessions.active().await {
            let _ = session_tx.send(Some(s));
        }
        follow(e, pipeline, settings_rx, session_rx).await;
    });
    engine
}

/// Applies every settings or session change to the engine and the pipeline, in order.
async fn follow(
    engine: Audio,
    pipeline: Arc<Pipeline>,
    mut settings: watch::Receiver<Settings>,
    mut session: watch::Receiver<Option<SessionSummary>>,
) {
    let mut applied_audio: Option<AudioSettings> = None;
    let mut applied_stt: Option<SttSettings> = None;
    // The running session and its start on the engine clock.
    let mut running: Option<(SessionId, u64)> = None;
    loop {
        let (audio, stt_settings) = {
            let s = settings.borrow_and_update();
            (s.audio.clone(), s.stt.clone())
        };
        let want = session.borrow_and_update().as_ref().map(|s| s.id);
        if applied_audio.as_ref() != Some(&audio) {
            let e = engine.clone();
            let a = audio.clone();
            run_blocking(move || e.configure(&a)).await;
            applied_audio = Some(audio);
        }

        let session_changed = want != running.map(|(id, _)| id);
        let stt_changed = applied_stt.as_ref() != Some(&stt_settings);
        match want {
            None if running.is_some() => {
                let e = engine.clone();
                run_blocking(move || e.set_active(false)).await;
                pipeline.stop();
                running = None;
                tracing::info!("audio capture and transcription stopped with the session");
            }
            Some(id) if session_changed || stt_changed => {
                let t0_ms = match running {
                    Some((rid, t0)) if rid == id => t0,
                    _ => {
                        crate::perf::session_started();
                        engine.now_ms()
                    }
                };
                // Start transcription before capture so the first frames aren't lost.
                pipeline.start(SessionStt {
                    session_id: id,
                    t0_ms,
                    settings: stt_settings.clone(),
                    channels: vec![Channel::You, Channel::Them],
                });
                if session_changed {
                    let e = engine.clone();
                    run_blocking(move || e.set_active(true)).await;
                    tracing::info!("audio capture follows the session");
                }
                running = Some((id, t0_ms));
            }
            _ => {}
        }
        applied_stt = Some(stt_settings);

        tokio::select! {
            r = settings.changed() => if r.is_err() { break },
            r = session.changed() => if r.is_err() { break },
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
