//! Automatic updates from the public releases repo (SRS §3 "Updater", GitHub Releases).
//!
//! The app checks `latest.json` on the latest published release of
//! `yawdeals1/veilr-releases` (the endpoint and public key are in `tauri.conf.json`,
//! `plugins.updater`). Drafts and pre-releases are never served as "latest", so only an
//! official release reaches installed copies. Every update is verified against the minisign
//! public key before it runs.
//!
//! It checks a minute after launch and then every six hours. An update never interrupts a
//! call: it waits until no session is active, then downloads, runs the installer in passive
//! mode (progress bar only, UAC prompt for the Program Files install) and Veilr restarts.
//!
//! Debug builds, mock/E2E/perf runs and `VEILR_NO_UPDATE=1` skip all of this.

use std::time::Duration;

use tauri::{AppHandle, Manager};
use tauri_plugin_updater::UpdaterExt;

use crate::app_state::{self, AppState};

/// Wait after launch before the first check, so startup isn't slowed.
const FIRST_CHECK: Duration = Duration::from_secs(60);
/// Time between checks while Veilr keeps running.
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// How often to look again whether the active session has ended.
const SESSION_POLL: Duration = Duration::from_secs(60);
/// Set to `1` to turn automatic updates off.
pub const NO_UPDATE_ENV: &str = "VEILR_NO_UPDATE";

/// Whether this build should look for updates at all.
pub fn enabled() -> bool {
    !cfg!(debug_assertions)
        && !app_state::use_mocks()
        && !std::env::var(NO_UPDATE_ENV).is_ok_and(|v| v == "1")
}

/// Starts the background update loop. Call once, from `setup`.
pub fn spawn(app: &AppHandle) {
    if !enabled() {
        tracing::debug!("automatic updates are off for this build");
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_CHECK).await;
        loop {
            check_and_install(&app).await;
            tokio::time::sleep(CHECK_EVERY).await;
        }
    });
}

/// One check. Failures (offline, GitHub down) are logged and retried at the next check.
async fn check_and_install(app: &AppHandle) {
    let updater = match app.updater() {
        Ok(u) => u,
        Err(e) => {
            tracing::warn!(error = %e, "updater is not configured");
            return;
        }
    };
    let update = match updater.check().await {
        Ok(Some(u)) => u,
        Ok(None) => {
            tracing::info!("Veilr is up to date");
            return;
        }
        Err(e) => {
            tracing::warn!(error = %e, "could not check for updates");
            return;
        }
    };
    tracing::info!(
        current = %update.current_version,
        new = %update.version,
        "update available"
    );

    wait_for_idle(app).await;

    match update.download_and_install(|_, _| {}, || {}).await {
        // On Windows the installer has already been started and closes Veilr itself; this
        // covers the case where it hasn't.
        Ok(()) => app.restart(),
        Err(e) => tracing::warn!(error = %e, "could not install the update"),
    }
}

/// Returns once no session is active, so an update never cuts a call short.
async fn wait_for_idle(app: &AppHandle) {
    loop {
        let busy = match app.try_state::<AppState>() {
            Some(state) => state.sessions.active().await.is_some(),
            None => false,
        };
        if !busy {
            return;
        }
        tracing::info!("update waiting for the session to end");
        tokio::time::sleep(SESSION_POLL).await;
    }
}
