//! Veilr app shell.
//!
//! **Owner: Track A (Native & Shell).** Window manager, capture exclusion, hotkeys, tray,
//! audio and transcription pipeline and Tauri commands live here. Until the join (plan.md §7) every
//! service in [`app_state::AppState`] is a mock from `veilr-contract`.

pub mod ai;
pub mod app_state;
pub mod audio;
pub mod commands;
pub mod events;
pub mod hotkeys;
pub mod stt;
pub mod tray;
pub mod wm;

use std::sync::Arc;

use tauri::Manager;
use veilr_contract::redact::RedactingMakeWriter;
use veilr_contract::OverlayState;

use crate::events::TauriEventSink;
use crate::wm::overlay::OverlayController;

/// Builds and runs the Tauri application. Blocks until the app exits.
pub fn run() {
    init_logging();

    let result = tauri::Builder::default()
        // OVL-012: must be the first plugin. A second launch exits at once and this
        // callback runs in the first instance, which shows its panel.
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            tracing::info!("second launch: showing the existing panel");
            if let Err(e) = wm::overlay::show(app) {
                tracing::warn!(error = %e.message, "could not show the panel for a second launch");
            }
        }))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(hotkeys::on_shortcut)
                .build(),
        )
        .manage(app_state::AppState::mock())
        .manage(hotkeys::HotkeyMap::default())
        .manage(ai::HotkeyRequests::default())
        .invoke_handler(tauri::generate_handler![
            commands::overlay_get,
            commands::overlay_set,
            commands::devices_list,
            commands::listening_get,
            commands::listening_set,
            commands::window_open,
            commands::stt_models_list,
            commands::stt_model_download,
            commands::stt_model_delete,
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            let settings =
                tauri::async_runtime::block_on(app.state::<app_state::AppState>().settings.get());

            let ctl = Arc::new(OverlayController::new(
                OverlayState {
                    opacity: settings.overlay.opacity,
                    layout: settings.overlay.layout,
                    ..Default::default()
                },
                Arc::new(TauriEventSink::new(handle.clone())),
            ));
            app.manage(ctl.clone());

            wm::overlay::create(&handle, &ctl)?;
            tray::create(&handle)?;
            audio::init(&handle);

            let failed = hotkeys::register(&handle, &settings.hotkeys);
            if !failed.is_empty() {
                tracing::warn!(?failed, "some hotkeys could not be registered");
            }
            Ok(())
        })
        .run(tauri::generate_context!());

    if let Err(e) = result {
        tracing::error!(error = %e, "Veilr failed to start");
        std::process::exit(1);
    }
}

/// Console logging through the redaction layer (SET-003). File logging comes in A5-03.
fn init_logging() {
    use tracing_subscriber::EnvFilter;
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(RedactingMakeWriter::new(std::io::stderr))
        .try_init();
}
