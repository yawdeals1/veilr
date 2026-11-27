/**
 * Shiki setup shared by the highlight worker and the main-thread fallback (no React here).
 *
 * Uses Shiki's raw JavaScript engine with precompiled grammars: no WebAssembly and no regex
 * translation at run time (that cost ~80 ms on a grammar's first use). Each grammar is
 * loaded on first use, so nothing is paid for languages that never appear.
 */
import { createHighlighterCore, type HighlighterCore, type ThemedToken } from "shiki/core";
import { createJavaScriptRawEngine } from "shiki/engine/javascript";

/** Shiki theme used for code blocks. */
const THEME = "github-dark-default";

/** Lines tokenized per step. */
export const CHUNK_LINES = 80;

/** Grammars the overlay can load, by Shiki id. */
const GRAMMARS: Record<string, () => Promise<unknown>> = {
  bash: () => import("@shikijs/langs-precompiled/bash"),
  c: () => import("@shikijs/langs-precompiled/c"),
  cpp: () => import("@shikijs/langs-precompiled/cpp"),
  csharp: () => import("@shikijs/langs-precompiled/csharp"),
  css: () => import("@shikijs/langs-precompiled/css"),
  go: () => import("@shikijs/langs-precompiled/go"),
  html: () => import("@shikijs/langs-precompiled/html"),
  java: () => import("@shikijs/langs-precompiled/java"),
  javascript: () => import("@shikijs/langs-precompiled/javascript"),
  json: () => import("@shikijs/langs-precompiled/json"),
  jsx: () => import("@shikijs/langs-precompiled/jsx"),
  kotlin: () => import("@shikijs/langs-precompiled/kotlin"),
  php: () => import("@shikijs/langs-precompiled/php"),
  powershell: () => import("@shikijs/langs-precompiled/powershell"),
  python: () => import("@shikijs/langs-precompiled/python"),
  ruby: () => import("@shikijs/langs-precompiled/ruby"),
  rust: () => import("@shikijs/langs-precompiled/rust"),
  scala: () => import("@shikijs/langs-precompiled/scala"),
  sql: () => import("@shikijs/langs-precompiled/sql"),
  swift: () => import("@shikijs/langs-precompiled/swift"),
  tsx: () => import("@shikijs/langs-precompiled/tsx"),
  typescript: () => import("@shikijs/langs-precompiled/typescript"),
  yaml: () => import("@shikijs/langs-precompiled/yaml"),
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

/** Maps a fence language (`py`, `C++`, ...) to a grammar id, or `null` if unsupported. */
export function resolveLang(lang: string | null | undefined): string | null {
  if (!lang) return null;
  const l = lang.toLowerCase();
  const id = ALIASES[l] ?? l;
  return id in GRAMMARS ? id : null;
}

/** Opaque grammar state carried from one chunk to the next. */
export type GrammarState = ReturnType<HighlighterCore["getLastGrammarState"]> | undefined;

/** Loads grammars and tokenizes code a chunk at a time. */
export interface Tokenizer {
  /** Loads the grammar for `id`. Rejects if it can't. */
  load(id: string): Promise<void>;
  /** True once {@link Tokenizer.load} resolved for `id`. */
  isLoaded(id: string): boolean;
  /** Tokens for `lines`, continuing from `state`, and the state after them. */
  chunk(lines: string[], id: string, state: GrammarState): { tokens: ThemedToken[][]; state: GrammarState };
}

/** Creates a tokenizer. The highlighter itself is created on first load. */
export function createTokenizer(): Tokenizer {
  let highlighter: Promise<HighlighterCore> | null = null;
  let ready: HighlighterCore | null = null;
  const loaded = new Set<string>();
  const loading = new Map<string, Promise<void>>();

  const get = () =>
    (highlighter ??= createHighlighterCore({
      themes: [import("shiki/themes/github-dark-default.mjs")],
      langs: [],
      engine: createJavaScriptRawEngine(),
    }).then((h) => (ready = h)));

  return {
    load(id) {
      const grammar = GRAMMARS[id];
      if (!grammar) return Promise.reject(new Error(`no grammar for ${id}`));
      if (loaded.has(id)) return Promise.resolve();
      let p = loading.get(id);
      if (!p) {
        p = get()
          .then((h) => h.loadLanguage(grammar() as Parameters<HighlighterCore["loadLanguage"]>[0]))
          .then(() => void loaded.add(id))
          .finally(() => loading.delete(id));
        loading.set(id, p);
      }
      return p;
    },
    isLoaded: (id) => loaded.has(id) && ready !== null,
    chunk(lines, id, state) {
      if (!ready) throw new Error("highlighter not ready");
      const tokens = ready.codeToTokensBase(lines.join("\n"), {
        lang: id,
        theme: THEME,
        grammarState: state,
      });
      return { tokens, state: ready.getLastGrammarState(tokens) };
    },
  };
}
