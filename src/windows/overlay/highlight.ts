/**
 * Code highlighting for model output (F-AI-05), with Shiki.
 *
 * Uses Shiki's JavaScript regex engine (no WebAssembly) and loads each grammar on first
 * use, so the overlay starts without paying for languages it never shows. Tokens are
 * rendered as React elements by the caller; no HTML string is ever produced (SEC-005).
 */
import { useEffect, useSyncExternalStore } from "react";
import { createHighlighterCore, type HighlighterCore, type ThemedToken } from "shiki/core";
import { createJavaScriptRegexEngine } from "shiki/engine/javascript";

/** Shiki theme used for code blocks. */
const THEME = "github-dark-default";

/** Grammars the overlay can load, by Shiki id. */
const GRAMMARS: Record<string, () => Promise<unknown>> = {
  bash: () => import("shiki/langs/bash.mjs"),
  c: () => import("shiki/langs/c.mjs"),
  cpp: () => import("shiki/langs/cpp.mjs"),
  csharp: () => import("shiki/langs/csharp.mjs"),
  css: () => import("shiki/langs/css.mjs"),
  go: () => import("shiki/langs/go.mjs"),
  html: () => import("shiki/langs/html.mjs"),
  java: () => import("shiki/langs/java.mjs"),
  javascript: () => import("shiki/langs/javascript.mjs"),
  json: () => import("shiki/langs/json.mjs"),
  jsx: () => import("shiki/langs/jsx.mjs"),
  kotlin: () => import("shiki/langs/kotlin.mjs"),
  php: () => import("shiki/langs/php.mjs"),
  powershell: () => import("shiki/langs/powershell.mjs"),
  python: () => import("shiki/langs/python.mjs"),
  ruby: () => import("shiki/langs/ruby.mjs"),
  rust: () => import("shiki/langs/rust.mjs"),
  scala: () => import("shiki/langs/scala.mjs"),
  sql: () => import("shiki/langs/sql.mjs"),
  swift: () => import("shiki/langs/swift.mjs"),
  tsx: () => import("shiki/langs/tsx.mjs"),
  typescript: () => import("shiki/langs/typescript.mjs"),
  yaml: () => import("shiki/langs/yaml.mjs"),
};

/** Common fence names that aren't Shiki ids. */
const ALIASES: Record<string, string> = {
  "c#": "csharp",
  "c++": "cpp",
  cs: "csharp",
  js: "javascript",
  kt: "kotlin",
  ps1: "powershell",
  py: "python",
  rb: "ruby",
  rs: "rust",
  sh: "bash",
  shell: "bash",
  ts: "typescript",
  yml: "yaml",
  zsh: "bash",
};

let highlighter: Promise<HighlighterCore> | null = null;
let ready: HighlighterCore | null = null;
const loaded = new Set<string>();
const loading = new Set<string>();
const listeners = new Set<() => void>();
/** Bumped whenever a grammar finishes loading, so subscribers re-render. */
let version = 0;

function getHighlighter(): Promise<HighlighterCore> {
  highlighter ??= createHighlighterCore({
    themes: [import("shiki/themes/github-dark-default.mjs")],
    langs: [],
    engine: createJavaScriptRegexEngine({ forgiving: true }),
  }).then((h) => (ready = h));
  return highlighter;
}

/** Maps a fence language (`py`, `C++`, ...) to a grammar id, or `null` if unsupported. */
export function resolveLang(lang: string | null | undefined): string | null {
  if (!lang) return null;
  const l = lang.toLowerCase();
  const id = ALIASES[l] ?? l;
  return id in GRAMMARS ? id : null;
}

function load(id: string): void {
  const grammar = GRAMMARS[id];
  if (!grammar || loaded.has(id) || loading.has(id)) return;
  loading.add(id);
  getHighlighter()
    .then((h) => h.loadLanguage(grammar() as Parameters<HighlighterCore["loadLanguage"]>[0]))
    .then(() => {
      loaded.add(id);
      version += 1;
      listeners.forEach((l) => l());
    })
    .catch(() => {
      // Highlighting is cosmetic: on failure the block stays plain text.
    })
    .finally(() => loading.delete(id));
}

/** Tokens for `code`, or `null` until the grammar has loaded (the caller shows plain text). */
export function tokenize(code: string, id: string): ThemedToken[][] | null {
  if (!ready || !loaded.has(id)) return null;
  try {
    return ready.codeToTokensBase(code, { lang: id, theme: THEME });
  } catch {
    return null;
  }
}

function subscribe(l: () => void): () => void {
  listeners.add(l);
  return () => listeners.delete(l);
}

/**
 * Starts loading the grammar for `id` (if any) and returns a number that changes when a
 * grammar finishes loading, so components re-tokenize then.
 */
export function useGrammar(id: string | null): number {
  useEffect(() => {
    if (id) load(id);
  }, [id]);
  return useSyncExternalStore(subscribe, () => version);
}
