import type { ProviderConfig } from "@/lib/bindings/ProviderConfig";
import type { ProviderKind } from "@/lib/bindings/ProviderKind";

/** A provider the "Add provider" form offers (F-PR-01). Ids match `docs/providers.md`. */
export interface ProviderPreset {
  /** Preset key for the picker. */
  key: string;
  /** Provider id saved in settings; `null` for a custom endpoint (built from its name). */
  id: string | null;
  kind: ProviderKind;
  name: string;
  /** Needs an API key. */
  requiresKey: boolean;
  /** How the base URL is handled: hidden (fixed by the adapter), editable with a default, or required. */
  baseUrl: { mode: "fixed" } | { mode: "default"; value: string } | { mode: "required"; placeholder: string };
  /** Where to get a key, shown as a hint. */
  keyHint?: string;
}

/** Providers in the order the picker lists them. */
export const PRESETS: readonly ProviderPreset[] = [
  {
    key: "opencode_go",
    id: "opencode_go",
    kind: "opencode_go",
    name: "OpenCode Go",
    requiresKey: true,
    baseUrl: { mode: "fixed" },
    keyHint: "One Go key gives access to the whole Go model list.",
  },
  {
    key: "openai",
    id: "openai",
    kind: "openai",
    name: "OpenAI",
    requiresKey: true,
    baseUrl: { mode: "fixed" },
  },
  {
    key: "anthropic",
    id: "anthropic",
    kind: "anthropic",
    name: "Anthropic",
    requiresKey: true,
    baseUrl: { mode: "fixed" },
  },
  {
    key: "gemini",
    id: "gemini",
    kind: "gemini",
    name: "Google Gemini",
    requiresKey: true,
    baseUrl: { mode: "fixed" },
  },
  {
    key: "groq",
    id: "openai_compat:groq",
    kind: "openai_compat",
    name: "Groq",
    requiresKey: true,
    baseUrl: { mode: "fixed" },
  },
  {
    key: "deepseek",
    id: "openai_compat:deepseek",
    kind: "openai_compat",
    name: "DeepSeek",
    requiresKey: true,
    baseUrl: { mode: "fixed" },
  },
  {
    key: "cerebras",
    id: "openai_compat:cerebras",
    kind: "openai_compat",
    name: "Cerebras",
    requiresKey: true,
    baseUrl: { mode: "fixed" },
  },
  {
    key: "openrouter",
    id: "openai_compat:openrouter",
    kind: "openai_compat",
    name: "OpenRouter",
    requiresKey: true,
    baseUrl: { mode: "fixed" },
  },
  {
    key: "azure",
    id: "azure",
    kind: "azure",
    name: "Azure AI Foundry",
    requiresKey: true,
    baseUrl: { mode: "required", placeholder: "https://<resource>.openai.azure.com" },
  },
  {
    key: "ollama",
    id: "openai_compat:ollama",
    kind: "openai_compat",
    name: "Ollama (local)",
    requiresKey: false,
    baseUrl: { mode: "default", value: "http://localhost:11434/v1" },
  },
  {
    key: "lmstudio",
    id: "openai_compat:lmstudio",
    kind: "openai_compat",
    name: "LM Studio (local)",
    requiresKey: false,
    baseUrl: { mode: "default", value: "http://localhost:1234/v1" },
  },
  {
    key: "custom",
    id: null,
    kind: "openai_compat",
    name: "Other OpenAI-compatible endpoint",
    requiresKey: true,
    baseUrl: { mode: "required", placeholder: "https://example.com/v1" },
  },
];

/** Turns a display name into the `<name>` part of `openai_compat:<name>`. */
export function slug(name: string): string {
  return name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
}

/**
 * True when `url` is plain HTTP to a host other than this machine, which SEC-007 allows only
 * after the user confirms. Unparseable URLs return false (the backend rejects them).
 */
export function needsInsecureConfirm(url: string): boolean {
  let u: URL;
  try {
    u = new URL(url.trim());
  } catch {
    return false;
  }
  if (u.protocol !== "http:") return false;
  return !["localhost", "127.0.0.1", "[::1]"].includes(u.hostname);
}

/** True when `url` is an absolute http(s) URL. */
export function isHttpUrl(url: string): boolean {
  try {
    const u = new URL(url.trim());
    return u.protocol === "http:" || u.protocol === "https:";
  } catch {
    return false;
  }
}

/** Builds the config to save from the form's values. */
export function buildConfig(
  preset: ProviderPreset,
  form: { name: string; baseUrl: string; allowInsecureHttp: boolean; requiresKey: boolean },
): ProviderConfig {
  const custom = preset.id === null;
  const name = custom ? form.name.trim() : preset.name;
  const baseUrl = preset.baseUrl.mode === "fixed" ? null : form.baseUrl.trim() || null;
  return {
    id: preset.id ?? `openai_compat:${slug(name)}`,
    kind: preset.kind,
    name,
    baseUrl,
    requiresKey: custom ? form.requiresKey : preset.requiresKey,
    allowInsecureHttp: baseUrl !== null && needsInsecureConfirm(baseUrl) && form.allowInsecureHttp,
  };
}
