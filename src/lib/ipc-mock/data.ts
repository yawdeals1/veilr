/**
 * Mock handlers for sessions, providers, secrets, settings, personal context and data wipe.
 * **Owner: Track B.**
 */
import type { ModelInfo } from "../bindings/ModelInfo";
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

let settings: Settings;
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
/** The mock starts with OpenCode Go added (no key yet), so Settings has something to show. */
const seedSettings = (): Settings => ({
  ...structuredClone(defaultSettings),
  providers: [
    {
      id: "opencode_go",
      kind: "opencode_go",
      name: "OpenCode Go",
      baseUrl: null,
      requiresKey: true,
      allowInsecureHttp: false,
    },
  ],
});
/** Provider ids with a stored key. The mock never keeps key values. */
let keys = new Set<string>();

/** Base URLs the backend fills in for OpenAI-compatible presets (`docs/providers.md`). */
const PRESET_URLS: Record<string, string> = {
  groq: "https://api.groq.com/openai/v1",
  deepseek: "https://api.deepseek.com/v1",
  cerebras: "https://api.cerebras.ai/v1",
  openrouter: "https://openrouter.ai/api/v1",
  ollama: "http://localhost:11434/v1",
  lmstudio: "http://localhost:1234/v1",
};

const GO_MODELS: ModelInfo[] = [
  { id: "glm-4.6", name: "GLM 4.6", vision: false, contextTokens: 200000, free: false },
  { id: "kimi-k2", name: "Kimi K2", vision: false, contextTokens: 256000, free: false },
  { id: "big-pickle", name: "Big Pickle Free", vision: false, contextTokens: 128000, free: true },
];
const OTHER_MODELS: ModelInfo[] = [
  { id: "mock-fast", name: "Mock Fast", vision: false, contextTokens: 32000, free: false },
  { id: "mock-smart", name: "Mock Smart", vision: true, contextTokens: 200000, free: false },
];

const providerInfo = (): ProviderInfo[] =>
  settings.providers.map((config) => ({ config, hasKey: keys.has(config.id) }));

function isLocal(url: string): boolean {
  try {
    const u = new URL(url);
    return u.protocol === "https:" || ["localhost", "127.0.0.1", "[::1]"].includes(u.hostname);
  } catch {
    return false;
  }
}

settings = seedSettings();
let docs: PersonalDoc[] = [];
let failNextSet: UserError | null = null;

/** Test hook: puts the mock back in its initial state. */
export function resetMockData(): void {
  settings = seedSettings();
  sessions = seedSessions();
  keys = new Set();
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

  providers_list: () => providerInfo(),
  provider_save: ({ config }) => {
    let next = { ...config };
    if (next.kind === "openai_compat" && !next.baseUrl?.trim()) {
      next.baseUrl = PRESET_URLS[next.id.replace(/^openai_compat:/, "")] ?? null;
    }
    if ((next.kind === "openai_compat" || next.kind === "azure") && !next.baseUrl?.trim()) {
      throw invalid(`Add a base URL for "${next.name || next.id}" before saving.`);
    }
    if (next.baseUrl && !isLocal(next.baseUrl) && !next.allowInsecureHttp) {
      throw invalid(
        "Plain HTTP is only allowed for this computer (localhost). Use https://, or confirm that you trust this network.",
      );
    }
    next = structuredClone(next);
    const others = settings.providers.filter((p) => p.id !== next.id);
    const at = settings.providers.findIndex((p) => p.id === next.id);
    settings = {
      ...settings,
      providers: at < 0 ? [...others, next] : settings.providers.map((p) => (p.id === next.id ? next : p)),
    };
    return { config: next, hasKey: keys.has(next.id) };
  },
  provider_test: ({ providerId }) => {
    const p = settings.providers.find((x) => x.id === providerId);
    if (!p) {
      return {
        ok: false,
        latencyMs: null,
        error: { code: "not_configured", message: "That provider isn't set up yet.", action: null },
      };
    }
    if (p.requiresKey && !keys.has(p.id)) {
      return {
        ok: false,
        latencyMs: 95,
        error: {
          code: "invalid_key",
          message: `${p.name} rejected the API key. Check it in Settings and paste it again.`,
          action: null,
        },
      };
    }
    return { ok: true, latencyMs: 180, error: null };
  },
  provider_models: ({ providerId, refresh }) => {
    const p = settings.providers.find((x) => x.id === providerId);
    if (!p) throw { code: "not_configured", message: "That provider isn't set up yet.", action: null };
    if (p.kind === "azure") {
      throw {
        code: "not_configured",
        message: "Azure deployments can't be listed. Type the deployment name instead.",
        action: null,
      };
    }
    // Like the real Go adapter, the list carries the user's vision marks (OCG-009).
    const base =
      p.kind === "opencode_go"
        ? GO_MODELS.map((m) => ({ ...m, vision: settings.opencodeGo.visionModels.includes(m.id) }))
        : OTHER_MODELS;
    return refresh
      ? [...base, { id: "mock-latest", name: "Mock Latest", vision: false, contextTokens: null, free: false }]
      : base;
  },
  opencode_go_usage: () => ({
    fiveHour: { used: 12, limit: 100, resetsAt: null },
    weekly: { used: 40, limit: 500, resetsAt: null },
    monthly: { used: 120, limit: 2000, resetsAt: null },
  }),

  // The mock never keeps key values, only whether one was set.
  secret_set: ({ providerId }) => {
    keys.add(providerId);
    return null;
  },
  secret_delete: ({ providerId }) => {
    keys.delete(providerId);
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
    keys = new Set();
    settings = structuredClone(defaultSettings);
    return null;
  },
};

// Browser dev only: mic and system levels at 10 Hz (AUD-006), so the Settings level meters can
// be tried without audio. Never runs under Vitest; tests emit `audio://levels` themselves.
if (import.meta.env.DEV && import.meta.env.MODE !== "test" && typeof window !== "undefined") {
  let t = 0;
  setInterval(() => {
    t += 1;
    const wave = (f: number) => Math.max(0, Math.min(1, 0.35 + 0.3 * Math.sin(t / f) + 0.15 * Math.random()));
    emit("audio://levels", { micRms: wave(3), systemRms: wave(5) });
  }, 100);
}
