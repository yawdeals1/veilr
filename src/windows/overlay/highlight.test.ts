import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ThemedToken } from "shiki/core";
import type { Reply, Request } from "./highlight";

/** Stands in for the highlight worker: records requests, lets the test send replies. */
class FakeWorker {
  static last: FakeWorker | null = null;
  sent: Request[] = [];
  private listeners: ((e: MessageEvent<Reply>) => void)[] = [];
  constructor() {
    FakeWorker.last = this;
  }
  postMessage(m: Request) {
    this.sent.push(m);
  }
  addEventListener(_: "message", l: (e: MessageEvent<Reply>) => void) {
    this.listeners.push(l);
  }
  reply(r: Reply) {
    this.listeners.forEach((l) => l({ data: r } as MessageEvent<Reply>));
  }
}

const tok = (content: string): ThemedToken[][] => [[{ content, offset: 0, color: "#fff" }]];

describe("highlight worker protocol (PER-009)", () => {
  beforeEach(() => {
    vi.resetModules();
    vi.stubGlobal("Worker", FakeWorker);
  });
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("streams chunks from the worker, keeping earlier chunks' identity", async () => {
    const { tokenizeInChunks, canHighlight } = await import("./highlight");
    expect(canHighlight("python")).toBe(true);
    const progress = vi.fn();
    tokenizeInChunks("a\nb", "python", progress);
    const w = FakeWorker.last;
    const run = w?.sent[0];
    expect(run).toMatchObject({ type: "run", id: "python", code: "a\nb" });
    const job = run?.type === "run" ? run.job : -1;

    const first = tok("a");
    w?.reply({ type: "chunk", job, tokens: first, last: false });
    w?.reply({ type: "chunk", job, tokens: tok("b"), last: true });
    expect(progress).toHaveBeenCalledTimes(2);
    const [chunks] = progress.mock.calls[1] ?? [];
    expect(chunks).toHaveLength(2);
    expect(chunks[0]).toBe(first);

    // Replies for a finished job are ignored.
    w?.reply({ type: "chunk", job, tokens: tok("late"), last: true });
    expect(progress).toHaveBeenCalledTimes(2);
  });

  it("cancels a running job in the worker and drops its later replies", async () => {
    const { tokenizeInChunks } = await import("./highlight");
    const progress = vi.fn();
    const stop = tokenizeInChunks("x", "rust", progress);
    const w = FakeWorker.last;
    const run = w?.sent[0];
    const job = run?.type === "run" ? run.job : -1;
    stop();
    expect(w?.sent[1]).toEqual({ type: "cancel", job });
    w?.reply({ type: "chunk", job, tokens: tok("x"), last: true });
    expect(progress).not.toHaveBeenCalled();
  });

  it("a failed job ends quietly (the block stays plain)", async () => {
    const { tokenizeInChunks } = await import("./highlight");
    const progress = vi.fn();
    tokenizeInChunks("x", "go", progress);
    const w = FakeWorker.last;
    const run = w?.sent[0];
    const job = run?.type === "run" ? run.job : -1;
    w?.reply({ type: "failed", job });
    w?.reply({ type: "chunk", job, tokens: tok("x"), last: true });
    expect(progress).not.toHaveBeenCalled();
  });
});
