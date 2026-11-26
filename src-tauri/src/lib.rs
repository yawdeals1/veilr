//! Veilr app shell.
//!
//! **Owner: Track A (Native & Shell).** Window manager, capture exclusion, hotkeys, tray,
//! audio pipeline and Tauri commands live here. Until the join (plan.md §7) every
//! service in [`app_state::AppState`] is a mock from `veilr-contract`.

pub mod app_state;

use veilr_contract::redact::RedactingMakeWriter;

/// Builds and runs the Tauri application. Blocks until the app exits.
pub fn run() {
    init_logging();

    let result = tauri::Builder::default()
        .manage(app_state::AppState::mock())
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
