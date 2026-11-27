/**
 * Highlight worker: loads grammars and tokenizes code off the main thread, so a grammar's
 * first use (regex compilation, tens of ms) never costs the panel a frame (PER-009).
 * Receives {@link Request}s and answers with {@link Reply}s; tokens are plain data.
 */
import { CHUNK_LINES, createTokenizer, type GrammarState } from "./shiki";
import type { Reply, Request } from "./highlight";

/** The worker global, typed without pulling the WebWorker lib into the DOM project. */
const scope = self as unknown as {
  postMessage(r: Reply): void;
  onmessage: ((e: MessageEvent<Request>) => void) | null;
};

const tokenizer = createTokenizer();
const cancelled = new Set<number>();
const post = (r: Reply) => scope.postMessage(r);
const yieldToMessages = () => new Promise((r) => setTimeout(r, 0));

async function run(job: number, id: string, code: string) {
  try {
    await tokenizer.load(id);
    const lines = code.split("\n");
    let state: GrammarState;
    for (let i = 0; i < lines.length; i += CHUNK_LINES) {
      // Let a cancel for this job arrive between chunks.
      if (i > 0) await yieldToMessages();
      if (cancelled.delete(job)) return;
      const r = tokenizer.chunk(lines.slice(i, i + CHUNK_LINES), id, state);
      state = r.state;
      post({ type: "chunk", job, tokens: r.tokens, last: i + CHUNK_LINES >= lines.length });
    }
  } catch {
    post({ type: "failed", job });
  } finally {
    cancelled.delete(job);
  }
}

scope.onmessage = (e) => {
  const m = e.data;
  if (m.type === "load") {
    tokenizer.load(m.id).then(
      () => post({ type: "loaded", id: m.id }),
      () => {},
    );
  } else if (m.type === "run") {
    void run(m.job, m.id, m.code);
  } else {
    cancelled.add(m.job);
  }
};
