/**
 * Typed IPC between the UI and the Rust core (SRS §5.2). **Frozen (Phase 0).**
 *
 * Every window calls the backend only through this file (AGENTS.md). When the page runs
 * outside Tauri (`pnpm dev` in a browser), calls go to the mock backend in `./ipc-mock`.
 *
 * Wire conventions (see `crates/veilr-contract/src/lib.rs`): command argument keys are
 * camelCase here and snake_case in Rust (Tauri converts them); payload fields are camelCase.
 */
import { Channel, invoke as tauriInvoke } from "@tauri-apps/api/core";
import { listen as tauriListen } from "@tauri-apps/api/event";

import type { AiRunRequest } from "./bindings/AiRunRequest";
import type { AiRunResult } from "./bindings/AiRunResult";
import type { AppWindow } from "./bindings/AppWindow";
import type { AudioDevices } from "./bindings/AudioDevices";
import type { AudioLevels } from "./bindings/AudioLevels";
import type { CaptureTestResult } from "./bindings/CaptureTestResult";
import type { DocId } from "./bindings/DocId";
import type { DownloadProgress } from "./bindings/DownloadProgress";
import type { ExportOpts } from "./bindings/ExportOpts";
import type { GoUsage } from "./bindings/GoUsage";
import type { GoUsageEvent } from "./bindings/GoUsageEvent";
import type { HotkeyActionEvent } from "./bindings/HotkeyActionEvent";
import type { ListeningState } from "./bindings/ListeningState";
import type { ModelInfo } from "./bindings/ModelInfo";
import type { NotesReadyEvent } from "./bindings/NotesReadyEvent";
import type { OverlayPatch } from "./bindings/OverlayPatch";
import type { OverlayState } from "./bindings/OverlayState";
import type { PersonalDoc } from "./bindings/PersonalDoc";
import type { PersonalDocKind } from "./bindings/PersonalDocKind";
import type { ProviderConfig } from "./bindings/ProviderConfig";
import type { ProviderInfo } from "./bindings/ProviderInfo";
import type { ProviderTestResult } from "./bindings/ProviderTestResult";
import type { RecoveryChoice } from "./bindings/RecoveryChoice";
import type { RequestId } from "./bindings/RequestId";
import type { ResponseEvent } from "./bindings/ResponseEvent";
import type { SessionDetail } from "./bindings/SessionDetail";
import type { SessionId } from "./bindings/SessionId";
import type { SessionSummary } from "./bindings/SessionSummary";
import type { Settings } from "./bindings/Settings";
import type { SttModelInfo } from "./bindings/SttModelInfo";
import type { SttStatusEvent } from "./bindings/SttStatusEvent";
import type { TranscriptSegmentEvent } from "./bindings/TranscriptSegmentEvent";
import type { UserError } from "./bindings/UserError";
import { mockBackend } from "./ipc-mock";

/** Receives the events of one AI request, in order. */
export type ResponseHandler = (event: ResponseEvent) => void;

/** Stops listening. */
export type Unlisten = () => void;

// ---------------------------------------------------------------------------------------------
// Commands (SRS §5.2.1)
// ---------------------------------------------------------------------------------------------

/** Every command: its arguments and its result. Rust handlers use the same names. */
export interface Commands {
  session_start: { args: { title?: string | null }; result: SessionSummary };
  session_end: { args: { id: SessionId }; result: SessionSummary };
  session_active: { args: Record<string, never>; result: SessionSummary | null };
  session_list: { args: { query?: string | null; limit: number; offset: number }; result: SessionSummary[] };
  session_get: { args: { id: SessionId }; result: SessionDetail };
  session_rename: { args: { id: SessionId; title: string }; result: null };
  session_delete: { args: { id: SessionId }; result: null };
  session_export: { args: { id: SessionId; opts: ExportOpts }; result: string };
  session_pending_recovery: { args: Record<string, never>; result: SessionSummary[] };
  session_resolve_recovery: { args: { id: SessionId; choice: RecoveryChoice }; result: null };
  /**
   * Writes an ended session's notes again in the background (SES-004,
   * `SessionService::regenerate_notes`). `notes://ready` follows when they are stored.
   */
  session_regenerate_notes: { args: { id: SessionId }; result: null };

  listening_get: { args: Record<string, never>; result: ListeningState };
  listening_set: { args: { mic: boolean; system: boolean }; result: ListeningState };

