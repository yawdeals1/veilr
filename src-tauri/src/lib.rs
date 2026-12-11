//! Veilr app shell.
//!
//! **Owner: Track A (Native & Shell).** Window manager, capture exclusion, hotkeys, tray,
//! audio and transcription pipeline, screen capture and Tauri commands live here. Track B's
//! services are built in [`app_state::AppState::real`] (J-01); the contract mocks remain for
//! development, E2E and perf runs.

pub mod ai;
pub mod app_state;
pub mod audio;
pub mod autostart;
pub mod capture_test;
pub mod commands;
pub mod events;
pub mod hotkeys;
pub mod logging;
pub mod panic;
pub mod perf;
pub mod settings_sync;
pub mod stt;
pub mod tray;
pub mod updater;
pub mod wm;

use std::sync::Arc;

use tauri::Manager;

use crate::events::TauriEventSink;
use crate::wm::overlay::{OverlayController, OverlayGeometry, PlacementSaver};

/// Builds and runs the Tauri application. Blocks until the app exits.
pub fn run() {
    perf::launched();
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
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(geometry.clone())
        .manage(StartupProblem::default())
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
            commands::session_regenerate_notes,
            commands::stt_correction_add,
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
        .setup(move |app| {
            let handle = app.handle().clone();
            app.manage(build_state(&handle, geometry.clone()));
            let settings =
                tauri::async_runtime::block_on(app.state::<app_state::AppState>().settings.get());

            let ctl = Arc::new(OverlayController::new(
                wm::overlay::initial_state(&settings.overlay),
                Arc::new(TauriEventSink::new(handle.clone())),
            ));
            app.manage(ctl.clone());

            wm::overlay::create(&handle, &ctl, &settings.overlay)?;
            tray::create(&handle, settings.launch_at_startup)?;
            // F-PR-06: settings are the source of truth; fix the startup entry to match.
            let (h, on) = (handle.clone(), settings.launch_at_startup);
            tauri::async_runtime::spawn_blocking(move || {
                if let Err(e) = autostart::apply(on) {
                    ai::report(&h, e);
                }
            });
            audio::init(&handle);

            hotkeys::register_initial(&handle, &settings.hotkeys);
            settings_sync::spawn(&handle);
            capture_test::maybe_run_on_start(&handle);
            open_onboarding_if_needed(&handle);
            updater::spawn(&handle);
            Ok(())
        })
        .run(tauri::generate_context!());

    if let Err(e) = result {
        tracing::error!(error = %e, "Veilr failed to start");
        std::process::exit(1);
    }
}

/// A problem found while starting that the panel shows once it is up (it can't listen
/// for events before it has loaded). Taken by `ai_attach`.
#[derive(Default)]
pub struct StartupProblem(pub std::sync::Mutex<Option<veilr_contract::UserError>>);

/// The real services (J-01), or the mocks when [`app_state::use_mocks`] says so. If the
/// real ones can't start (the database can't be opened, say), Veilr runs on the mocks so
/// the panel can still say what went wrong.
fn build_state(app: &tauri::AppHandle, geometry: Arc<OverlayGeometry>) -> app_state::AppState {
    if app_state::use_mocks() {
        tracing::info!("starting with mock services");
        return app_state::AppState::mock(geometry);
    }
    let path = app.path();
    let data = match path.app_data_dir() {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!(error = %e, "no app data directory; using the current folder");
            std::path::PathBuf::from(".")
        }
    };
    let dirs = app_state::Dirs {
        export: path.document_dir().unwrap_or_else(|_| data.clone()),
        logs: logging::log_dir(),
        models: stt::models_dir(app),
        data,
    };
    let events = Arc::new(TauriEventSink::new(app.clone()));
    match tauri::async_runtime::block_on(app_state::AppState::real(geometry.clone(), events, dirs))
    {
        Ok(state) => state,
        Err(e) => {
            tracing::error!(error = %e.message, "real services failed to start; running on mocks");
            if let Ok(mut p) = app.state::<StartupProblem>().0.lock() {
                *p = Some(e);
            }
            app_state::AppState::mock(geometry)
        }
    }
}

/// Opens the onboarding window at launch when a session was interrupted (its recovery
/// prompt, SES-003) or setup was never finished (ONB-001). J-02.
fn open_onboarding_if_needed(app: &tauri::AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let Some(state) = app
            .try_state::<app_state::AppState>()
            .map(|s| s.inner().clone())
        else {
            return;
        };
        let recover = !state.sessions.pending_recovery().await.is_empty();
        let first_run = !state.settings.get().await.onboarding_complete;
        if !(recover || first_run) {
            return;
        }
        tracing::info!(recover, first_run, "opening the onboarding window");
        if let Err(e) = wm::open(app.clone(), veilr_contract::AppWindow::Onboarding).await {
            ai::report(&app, e);
        }
    });
}

/// Redacted console and rotating file logs (SET-003, SRS §6.1), then the global panic
/// hook that logs and flushes (REL-004).
fn init_logging() {
    logging::init();
    panic::install();
}
