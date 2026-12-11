//! Tauri commands (SRS §5.2.1): thin wrappers over the [`AppState`] services (mocks until
//! the join) and Track A's own subsystems.
//!
//! - `overlay_*` are sync commands, so Tauri runs them on the main thread, which the
//!   window code needs.
//! - Everything else is async. `window_open` builds windows, which must happen off the
//!   main thread on Windows.
//! - Commands that change shared state also emit its event (`state://session`, ...), so
//!   every window follows, whoever made the change.
//! - Secret values pass straight through to the secrets service and are never logged
//!   (SET-003).
//!
//! [`COMMANDS`] lists every command; `build.rs` generates a permission for each and the
//! capability files grant them per window (SEC-001).

use std::path::PathBuf;
use std::sync::Arc;

use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use veilr_contract::{
    AiRunRequest, AiRunResult, AppWindow, AudioDevices, CaptureTestResult, CoreEvent, DocId,
    ErrorCode, EventSink, ExportOpts, GoUsage, ListeningState, ModelInfo, OverlayPatch,
    OverlayState, PersonalDoc, PersonalDocKind, ProviderConfig, ProviderInfo, ProviderTestResult,
    RecoveryChoice, RequestId, ResponseEvent, SessionDetail, SessionId, SessionSummary, Settings,
    SttModelInfo, UserError,
};
use veilr_stt_local::{ModelError, ModelManager};

use crate::ai::{ChannelSink, PanelChannel};
use crate::app_state::AppState;
use crate::events::TauriEventSink;
use crate::wm::{self, overlay::OverlayController};

include!("command_list.rs");

fn emit(app: &AppHandle, ev: CoreEvent) {
    TauriEventSink::new(app.clone()).emit(ev);
}

// ---------------------------------------------------------------------------------------------
// Sessions
// ---------------------------------------------------------------------------------------------

/// `session_start`: starts a session with the configured transcription engine (SES-001).
#[tauri::command]
pub async fn session_start(
    app: AppHandle,
    state: State<'_, AppState>,
    title: Option<String>,
) -> Result<SessionSummary, UserError> {
    let stt = state.settings.get().await.stt.engine;
    let s = state.sessions.start(title, stt).await?;
    emit(&app, CoreEvent::Session(Some(s.clone())));
    Ok(s)
}

/// `session_end`: ends a session; notes follow as `notes://ready` (SES-004).
#[tauri::command]
pub async fn session_end(
    app: AppHandle,
    state: State<'_, AppState>,
    id: SessionId,
) -> Result<SessionSummary, UserError> {
    let s = state.sessions.end(id).await?;
    emit(&app, CoreEvent::Session(state.sessions.active().await));
    Ok(s)
}

/// `session_active`: the running session, if any.
#[tauri::command]
pub async fn session_active(
    state: State<'_, AppState>,
) -> Result<Option<SessionSummary>, UserError> {
    Ok(state.sessions.active().await)
}

/// `session_list`: sessions, newest first, with optional full-text query.
#[tauri::command]
pub async fn session_list(
    state: State<'_, AppState>,
    query: Option<String>,
    limit: u32,
    offset: u32,
) -> Result<Vec<SessionSummary>, UserError> {
    state.sessions.list(query, limit, offset).await
}

/// `session_get`: one session's transcript, exchanges and notes.
#[tauri::command]
pub async fn session_get(
    state: State<'_, AppState>,
    id: SessionId,
) -> Result<SessionDetail, UserError> {
    state.sessions.get(id).await
}

/// `session_rename`.
#[tauri::command]
pub async fn session_rename(
    state: State<'_, AppState>,
    id: SessionId,
    title: String,
) -> Result<(), UserError> {
    state.sessions.rename(id, title).await
}

/// `session_delete`. Deleting the running session also clears `state://session`.
#[tauri::command]
pub async fn session_delete(
    app: AppHandle,
    state: State<'_, AppState>,
    id: SessionId,
) -> Result<(), UserError> {
    let was_active = state.sessions.active().await.is_some_and(|s| s.id == id);
    state.sessions.delete(id).await?;
    if was_active {
        emit(&app, CoreEvent::Session(None));
    }
    Ok(())
}

/// `session_export`: writes a file and returns its path (SES-007).
#[tauri::command]
pub async fn session_export(
    state: State<'_, AppState>,
    id: SessionId,
    opts: ExportOpts,
) -> Result<String, UserError> {
    let path = state.sessions.export(id, opts).await?;
    Ok(path.to_string_lossy().into_owned())
}

/// `session_pending_recovery`: sessions left `active` by a crash (SES-003).
#[tauri::command]
pub async fn session_pending_recovery(
    state: State<'_, AppState>,
) -> Result<Vec<SessionSummary>, UserError> {
    Ok(state.sessions.pending_recovery().await)
}

