//! Tauri commands (SRS §5.2.1). A1 adds the window and overlay commands; the rest arrive
//! in A4-08. `overlay_*` are sync commands, so Tauri runs them on the main thread, which
//! the window code needs. `window_open` builds windows, which must happen off the main
//! thread on Windows, so it is async.

use std::sync::Arc;

use tauri::{AppHandle, State};
use veilr_contract::{
    AppWindow, AudioDevices, ListeningState, OverlayPatch, OverlayState, UserError,
};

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
