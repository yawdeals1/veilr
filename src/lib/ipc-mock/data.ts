/**
 * Mock handlers for sessions, providers, secrets, settings, personal context and data wipe.
 * **Owner: Track B.**
 */
import type { PersonalDoc } from "../bindings/PersonalDoc";
import type { ProviderInfo } from "../bindings/ProviderInfo";
import type { SessionSummary } from "../bindings/SessionSummary";
import type { Settings } from "../bindings/Settings";
import type { UserError } from "../bindings/UserError";
import { emit, type Handlers } from "./bus";

/** Mirrors `Settings::default()` in `crates/veilr-contract/src/settings.rs`. */
export const defaultSettings: Settings = {
  schemaVersion: 1,
  tiers: {
    fast: { provider: null, model: "", maxOutputTokens: 600, temperature: 0.4, vision: false },
    smart: { provider: null, model: "", maxOutputTokens: 2000, temperature: 0.3, vision: false },
  },
  opencodeGo: { fallbackOnLimits: true, modeNoticeShown: false, visionModels: [] },
  providers: [],
  stt: {
    engine: "whisper_local",
    localModel: "base.en-q5",
    cloudModel: null,
    language: "en",
    vadEnabled: true,
    vadSilenceMs: 700,
    threads: null,
  },
  audio: { micDeviceId: null, outputDeviceId: null, micEnabled: true, systemEnabled: true },
  overlay: {
    opacity: 0.92,
    layout: "expanded",
    fontSizePx: 14,
    theme: "dark",
    excludeSettingsFromCapture: true,
    placements: [],
  },
  hotkeys: {
    toggleOverlay: "Ctrl+\\",
    say: "Ctrl+Enter",
    assist: "Ctrl+Shift+Enter",
    ask: "Ctrl+Shift+Space",
    recap: "Ctrl+Shift+R",
    code: "Ctrl+Shift+C",
    toggleTier: "Ctrl+Shift+M",
    toggleListening: "Ctrl+Shift+L",
    toggleClickThrough: "Ctrl+Shift+T",
    cancel: "Ctrl+Shift+X",
    moveModifier: "Ctrl",
    nudgeModifier: "Ctrl+Shift",
  },
  personal: { enabled: true },
  coding: { language: "python", tier: "smart" },
  context: {
    sayWindowSec: 90,
    assistWindowSec: 120,
    askWindowSec: 120,
    fastBudgetTokens: 8000,
    smartBudgetTokens: 32000,
  },
  timeouts: { connectSec: 10, firstTokenFastSec: 30, firstTokenSmartSec: 60, idleSec: 30 },
  privacy: { attachScreenshotsToSession: false, retentionDays: null },
  launchAtStartup: false,
  onboardingComplete: false,
};

let settings: Settings = structuredClone(defaultSettings);
const seedSessions = (): SessionSummary[] => [
  {
    id: "0193a1b2-0000-7000-8000-000000000001",
    title: "Session 25 Nov 2026 14:00",
    status: "ended",
    startedAt: "2026-11-25T14:00:00Z",
    endedAt: "2026-11-25T14:42:00Z",
    durationMs: 42 * 60_000,
    sttEngine: "whisper_local",
    summaryLine: "Weekly sync: agreed to ship the beta on Friday.",
    personalContextOn: true,
  },
];
let sessions = seedSessions();
const seedProviders = (): ProviderInfo[] => [
  {
    config: {
      id: "opencode_go",
      kind: "opencode_go",
      name: "OpenCode Go",
      baseUrl: null,
      requiresKey: true,
      allowInsecureHttp: false,
    },
    hasKey: false,
  },
];
let providers = seedProviders();
let docs: PersonalDoc[] = [];
let failNextSet: UserError | null = null;

/** Test hook: puts the mock back in its initial state. */
export function resetMockData(): void {
  settings = structuredClone(defaultSettings);
  sessions = seedSessions();
  providers = seedProviders();
  docs = [];
  failNextSet = null;
}

/**
 * Test and dev hook: the next `settings_set` fails with `error`, as the Core does when
 * Windows refuses to register a hotkey (HKY-002).
 */
export function failNextSettingsSet(error: UserError): void {
  failNextSet = error;
}

const invalid = (message: string): UserError => ({ code: "internal", message, action: null });

/** The checks `SettingsService::set` makes (`crates/veilr-store/src/settings.rs`), same messages. */
function validate(s: Settings): UserError | null {
  if (s.overlay.opacity < 0.4 || s.overlay.opacity > 1)
    return invalid("Opacity must be between 40% and 100%.");
  if (s.overlay.fontSizePx < 12 || s.overlay.fontSizePx > 20)
    return invalid("Font size must be between 12 and 20 px.");
  if (s.stt.vadSilenceMs < 300 || s.stt.vadSilenceMs > 2000)
    return invalid("The pause before a sentence ends must be between 300 and 2000 ms.");
  if (s.stt.threads === 0) return invalid("Transcription needs at least 1 thread.");
  for (const [name, t] of [
    ["Fast", s.tiers.fast],
    ["Smart", s.tiers.smart],
  ] as const) {
    if (t.temperature < 0 || t.temperature > 2)
      return invalid(`${name} tier temperature must be between 0 and 2.`);
    if (t.maxOutputTokens <= 0) return invalid(`${name} tier needs a maximum answer length above 0 tokens.`);
  }
  const c = s.context;
  if ([c.sayWindowSec, c.assistWindowSec, c.askWindowSec].includes(0))
    return invalid("Context windows must be at least 1 second.");
  if (c.fastBudgetTokens === 0 || c.smartBudgetTokens === 0) return invalid("Token budgets must be above 0.");
  const t = s.timeouts;
  if ([t.connectSec, t.firstTokenFastSec, t.firstTokenSmartSec, t.idleSec].includes(0))
    return invalid("Timeouts must be at least 1 second.");
  if (s.privacy.retentionDays === 0)
    return invalid('Keep sessions for at least 1 day, or choose "Keep forever".');
  const hk = s.hotkeys;
  const seen = new Set<string>();
  for (const a of [
    hk.toggleOverlay,
    hk.say,
    hk.assist,
    hk.ask,
    hk.recap,
    hk.code,
    hk.toggleTier,
    hk.toggleListening,
    hk.toggleClickThrough,
    hk.cancel,
  ]) {
    const key = a.trim().toLowerCase();
    if (!key) continue;
    if (seen.has(key))
      return invalid(`The hotkey ${a} is used for two actions. Pick a different one for one of them.`);
    seen.add(key);
  }
  return null;
}

