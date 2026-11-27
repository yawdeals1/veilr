//! Tauri commands (SRS §5.2.1). A1 adds the window and overlay commands, A2 the audio
//! ones and A3 the whisper model ones; the rest arrive in A4-08. `overlay_*` are sync commands, so Tauri runs them on the main thread, which
//! the window code needs. `window_open` builds windows, which must happen off the main
//! thread on Windows, so it is async.

use std::sync::Arc;

use tauri::{AppHandle, State};
use veilr_contract::{
    AppWindow, AudioDevices, CoreEvent, EventSink, ListeningState, OverlayPatch, OverlayState,
    SttModelInfo, UserError,
};
use veilr_stt_local::{ModelError, ModelManager};

use crate::events::TauriEventSink;

use crate::wm::{self, overlay::OverlayController};

/// `overlay_get`: current overlay state.
#[tauri::command]
pub fn overlay_get(ctl: State<'_, Arc<OverlayController>>) -> OverlayState {
    ctl.get()
}

/// `overlay_set`: change click-through, opacity or layout.
#[tauri::command]
pub fn overlay_set(app: AppHandle, patch: OverlayPatch) -> Result<OverlayState, UserError> {
    wm::overlay::apply_patch(&app, patch)
}

/// `devices_list`: mic and output endpoints for the device pickers (F-AU-07).
#[tauri::command]
pub async fn devices_list(
    audio: State<'_, crate::audio::Audio>,
) -> Result<AudioDevices, UserError> {
    let engine = audio.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.list_devices())
        .await
        .map_err(|_| UserError::internal("Listing audio devices failed. Try again."))?
}

/// `listening_get`: current per-channel listening state.
#[tauri::command]
pub fn listening_get(audio: State<'_, crate::audio::Audio>) -> ListeningState {
    audio.state()
}

/// `listening_set`: resume (true) or pause (false) each channel (AUD-007). Streams stay
/// open; the new state is also emitted as `state://listening`.
#[tauri::command]
pub async fn listening_set(
    audio: State<'_, crate::audio::Audio>,
    mic: bool,
    system: bool,
) -> Result<ListeningState, UserError> {
    let engine = audio.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.set_listening(mic, system))
        .await
        .map_err(|_| UserError::internal("Pausing or resuming listening failed. Try again."))
}

/// `window_open`: show a window, creating it if needed.
#[tauri::command]
pub async fn window_open(app: AppHandle, window: AppWindow) -> Result<(), UserError> {
    wm::open(app, window).await
}

/// `stt_models_list`: every whisper model in the manifest, with size, license link and
/// whether it is downloaded (STT-002, LIC-003).
#[tauri::command]
pub async fn stt_models_list(
    models: State<'_, crate::stt::Models>,
) -> Result<Vec<SttModelInfo>, UserError> {
    Ok(models.list().await)
}

/// `stt_model_download`: starts (or resumes) a download and returns at once. Progress,
/// verification and the result arrive as `model://download`; a failure is also sent as
/// `error://user` (STT-003, SEC-006). Asking again while it runs does nothing.
#[tauri::command]
pub fn stt_model_download(
    app: AppHandle,
    models: State<'_, crate::stt::Models>,
    model_id: String,
) -> Result<(), UserError> {
    let models: Arc<ModelManager> = models.inner().clone();
    if models.entry(&model_id).is_none() {
        return Err(ModelError::Unknown(model_id.clone()).to_user_error(&model_id));
    }
    if models.is_downloading(&model_id) {
        return Ok(());
    }
    tauri::async_runtime::spawn(async move {
        match models.download(&model_id).await {
            Ok(_) | Err(ModelError::Cancelled) | Err(ModelError::InProgress(_)) => {}
            Err(e) => {
                TauriEventSink::new(app).emit(CoreEvent::UserError(e.to_user_error(&model_id)));
            }
        }
    });
    Ok(())
}

/// `stt_model_delete`: removes a model and any partial download, cancelling a running
/// download first.
#[tauri::command]
pub async fn stt_model_delete(
    models: State<'_, crate::stt::Models>,
    model_id: String,
) -> Result<(), UserError> {
    models
        .delete(&model_id)
        .await
        .map_err(|e| e.to_user_error(&model_id))
}
