import type { Settings } from "@/lib/bindings/Settings";
// Mirrors `Settings::default()`; the mock is bundled with every window anyway (ipc.ts).
import { defaultSettings } from "@/lib/ipc-mock/data";

/** Marks a Veilr settings export. */
export const EXPORT_KIND = "veilr-settings";

/** The exported file (SET-005). Settings never hold keys; keys stay in Credential Manager. */
export interface SettingsExport {
  kind: typeof EXPORT_KIND;
  exportedAt: string;
  settings: Settings;
}

/**
 * Strings that look like API keys or auth headers. Settings have no key fields, but a key
 * pasted into the wrong box (a model id, a base URL) must not leave the machine in a file.
 */
const KEY_PATTERNS = [
  /\bsk-[A-Za-z0-9_-]{6,}/,
  /\bsk-ant-[A-Za-z0-9_-]+/,
  /\bAIza[0-9A-Za-z_-]{20,}/,
  /\bgsk_[A-Za-z0-9]{10,}/,
  /\bxai-[A-Za-z0-9]{10,}/,
  /\bBearer\s+\S+/i,
  /[?&](api[-_]?key|key|token|access_token)=[^&\s]+/i,
  // A long run of letters and digits with no spaces or punctuation besides - and _ is
  // almost certainly a token, not a model id or URL.
  /^[A-Za-z0-9_-]{40,}$/,
];

/** True when `value` looks like key material. */
export function looksLikeKey(value: string): boolean {
  return KEY_PATTERNS.some((p) => p.test(value));
}

/** Deep copy of `value` with every key-like string replaced by an empty string. */
function scrub<T>(value: T): T {
  if (typeof value === "string") return (looksLikeKey(value) ? "" : value) as T;
  if (Array.isArray(value)) return value.map(scrub) as T;
  if (value && typeof value === "object") {
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, scrub(v)])) as T;
  }
  return value;
}

/** The JSON text of an export of `settings`, with no key material. */
export function exportSettings(settings: Settings, now = new Date()): string {
  const doc: SettingsExport = { kind: EXPORT_KIND, exportedAt: now.toISOString(), settings: scrub(settings) };
  return `${JSON.stringify(doc, null, 2)}\n`;
}

/** Fills fields missing from `input` with `base`, keeping only fields `base` knows. */
function fill<T>(base: T, input: unknown): T {
  if (Array.isArray(base)) {
    // Lists (providers, placements, vision models) are taken as they are; `settings_set`
    // checks their entries.
    if (input === undefined) return structuredClone(base);
    if (!Array.isArray(input)) throw new Error("wrong type");
    return input as T;
  }
  if (base === null || typeof base !== "object") {
    if (input === undefined) return base;
    // Nullable fields (`provider`, `retentionDays`, ...) default to null; any JSON value is accepted
    // there and the backend validates it. Otherwise the type must match.
    if (base === null || typeof input === typeof base) return input as T;
    throw new Error("wrong type");
  }
  if (input === undefined || input === null) return structuredClone(base);
  if (typeof input !== "object" || Array.isArray(input)) throw new Error("wrong type");
  const src = input as Record<string, unknown>;
  const out: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(base as Record<string, unknown>)) {
    out[k] = fill(v, src[k]);
  }
  // Optional fields absent from the defaults object (for example `hotkeys.queueShot`).
  for (const [k, v] of Object.entries(src)) {
    if (!(k in out) && (v === null || typeof v === "string")) out[k] = v;
  }
  return out as T;
}

/** Result of reading an import file. */
export type ImportResult = { ok: true; settings: Settings } | { ok: false; error: string };

/**
 * Reads an export file and returns full settings to save. Missing fields get defaults,
 * unknown fields are dropped, and `onboardingComplete` keeps the current value. Key-like
 * strings are dropped too, so an edited file can't smuggle a key into settings.
 */
export function importSettings(text: string, current: Settings): ImportResult {
  let doc: unknown;
  try {
    doc = JSON.parse(text);
  } catch {
    return { ok: false, error: "This file isn't valid JSON. Pick a file exported from Veilr settings." };
  }
  const wrapped = doc && typeof doc === "object" && (doc as { kind?: unknown }).kind === EXPORT_KIND;
  const raw = wrapped ? (doc as { settings?: unknown }).settings : doc;
  if (
    !raw ||
    typeof raw !== "object" ||
    typeof (raw as { schemaVersion?: unknown }).schemaVersion !== "number"
  ) {
    return { ok: false, error: "This file doesn't contain Veilr settings." };
  }
  if ((raw as Settings).schemaVersion > defaultSettings.schemaVersion) {
    return {
      ok: false,
      error: "These settings come from a newer version of Veilr. Update Veilr, then try again.",
    };
  }
  try {
    const settings = scrub(fill(defaultSettings, raw));
    settings.schemaVersion = defaultSettings.schemaVersion;
    settings.onboardingComplete = current.onboardingComplete;
    return { ok: true, settings };
  } catch {
    return {
      ok: false,
      error: "Some settings in this file have the wrong format. Export them again from Veilr.",
    };
  }
}
