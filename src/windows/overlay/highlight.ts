/**
 * Code highlighting for model output (F-AI-05), with Shiki.
 *
 * Tokenizing runs in a Web Worker (`highlight.worker.ts`), so loading and compiling a
 * grammar never blocks the panel; the main thread only draws the tokens, a chunk of lines
 * at a time (PER-009). Where workers don't exist (tests), the same code runs on the main
 * thread in one task per chunk. Tokens are rendered as React elements by the caller; no HTML
 * string is ever produced (SEC-005).
 */
import { useEffect, useSyncExternalStore } from "react";
import type { ThemedToken } from "shiki/core";
import { CHUNK_LINES, createTokenizer, resolveLang, type GrammarState, type Tokenizer } from "./shiki";

export { resolveLang };

/** Main thread → worker. */
export type Request =
  | { type: "load"; id: string }
  | { type: "run"; job: number; id: string; code: string }
  | { type: "cancel"; job: number };

/** Worker → main thread. */
export type Reply =
  | { type: "loaded"; id: string }
  | { type: "chunk"; job: number; tokens: ThemedToken[][]; last: boolean }
  | { type: "failed"; job: number };

type Progress = (chunks: ThemedToken[][][]) => void;

const listeners = new Set<() => void>();
/** Bumped whenever a grammar finishes loading, so subscribers re-render. */
let version = 0;
const loaded = new Set<string>();
const requested = new Set<string>();

function markLoaded(id: string) {
  if (loaded.has(id)) return;
  loaded.add(id);
  version += 1;
  listeners.forEach((l) => l());
}

// --- Worker path -------------------------------------------------------------------------

let worker: Worker | null | undefined;
let nextJob = 1;
const jobs = new Map<number, { chunks: ThemedToken[][][]; progress: Progress }>();

function getWorker(): Worker | null {
  if (worker !== undefined) return worker;
  try {
    worker =
      typeof Worker === "undefined"
        ? null
        : new Worker(new URL("./highlight.worker.ts", import.meta.url), { type: "module" });
  } catch {
    worker = null;
  }
  worker?.addEventListener("message", (e: MessageEvent<Reply>) => {
    const m = e.data;
    if (m.type === "loaded") return markLoaded(m.id);
    const job = jobs.get(m.job);
    if (!job) return;
    if (m.type === "failed") {
      jobs.delete(m.job);
      return;
    }
    job.chunks = [...job.chunks, m.tokens];
    if (m.last) jobs.delete(m.job);
    job.progress(job.chunks);
  });
  return worker;
}

// --- Main-thread fallback ----------------------------------------------------------------

let local: Tokenizer | null = null;

function runLocally(code: string, id: string, progress: Progress): () => void {
  const t = (local ??= createTokenizer());
  if (!t.isLoaded(id)) return () => {};
  const lines = code.split("\n");
  const chunks: ThemedToken[][][] = [];
  let state: GrammarState;
  let i = 0;
  let timer: ReturnType<typeof setTimeout> | null = null;
  const step = () => {
    try {
      const r = t.chunk(lines.slice(i, i + CHUNK_LINES), id, state);
      state = r.state;
      chunks.push(r.tokens);
    } catch {
      return;
    }
    i += CHUNK_LINES;
    progress(chunks.slice());
    if (i < lines.length) timer = setTimeout(step, 0);
  };
  timer = setTimeout(step, 0);
  return () => {
    if (timer) clearTimeout(timer);
  };
}

// --- API ---------------------------------------------------------------------------------

function load(id: string): void {
  if (requested.has(id)) return;
  requested.add(id);
  const w = getWorker();
  if (w) {
    w.postMessage({ type: "load", id } satisfies Request);
    return;
  }
  (local ??= createTokenizer()).load(id).then(
    () => markLoaded(id),
    () => {
      // Highlighting is cosmetic: on failure the block stays plain text.
    },
  );
}

/**
 * Tokenizes `code` a chunk of lines at a time. After each chunk, calls `progress` with all
 * chunks so far (earlier chunk arrays keep their identity, so a memoised renderer draws
 * only the new one). Never calls it if the grammar can't be loaded. Returns a function that
 * stops the work.
 */
export function tokenizeInChunks(code: string, id: string, progress: Progress): () => void {
  const w = getWorker();
  if (!w) return runLocally(code, id, progress);
  const job = nextJob++;
  jobs.set(job, { chunks: [], progress });
  w.postMessage({ type: "run", job, id, code } satisfies Request);
  return () => {
    if (jobs.delete(job)) w.postMessage({ type: "cancel", job } satisfies Request);
  };
}

/** True when highlighting can start for `id` right away. */
export function canHighlight(id: string): boolean {
  return getWorker() !== null || loaded.has(id);
}

function subscribe(l: () => void): () => void {
  listeners.add(l);
  return () => listeners.delete(l);
}

/**
 * Starts loading the grammar for `id` (if any) and returns a number that changes when a
 * grammar finishes loading, so components can highlight then.
 */
export function useGrammar(id: string | null): number {
  useEffect(() => {
    if (id) load(id);
  }, [id]);
  return useSyncExternalStore(subscribe, () => version);
}
