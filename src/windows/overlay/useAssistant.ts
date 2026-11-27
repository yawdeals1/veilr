import { useCallback, useEffect, useRef, useState } from "react";
import { asUserError, ipc } from "@/lib/ipc";
import type { AiRunRequest } from "@/lib/bindings/AiRunRequest";
import type { Mode } from "@/lib/bindings/Mode";
import type { RequestId } from "@/lib/bindings/RequestId";
import type { ResponseEvent } from "@/lib/bindings/ResponseEvent";
import type { ThreadId } from "@/lib/bindings/ThreadId";
import type { Tier } from "@/lib/bindings/Tier";
import { useStreamBuffer } from "./useStreamBuffer";

/** Where an exchange is in its life. */
export type ExchangeState = "pending" | "streaming" | "done" | "cancelled" | "error";

/** Mode, tier and model of a response, from its `started` event (MOD-007). */
export interface ResponseMeta {
  mode: Mode;
  tier: Tier;
  model: string;
}

/** One request and its response, as shown in the panel. */
export interface Exchange {
  /** Stable React key. */
  key: number;
  /** The request, kept for Retry. */
  req: AiRunRequest;
  /** What the user typed (Ask, follow-up), shown above the answer. */
  question: string | null;
  /** Known once the request has started. */
  meta: ResponseMeta | null;
  /** Response text. For the running exchange this is the live, frame-batched text. */
  text: string;
  state: ExchangeState;
  /** Plain-English error, when `state` is `error`. */
  error: string | null;
}

/** What {@link useAssistant} returns. */
export interface Assistant {
  /** The current thread's exchanges, oldest first. */
  exchanges: Exchange[];
  /** Thread of the current conversation, for follow-ups (MOD-006). */
  threadId: ThreadId | null;
  /** True while a request is pending or streaming. */
  running: boolean;
  /** Starts a new conversation with `req`, replacing the current one (LLM-005). */
  run: (req: AiRunRequest) => void;
  /** Continues the current thread with `text` (MOD-006). No-op without a thread. */
  followUp: (text: string) => void;
  /** Stops the running request (F-AI-07). The panel stops updating at once. */
  cancel: () => void;
  /** Runs the last, failed request again (LLM-007). */
  retry: () => void;
}

const isLive = (s: ExchangeState) => s === "pending" || s === "streaming";

/**
 * Runs AI requests for the panel and tracks their responses.
 *
 * Every request gets a generation number; events from a request that was cancelled or
 * replaced are dropped, so a stale stream can never write into the panel. A cancelled or
 * replaced request that only now reports `started` is cancelled in the Core too.
 */
