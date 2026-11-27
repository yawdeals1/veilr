//! Veilr app shell.
//!
//! **Owner: Track A (Native & Shell).** Window manager, capture exclusion, hotkeys, tray,
//! audio and transcription pipeline, screen capture and Tauri commands live here. Until
//! the join (plan.md §7) every Track B service in [`app_state::AppState`] is a mock from
//! `veilr-contract`.

pub mod ai;
pub mod app_state;
pub mod audio;
pub mod capture_test;
pub mod commands;
pub mod events;
pub mod hotkeys;
pub mod settings_sync;
pub mod stt;
pub mod tray;
pub mod wm;

use std::sync::Arc;

use tauri::Manager;
use veilr_contract::redact::RedactingMakeWriter;

use crate::events::TauriEventSink;
use crate::wm::overlay::{OverlayController, OverlayGeometry, PlacementSaver};

/// Builds and runs the Tauri application. Blocks until the app exits.
pub fn run() {
    init_logging();

    // Where the panel is; the screen capturer picks its monitor from this (SCR-001).
    let geometry = Arc::new(OverlayGeometry::default());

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
        .manage(app_state::AppState::mock(geometry.clone()))
        .manage(geometry)
        .manage(PlacementSaver::default())
        .manage(hotkeys::HotkeyMap::default())
        .manage(hotkeys::ActiveHotkeys::default())
        .manage(ai::HotkeyRequests::default())
        .manage(ai::PanelChannel::default())
        // Keep in step with `commands::COMMANDS` (a test checks).
        .invoke_handler(tauri::generate_handler![
            commands::session_start,
            commands::session_end,
            commands::session_active,
            commands::session_list,
            commands::session_get,
            commands::session_rename,
            commands::session_delete,
            commands::session_export,
            commands::session_pending_recovery,
            commands::session_resolve_recovery,
            commands::listening_get,
            commands::listening_set,
            commands::ai_run,
            commands::ai_cancel,
            commands::ai_attach,
            commands::providers_list,
            commands::provider_save,
            commands::provider_test,
            commands::provider_models,
            commands::opencode_go_usage,
            commands::secret_set,
            commands::secret_delete,
            commands::settings_get,
            commands::settings_set,
            commands::devices_list,
            commands::stt_models_list,
            commands::stt_model_download,
            commands::stt_model_delete,
            commands::personal_set_profile,
            commands::personal_upload,
            commands::personal_list,
            commands::personal_delete,
            commands::capture_test,
            commands::overlay_get,
            commands::overlay_set,
            commands::window_open,
            commands::data_wipe,
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            let settings =
                tauri::async_runtime::block_on(app.state::<app_state::AppState>().settings.get());

            let ctl = Arc::new(OverlayController::new(
                wm::overlay::initial_state(&settings.overlay),
                Arc::new(TauriEventSink::new(handle.clone())),
            ));
            app.manage(ctl.clone());

            wm::overlay::create(&handle, &ctl, &settings.overlay)?;
            tray::create(&handle)?;
            audio::init(&handle);

            hotkeys::register_initial(&handle, &settings.hotkeys);
            settings_sync::spawn(&handle);
            capture_test::maybe_run_on_start(&handle);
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