/// `session_resolve_recovery`: applies the user's choice for an interrupted session.
#[tauri::command]
pub async fn session_resolve_recovery(
    app: AppHandle,
    state: State<'_, AppState>,
    id: SessionId,
    choice: RecoveryChoice,
) -> Result<(), UserError> {
    state.sessions.resolve_recovery(id, choice).await?;
    emit(&app, CoreEvent::Session(state.sessions.active().await));
    Ok(())
}

/// `session_regenerate_notes`: writes an ended session's notes again in the background
/// (SES-004). The session service emits `notes://ready` when they are stored.
#[tauri::command]
pub async fn session_regenerate_notes(
    state: State<'_, AppState>,
    id: SessionId,
) -> Result<(), UserError> {
    state.sessions.regenerate_notes(id).await
}

/// `stt_correction_add`: adds one "heard as -> correct" word correction (for the
/// library's "Always correct to" action) without giving that window `settings_set`
/// (SEC-001). Returns the saved settings.
#[tauri::command]
pub async fn stt_correction_add(
    state: State<'_, AppState>,
    correct: String,
    heard_as: String,
) -> Result<Settings, UserError> {
    let mut s = state.settings.get().await;
    if !s.stt.add_correction(&correct, &heard_as) {
        return Err(UserError::new(
            ErrorCode::Internal,
            "Type the correct spelling first.",
        ));
    }
    state.settings.set(s).await
}

// ---------------------------------------------------------------------------------------------
// Listening and audio
// ---------------------------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------------------------
// AI
// ---------------------------------------------------------------------------------------------

/// `ai_run`: starts a request; its events stream into `on_event` (LLM-003, SRS §5.2.3).
#[tauri::command]
pub async fn ai_run(
    state: State<'_, AppState>,
    req: AiRunRequest,
    on_event: Channel<ResponseEvent>,
) -> Result<AiRunResult, UserError> {
    let sink = Arc::new(ChannelSink::new(on_event));
    let request_id = state.assistant.run(req, sink).await?;
    Ok(AiRunResult { request_id })
}

/// `ai_cancel`: the request's channel then receives `cancelled` (LLM-004).
#[tauri::command]
pub fn ai_cancel(state: State<'_, AppState>, request_id: RequestId) {
    state.assistant.cancel(request_id);
}

/// `ai_attach`: the overlay's channel for requests started by hotkeys (HKY-003).
#[tauri::command]
pub fn ai_attach(app: AppHandle, panel: State<'_, PanelChannel>, on_event: Channel<ResponseEvent>) {
    panel.attach(on_event);
    use tauri::Manager;
    // A start-up failure is shown once the panel can hear it (J-01).
    let problem = app
        .try_state::<crate::StartupProblem>()
        .and_then(|p| p.0.lock().ok().and_then(|mut p| p.take()));
    if let Some(e) = problem {
        crate::ai::report(&app, e);
    }
    // The overlay attaches once it has mounted: the cold-start mark (PER-001).
    crate::perf::overlay_ready();
}

// ---------------------------------------------------------------------------------------------
// Providers and secrets
// ---------------------------------------------------------------------------------------------

/// `providers_list`: configured providers and whether each has a key.
#[tauri::command]
pub async fn providers_list(state: State<'_, AppState>) -> Result<Vec<ProviderInfo>, UserError> {
    state.providers.list().await
}

/// `provider_save`: adds or updates a provider.
#[tauri::command]
pub async fn provider_save(
    state: State<'_, AppState>,
    config: ProviderConfig,
) -> Result<ProviderInfo, UserError> {
    state.providers.save(config).await
}

/// `provider_test`: one small request to check the key and endpoint (LLM-011).
#[tauri::command]
pub async fn provider_test(
    state: State<'_, AppState>,
    provider_id: String,
) -> Result<ProviderTestResult, UserError> {
    state.providers.test(&provider_id).await
}

/// `provider_models`: models a provider offers; `refresh` bypasses the cache.
#[tauri::command]
pub async fn provider_models(
    state: State<'_, AppState>,
    provider_id: String,
    refresh: bool,
) -> Result<Vec<ModelInfo>, UserError> {
    state.providers.models(&provider_id, refresh).await
}

/// `opencode_go_usage`: OpenCode Go allowance (OCG-006).
#[tauri::command]
pub async fn opencode_go_usage(state: State<'_, AppState>) -> Result<GoUsage, UserError> {
    state.providers.go_usage().await
}

/// `secret_set`: stores a provider key in Credential Manager (SET-002). Never logged.
#[tauri::command]
pub async fn secret_set(
    state: State<'_, AppState>,
    provider_id: String,
    value: String,
) -> Result<(), UserError> {
    state.secrets.set(&provider_id, &value).await
}