const notFound = () => ({ code: "storage", message: "That session no longer exists.", action: null });
const now = () => new Date().toISOString();

export const dataHandlers: Handlers = {
  session_start: ({ title }) => {
    const active = sessions.find((s) => s.status === "active");
    if (active) return active;
    const s: SessionSummary = {
      id: crypto.randomUUID(),
      title: title ?? `Session ${new Date().toLocaleString()}`,
      status: "active",
      startedAt: now(),
      endedAt: null,
      durationMs: 0,
      sttEngine: settings.stt.engine,
      summaryLine: null,
      personalContextOn: settings.personal.enabled,
    };
    sessions = [s, ...sessions];
    emit("state://session", s);
    return s;
  },
  session_end: ({ id }) => {
    const s = sessions.find((x) => x.id === id);
    if (!s) throw notFound();
    s.status = "ended";
    s.endedAt = now();
    emit("state://session", null);
    setTimeout(() => emit("notes://ready", { sessionId: id }), 800);
    return s;
  },
  session_active: () => sessions.find((s) => s.status === "active") ?? null,
  session_list: ({ query, limit, offset }) =>
    sessions
      .filter((s) => !query || s.title.toLowerCase().includes(query.toLowerCase()))
      .slice(offset, offset + limit),
  session_get: ({ id }) => {
    const s = sessions.find((x) => x.id === id);
    if (!s) throw notFound();
    return { summary: s, segments: [], exchanges: [], notes: null };
  },
  session_rename: ({ id, title }) => {
    const s = sessions.find((x) => x.id === id);
    if (!s) throw notFound();
    s.title = title;
    return null;
  },
  session_delete: ({ id }) => {
    sessions = sessions.filter((s) => s.id !== id);
    return null;
  },
  session_export: ({ id, opts }) => opts.path ?? `${id}.${opts.format === "text" ? "txt" : "md"}`,
  session_pending_recovery: () => [],
  session_resolve_recovery: () => null,

  providers_list: () => providers,
  provider_save: ({ config }) => {
    const existing = providers.find((p) => p.config.id === config.id);
    const info: ProviderInfo = { config, hasKey: existing?.hasKey ?? false };
    providers = [...providers.filter((p) => p.config.id !== config.id), info];
    return info;
  },
  provider_test: ({ providerId }) =>
    providers.some((p) => p.config.id === providerId)
      ? { ok: true, latencyMs: 180, error: null }
      : {
          ok: false,
          latencyMs: null,
          error: { code: "not_configured", message: "That provider isn't set up yet.", action: null },
        },
  provider_models: () => [
    { id: "mock-fast", name: "Mock Fast", vision: false, contextTokens: 32000, free: false },
    { id: "mock-smart", name: "Mock Smart", vision: true, contextTokens: 200000, free: false },
  ],
  opencode_go_usage: () => ({
    fiveHour: { used: 12, limit: 100, resetsAt: null },
    weekly: { used: 40, limit: 500, resetsAt: null },
    monthly: { used: 120, limit: 2000, resetsAt: null },
  }),

  // The mock never keeps key values, only whether one was set.
  secret_set: ({ providerId }) => {
    providers = providers.map((p) => (p.config.id === providerId ? { ...p, hasKey: true } : p));
    return null;
  },
  secret_delete: ({ providerId }) => {
    providers = providers.map((p) => (p.config.id === providerId ? { ...p, hasKey: false } : p));
    return null;
  },

  settings_get: () => settings,
  settings_set: ({ settings: next }) => {
    if (failNextSet) {
      const e = failNextSet;
      failNextSet = null;
      throw e;
    }
    const error = validate(next);
    if (error) throw error;
    settings = structuredClone(next);
    return settings;
  },

  personal_set_profile: ({ text }) => {
    docs = [
      ...docs.filter((d) => d.kind !== "profile"),
      {
        id: crypto.randomUUID(),
        kind: "profile",
        name: "About me",
        charCount: text.length,
        createdAt: now(),
      },
    ];
    return docs;
  },
  personal_upload: ({ path, kind }) => {
    const name = path.split(/[\\/]/).pop() ?? path;
    docs = [...docs, { id: crypto.randomUUID(), kind, name, charCount: 2400, createdAt: now() }];
    return docs;
  },
  personal_list: () => docs,
  personal_delete: ({ id }) => {
    docs = docs.filter((d) => d.id !== id);
    return docs;
  },

  data_wipe: () => {
    sessions = [];
    docs = [];
    settings = structuredClone(defaultSettings);
    return null;
  },
};