  /** In Tauri, `onEvent` travels as an `ipc::Channel<ResponseEvent>`. */
  ai_run: { args: { req: AiRunRequest; onEvent: ResponseHandler }; result: AiRunResult };
  ai_cancel: { args: { requestId: RequestId }; result: null };
  /**
   * The overlay's channel for requests the Core starts from a hotkey (HKY-003). Each such
   * request arrives as `started`, deltas and one terminal event; a newer one replaces it.
   * Calling again replaces the previous channel.
   */
  ai_attach: { args: { onEvent: ResponseHandler }; result: null };

  providers_list: { args: Record<string, never>; result: ProviderInfo[] };
  provider_save: { args: { config: ProviderConfig }; result: ProviderInfo };
  provider_test: { args: { providerId: string }; result: ProviderTestResult };
  provider_models: { args: { providerId: string; refresh: boolean }; result: ModelInfo[] };
  opencode_go_usage: { args: Record<string, never>; result: GoUsage };

  secret_set: { args: { providerId: string; value: string }; result: null };
  secret_delete: { args: { providerId: string }; result: null };

  settings_get: { args: Record<string, never>; result: Settings };
  settings_set: { args: { settings: Settings }; result: Settings };
  /** Adds one "heard as -> correct" word correction; returns the saved settings. */
  stt_correction_add: { args: { correct: string; heardAs: string }; result: Settings };

  devices_list: { args: Record<string, never>; result: AudioDevices };

  stt_models_list: { args: Record<string, never>; result: SttModelInfo[] };
  stt_model_download: { args: { modelId: string }; result: null };
  stt_model_delete: { args: { modelId: string }; result: null };

  personal_set_profile: { args: { text: string }; result: PersonalDoc[] };
  personal_upload: { args: { path: string; kind: PersonalDocKind }; result: PersonalDoc[] };
  personal_list: { args: Record<string, never>; result: PersonalDoc[] };
  personal_delete: { args: { id: DocId }; result: PersonalDoc[] };

  capture_test: { args: Record<string, never>; result: CaptureTestResult };
  overlay_get: { args: Record<string, never>; result: OverlayState };
  overlay_set: { args: { patch: OverlayPatch }; result: OverlayState };
  window_open: { args: { window: AppWindow }; result: null };

  data_wipe: { args: { includeModels: boolean }; result: null };
}

/** A command name. */
export type Command = keyof Commands;
/** Arguments of command `K`. */
export type ArgsOf<K extends Command> = Commands[K]["args"];
/** Result of command `K`. */
export type ResultOf<K extends Command> = Commands[K]["result"];

/** True when running inside the Tauri webview. */
export function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

/**
 * Low-level typed call. Rejects with a {@link UserError}. Prefer the named wrappers below.
 */
export async function call<K extends Command>(cmd: K, args: ArgsOf<K>): Promise<ResultOf<K>> {
  if (!isTauri()) {
    return mockBackend.invoke(cmd, args);
  }
  if (cmd === "ai_run") {
    const { req, onEvent } = args as ArgsOf<"ai_run">;
    const channel = new Channel<ResponseEvent>();
    channel.onmessage = onEvent;
    return tauriInvoke<ResultOf<K>>(cmd, { req, onEvent: channel });
  }
  if (cmd === "ai_attach") {
    const { onEvent } = args as ArgsOf<"ai_attach">;
    const channel = new Channel<ResponseEvent>();
    channel.onmessage = onEvent;
    return tauriInvoke<ResultOf<K>>(cmd, { onEvent: channel });
  }
  return tauriInvoke<ResultOf<K>>(cmd, args as Record<string, unknown>);
}

/** Narrow an unknown rejection to a {@link UserError}. */
export function asUserError(e: unknown): UserError {
  if (e && typeof e === "object" && "code" in e && "message" in e) {
    return e as UserError;
  }
  return { code: "internal", message: String(e), action: null };
}

const none = {} as Record<string, never>;