/// `secret_delete`: removes a provider key.
#[tauri::command]
pub async fn secret_delete(
    state: State<'_, AppState>,
    provider_id: String,
) -> Result<(), UserError> {
    state.secrets.delete(&provider_id).await
}

// ---------------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------------

/// `settings_get`.
#[tauri::command]
pub async fn settings_get(state: State<'_, AppState>) -> Result<Settings, UserError> {
    Ok(state.settings.get().await)
}

/// `settings_set`: validates and stores settings. Changed hotkeys are registered first
/// (HKY-002): if one is invalid, clashes with another Veilr hotkey or is taken by another
/// app, nothing is saved and the error says which. Overlay and other changes take effect
/// live through the settings watcher ([`crate::settings_sync`]).
#[tauri::command]
pub async fn settings_set(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: Settings,
) -> Result<Settings, UserError> {
    let old = state.settings.get().await;
    let hotkeys_changed = old.hotkeys != settings.hotkeys;
    if hotkeys_changed {
        let (app2, new) = (app.clone(), settings.hotkeys.clone());
        tauri::async_runtime::spawn_blocking(move || crate::hotkeys::apply(&app2, &new))
            .await
            .map_err(|_| UserError::internal("Changing hotkeys was interrupted. Try again."))??;
    }
    match state.settings.set(settings).await {
        Ok(saved) => Ok(saved),
        Err(e) => {
            if hotkeys_changed {
                // Saving failed: put the old shortcuts back so what runs matches settings.
                let (app2, prev) = (app.clone(), old.hotkeys);
                let _ = tauri::async_runtime::spawn_blocking(move || {
                    crate::hotkeys::apply(&app2, &prev)
                })
                .await;
            }
            Err(e)
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Local whisper models
// ---------------------------------------------------------------------------------------------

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
            Err(e) => emit(&app, CoreEvent::UserError(e.to_user_error(&model_id))),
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

// ---------------------------------------------------------------------------------------------
// Personal context
// ---------------------------------------------------------------------------------------------

/// `personal_set_profile`: the "About me" text (PCX-001).
#[tauri::command]
pub async fn personal_set_profile(
    state: State<'_, AppState>,
    text: String,
) -> Result<Vec<PersonalDoc>, UserError> {
    state.personal.set_profile(text).await
}

/// `personal_upload`: extracts and stores a file's text (PCX-002, PCX-003).
#[tauri::command]
pub async fn personal_upload(
    state: State<'_, AppState>,
    path: PathBuf,
    kind: PersonalDocKind,
) -> Result<Vec<PersonalDoc>, UserError> {
    state.personal.upload(path, kind).await
}

/// `personal_list`.
#[tauri::command]
pub async fn personal_list(state: State<'_, AppState>) -> Result<Vec<PersonalDoc>, UserError> {
    state.personal.list().await
}

/// `personal_delete`.
#[tauri::command]
pub async fn personal_delete(
    state: State<'_, AppState>,
    id: DocId,
) -> Result<Vec<PersonalDoc>, UserError> {
    state.personal.delete(id).await
}

// ---------------------------------------------------------------------------------------------
// Overlay, windows, capture test
// ---------------------------------------------------------------------------------------------

/// `overlay_get`: current overlay state.
#[tauri::command]
pub fn overlay_get(ctl: State<'_, Arc<OverlayController>>) -> OverlayState {
    ctl.get()
}

/// `overlay_set`: change click-through, opacity or layout. Opacity and layout are saved
/// for the panel's monitor (OVL-008).
#[tauri::command]
pub fn overlay_set(app: AppHandle, patch: OverlayPatch) -> Result<OverlayState, UserError> {
    wm::overlay::apply_patch(&app, patch)
}

/// `window_open`: show a window, creating it if needed.
#[tauri::command]
pub async fn window_open(app: AppHandle, window: AppWindow) -> Result<(), UserError> {
    wm::open(app, window).await
}

/// `capture_test`: is the panel hidden from screenshots? (OVL-010)
#[tauri::command]
pub async fn capture_test(app: AppHandle) -> Result<CaptureTestResult, UserError> {
    crate::capture_test::run(&app).await
}

// ---------------------------------------------------------------------------------------------
// Data
// ---------------------------------------------------------------------------------------------

/// `data_wipe`: deletes all sessions, settings, keys and personal context (SES-009);
/// with `include_models`, the downloaded whisper models too. Queued screenshots are
/// dropped. Settings window only (SEC-001).
#[tauri::command]
pub async fn data_wipe(
    app: AppHandle,
    state: State<'_, AppState>,
    models: State<'_, crate::stt::Models>,
    include_models: bool,
) -> Result<(), UserError> {
    state.capturer.clear_queue();
    state.sessions.wipe_all(include_models).await?;
    if include_models {
        for m in models.list().await.into_iter().filter(|m| m.downloaded) {
            models
                .delete(&m.id)
                .await
                .map_err(|e| e.to_user_error(&m.id))?;
        }
    }
    emit(&app, CoreEvent::Session(None));
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::COMMANDS;

    fn read(rel: &str) -> String {
        let path = format!("{}/{rel}", env!("CARGO_MANIFEST_DIR"));
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    /// Window label → app commands its capability allows.
    fn granted() -> BTreeMap<String, BTreeSet<String>> {
        let mut out = BTreeMap::new();
        for w in ["overlay", "settings", "library", "onboarding"] {
            let cap: serde_json::Value =
                serde_json::from_str(&read(&format!("capabilities/{w}.json"))).unwrap();
            assert_eq!(
                cap["windows"],
                serde_json::json!([w]),
                "{w}.json must apply to {w} only"
            );
            let cmds = cap["permissions"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|p| p.as_str()?.strip_prefix("allow-"))
                .map(|c| c.replace('-', "_"))
                .collect();
            out.insert(w.to_string(), cmds);
        }
        out
    }

    #[test]
    fn every_command_is_registered_and_listed() {
        let lib = read("src/lib.rs");
        for c in COMMANDS {
            assert!(
                lib.contains(&format!("commands::{c},")),
                "{c} missing from generate_handler!"
            );
        }
        let handler_entries = lib.matches("            commands::").count();
        assert_eq!(
            handler_entries,
            COMMANDS.len(),
            "generate_handler! has extra commands"
        );
        let unique: BTreeSet<_> = COMMANDS.iter().collect();
        assert_eq!(unique.len(), COMMANDS.len());
    }

    /// `src/lib/ipc.ts` and the Rust handlers use the same command names (SRS §5.2.1).
    #[test]
    fn ipc_ts_knows_every_command() {
        let ts = read("../src/lib/ipc.ts");
        for c in COMMANDS {
            assert!(
                ts.contains(&format!("  {c}: {{")),
                "src/lib/ipc.ts is missing {c}"
            );
        }
    }

    #[test]
    fn capabilities_grant_only_known_commands_and_cover_all() {
        let g = granted();
        let all: BTreeSet<String> = COMMANDS.iter().map(|c| c.to_string()).collect();
        for (w, cmds) in &g {
            let unknown: Vec<_> = cmds.difference(&all).collect();
            assert!(
                unknown.is_empty(),
                "{w} grants unknown commands {unknown:?}"
            );
        }
        let used: BTreeSet<String> = g.values().flatten().cloned().collect();
        let orphans: Vec<_> = all.difference(&used).collect();
        assert!(orphans.is_empty(), "no window may call {orphans:?}");
    }

    /// SEC-001: the panel shown during calls can't touch keys, settings, personal context
    /// or wipe data.
    #[test]
    fn overlay_cannot_call_dangerous_commands() {
        let g = granted();
        let overlay = &g["overlay"];
        for c in [
            "data_wipe",
            "secret_set",
            "secret_delete",
            "settings_set",
            "stt_correction_add",
            "provider_save",
            "personal_upload",
            "personal_set_profile",
            "personal_delete",
            "session_delete",
            "session_export",
        ] {
            assert!(!overlay.contains(c), "overlay must not be able to call {c}");
        }
        assert!(g["library"].contains("stt_correction_add"));
        assert!(!g["library"].contains("settings_set"));
        assert!(g["settings"].contains("data_wipe"));
        assert!(!g["library"].contains("data_wipe"));
        assert!(!g["onboarding"].contains("data_wipe"));
        for c in ["ai_run", "ai_cancel", "ai_attach", "overlay_set"] {
            assert!(overlay.contains(c), "overlay needs {c}");
        }
    }

    /// SEC-002: bundled scripts only.
    #[test]
    fn csp_blocks_remote_scripts() {
        let conf: serde_json::Value = serde_json::from_str(&read("tauri.conf.json")).unwrap();
        let csp = conf["app"]["security"]["csp"].as_str().unwrap();
        let directive = |name: &str| {
            csp.split(';')
                .map(str::trim)
                .find(|d| d.starts_with(name))
                .unwrap_or_else(|| panic!("CSP has no {name}"))
                .to_string()
        };
        assert_eq!(directive("script-src"), "script-src 'self'");
        assert_eq!(directive("default-src"), "default-src 'self'");
        assert_eq!(directive("object-src"), "object-src 'none'");
        assert!(
            !csp.contains("http://*") && !csp.contains("https:"),
            "{csp}"
        );
        assert!(conf["app"]["withGlobalTauri"].as_bool() != Some(true));
    }
}