export function useAssistant(): Assistant {
  const { text: streamText, append, flushNow, reset } = useStreamBuffer();
  const [exchanges, setExchanges] = useState<Exchange[]>([]);
  const [threadId, setThreadId] = useState<ThreadId | null>(null);
  const generation = useRef(0);
  const requestId = useRef<RequestId | null>(null);
  /** True while the last exchange is pending or streaming. */
  const live = useRef(false);
  const nextKey = useRef(0);
  const threadRef = useRef<ThreadId | null>(null);

  const patchLast = useCallback((patch: Partial<Exchange>) => {
    setExchanges((xs) => {
      const last = xs[xs.length - 1];
      return last ? [...xs.slice(0, -1), { ...last, ...patch }] : xs;
    });
  }, []);

  /** Ends the live exchange of generation `gen`, if it is still the current one. */
  const finish = useCallback(
    (gen: number, state: ExchangeState, error: string | null = null) => {
      if (gen !== generation.current || !live.current) return;
      generation.current += 1;
      live.current = false;
      requestId.current = null;
      const text = flushNow();
      patchLast({ state, error, text });
      reset();
    },
    [flushNow, patchLast, reset],
  );

  /** Opens a new exchange for `req` and returns its generation. Stops the live one first. */
  const begin = useCallback(
    (req: AiRunRequest, keep: "none" | "all" | "all-but-last"): number => {
      // LLM-005: one request per panel. Stop the live one before starting another.
      const prev = requestId.current;
      if (prev) void ipc.aiCancel(prev).catch(() => {});
      const gen = ++generation.current;
      live.current = true;
      requestId.current = null;
      reset();
      const ex: Exchange = {
        key: nextKey.current++,
        req,
        question: req.text ?? null,
        meta: null,
        text: "",
        state: "pending",
        error: null,
      };
      setExchanges((xs) => {
        const kept = keep === "none" ? [] : keep === "all" ? xs : xs.slice(0, -1);
        // A request that was still live is shown as cancelled, not left spinning.
        return [...kept.map((x) => (isLive(x.state) ? { ...x, state: "cancelled" as const } : x)), ex];
      });
      if (keep === "none") {
        threadRef.current = null;
        setThreadId(null);
      }
      return gen;
    },
    [reset],
  );

  /** Applies one response event to the exchange of generation `gen`. */
  const handle = useCallback(
    (gen: number, ev: ResponseEvent) => {
      switch (ev.type) {
        case "started":
          requestId.current = ev.requestId;
          threadRef.current = ev.threadId;
          setThreadId(ev.threadId);
          patchLast({ state: "streaming", meta: { mode: ev.mode, tier: ev.tier, model: ev.model } });
          break;
        case "delta":
          append(ev.text);
          break;
        case "done":
          finish(gen, "done");
          break;
        case "cancelled":
          finish(gen, "cancelled");
          break;
        case "error":
          finish(gen, "error", ev.message);
          break;
        case "usage":
          break;
      }
    },
    [append, finish, patchLast],
  );

  const start = useCallback(
    (req: AiRunRequest, keep: "none" | "all" | "all-but-last") => {
      const gen = begin(req, keep);
      ipc
        .aiRun(req, (ev) => {
          if (gen !== generation.current) {
            if (ev.type === "started") void ipc.aiCancel(ev.requestId).catch(() => {});
            return;
          }
          handle(gen, ev);
        })
        .then(({ requestId: id }) => {
          if (gen === generation.current && !requestId.current) requestId.current = id;
        })
        .catch((e) => finish(gen, "error", asUserError(e).message));
    },
    [begin, finish, handle],
  );

  /**
   * Requests the Core starts from a hotkey (HKY-003) arrive on the attached channel. A
   * `started` there opens a new conversation, replacing whatever the panel showed; the
   * rest of that stream is applied while it is still the panel's current request.
   */
  const attachedGen = useRef<number | null>(null);
  const onAttached = useCallback(
    (ev: ResponseEvent) => {
      if (ev.type === "started") {
        // The Core already replaced its previous request; don't cancel the new one.
        requestId.current = null;
        attachedGen.current = begin({ mode: ev.mode, tier: ev.tier }, "none");
      }
      const gen = attachedGen.current;
      if (gen === null || gen !== generation.current) return;
      handle(gen, ev);
    },
    [begin, handle],
  );
  useEffect(() => {
    let alive = true;
    void ipc.aiAttach((ev) => alive && onAttached(ev)).catch(() => {});
    return () => {
      alive = false;
    };
  }, [onAttached]);

  const run = useCallback((req: AiRunRequest) => start(req, "none"), [start]);

  const followUp = useCallback(
    (text: string) => {
      const thread = threadRef.current;
      if (!thread) return;
      start({ mode: "follow_up", text, threadId: thread }, "all");
    },
    [start],
  );

  const cancel = useCallback(() => {
    if (!live.current) return;
    const id = requestId.current;
    // Stop showing text at once, whatever the Core takes to wind down (F-AI-07).
    finish(generation.current, "cancelled");
    if (id) void ipc.aiCancel(id).catch(() => {});
  }, [finish]);

  const retry = useCallback(() => {
    const last = exchanges[exchanges.length - 1];
    if (last?.state === "error") start(last.req, exchanges.length > 1 ? "all-but-last" : "none");
  }, [exchanges, start]);

  // Leaving the panel stops the request it started.
  useEffect(
    () => () => {
      generation.current += 1;
      if (requestId.current) void ipc.aiCancel(requestId.current).catch(() => {});
    },
    [],
  );

  const shown = exchanges.map((x, i) =>
    i === exchanges.length - 1 && isLive(x.state) ? { ...x, text: streamText } : x,
  );
  const running = shown.some((x) => isLive(x.state));
  return { exchanges: shown, threadId, running, run, followUp, cancel, retry };
}