/** Typed wrappers for every command. */
export const ipc = {
  sessionStart: (title?: string) => call("session_start", { title: title ?? null }),
  sessionEnd: (id: SessionId) => call("session_end", { id }),
  sessionActive: () => call("session_active", none),
  sessionList: (limit = 50, offset = 0, query?: string) =>
    call("session_list", { query: query ?? null, limit, offset }),
  sessionGet: (id: SessionId) => call("session_get", { id }),
  sessionRename: (id: SessionId, title: string) => call("session_rename", { id, title }),
  sessionDelete: (id: SessionId) => call("session_delete", { id }),
  sessionExport: (id: SessionId, opts: ExportOpts) => call("session_export", { id, opts }),
  sessionPendingRecovery: () => call("session_pending_recovery", none),
  sessionResolveRecovery: (id: SessionId, choice: RecoveryChoice) =>
    call("session_resolve_recovery", { id, choice }),
  sessionRegenerateNotes: (id: SessionId) => call("session_regenerate_notes", { id }),

  listeningGet: () => call("listening_get", none),
  listeningSet: (mic: boolean, system: boolean) => call("listening_set", { mic, system }),

  aiRun: (req: AiRunRequest, onEvent: ResponseHandler) => call("ai_run", { req, onEvent }),
  aiCancel: (requestId: RequestId) => call("ai_cancel", { requestId }),
  aiAttach: (onEvent: ResponseHandler) => call("ai_attach", { onEvent }),

  providersList: () => call("providers_list", none),
  providerSave: (config: ProviderConfig) => call("provider_save", { config }),
  providerTest: (providerId: string) => call("provider_test", { providerId }),
  providerModels: (providerId: string, refresh = false) => call("provider_models", { providerId, refresh }),
  opencodeGoUsage: () => call("opencode_go_usage", none),

  secretSet: (providerId: string, value: string) => call("secret_set", { providerId, value }),
  secretDelete: (providerId: string) => call("secret_delete", { providerId }),

  settingsGet: () => call("settings_get", none),
  settingsSet: (settings: Settings) => call("settings_set", { settings }),
  sttCorrectionAdd: (correct: string, heardAs: string) => call("stt_correction_add", { correct, heardAs }),

  devicesList: () => call("devices_list", none),

  sttModelsList: () => call("stt_models_list", none),
  sttModelDownload: (modelId: string) => call("stt_model_download", { modelId }),
  sttModelDelete: (modelId: string) => call("stt_model_delete", { modelId }),

  personalSetProfile: (text: string) => call("personal_set_profile", { text }),
  personalUpload: (path: string, kind: PersonalDocKind) => call("personal_upload", { path, kind }),
  personalList: () => call("personal_list", none),
  personalDelete: (id: DocId) => call("personal_delete", { id }),

  captureTest: () => call("capture_test", none),
  overlayGet: () => call("overlay_get", none),
  overlaySet: (patch: OverlayPatch) => call("overlay_set", { patch }),
  windowOpen: (window: AppWindow) => call("window_open", { window }),

  dataWipe: (includeModels: boolean) => call("data_wipe", { includeModels }),
};

// ---------------------------------------------------------------------------------------------
// Events (SRS §5.2.2)
// ---------------------------------------------------------------------------------------------

/** Every event name and its payload. Names must match `veilr_contract::events::names`. */
export interface Events {
  "transcript://segment": TranscriptSegmentEvent;
  "audio://levels": AudioLevels;
  "state://listening": ListeningState;
  "state://session": SessionSummary | null;
  "state://overlay": OverlayState;
  "hotkey://action": HotkeyActionEvent;
  "stt://status": SttStatusEvent;
  "model://download": DownloadProgress;
  "notes://ready": NotesReadyEvent;
  "opencode_go://usage": GoUsageEvent;
  "error://user": UserError;
}

/** An event name. */
export type EventName = keyof Events;

/** Subscribe to an event. Resolves to a function that unsubscribes. */
export async function on<K extends EventName>(
  name: K,
  handler: (payload: Events[K]) => void,
): Promise<Unlisten> {
  if (!isTauri()) {
    return mockBackend.listen(name, handler);
  }
  return tauriListen<Events[K]>(name, (e) => handler(e.payload));
}

/** Typed wrappers for every event. */
export const events = {
  onTranscriptSegment: (h: (p: TranscriptSegmentEvent) => void) => on("transcript://segment", h),
  onAudioLevels: (h: (p: AudioLevels) => void) => on("audio://levels", h),
  onListeningState: (h: (p: ListeningState) => void) => on("state://listening", h),
  onSessionState: (h: (p: SessionSummary | null) => void) => on("state://session", h),
  onOverlayState: (h: (p: OverlayState) => void) => on("state://overlay", h),
  onHotkeyAction: (h: (p: HotkeyActionEvent) => void) => on("hotkey://action", h),
  onSttStatus: (h: (p: SttStatusEvent) => void) => on("stt://status", h),
  onModelDownload: (h: (p: DownloadProgress) => void) => on("model://download", h),
  onNotesReady: (h: (p: NotesReadyEvent) => void) => on("notes://ready", h),
  onGoUsage: (h: (p: GoUsageEvent) => void) => on("opencode_go://usage", h),
  onUserError: (h: (p: UserError) => void) => on("error://user", h),
};
