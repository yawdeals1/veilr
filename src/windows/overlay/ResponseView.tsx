import { useLayoutEffect, useRef, useState } from "react";
import { Badge, Button } from "@/components/ui";
import { copyText, MODE_LABELS } from "./labels";
import { Markdown } from "./Markdown";
import type { Exchange } from "./useAssistant";

/** Within this many pixels of the bottom counts as "at the bottom" for auto-scroll. */
const STICK_PX = 24;

/** Copy button that says "Copied" for a moment (F-AI-08). */
function CopyButton({ text }: { text: string }) {
  const [state, setState] = useState<"idle" | "copied" | "failed">("idle");
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  return (
    <Button
      variant="ghost"
      size="sm"
      disabled={!text}
      title="Copy the response (Ctrl+C when nothing is selected)"
      onClick={async () => {
        setState((await copyText(text)) ? "copied" : "failed");
        if (timer.current) clearTimeout(timer.current);
        timer.current = setTimeout(() => setState("idle"), 1500);
      }}
    >
      {state === "copied" ? "Copied" : state === "failed" ? "Couldn't copy" : "Copy"}
    </Button>
  );
}

/** Mode, tier, model, status and actions for one response (MOD-007). */
function Chrome({ ex, onCancel, onRetry }: { ex: Exchange; onCancel: () => void; onRetry?: () => void }) {
  const live = ex.state === "pending" || ex.state === "streaming";
  return (
    <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-fg-muted">
      <Badge tone="accent">{MODE_LABELS[ex.meta?.mode ?? ex.req.mode]}</Badge>
      {ex.meta && (
        <>
          <Badge>{ex.meta.tier}</Badge>
          <span className="truncate font-mono" title="Model">
            {ex.meta.model}
          </span>
        </>
      )}
      {ex.state === "pending" && <span>Starting…</span>}
      {ex.state === "cancelled" && <span>Cancelled</span>}
      <span className="flex-1" />
      {live ? (
        <Button size="sm" variant="ghost" title="Esc or Ctrl+Shift+X" onClick={onCancel}>
          Cancel
        </Button>
      ) : (
        ex.state !== "error" && <CopyButton text={ex.text} />
      )}
      {ex.state === "error" && onRetry && (
        <Button size="sm" onClick={onRetry}>
          Retry
        </Button>
      )}
    </div>
  );
}

/** Props for {@link ResponseView}. */
export interface ResponseViewProps {
  exchanges: Exchange[];
  onCancel: () => void;
  onRetry: () => void;
  /** Shown when there is nothing yet. */
  placeholder: string;
}

/**
 * The response area: the current thread's exchanges with their chrome, streaming
 * Markdown, and auto-scroll that follows the stream only while the user is at the bottom
 * (SRS A.4).
 */
export function ResponseView({ exchanges, onCancel, onRetry, placeholder }: ResponseViewProps) {
  const scroller = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const last = exchanges[exchanges.length - 1];

  // A new exchange always scrolls into view.
  const lastKey = last?.key;
  useLayoutEffect(() => {
    stick.current = true;
  }, [lastKey]);

  useLayoutEffect(() => {
    const el = scroller.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [last?.text, last?.state, lastKey]);

  return (
    <section
      ref={scroller}
      aria-label="Response"
      aria-live="polite"
      aria-busy={last?.state === "pending" || last?.state === "streaming"}
      onScroll={(e) => {
        const el = e.currentTarget;
        stick.current = el.scrollHeight - el.scrollTop - el.clientHeight <= STICK_PX;
      }}
      className="min-h-0 flex-1 overflow-y-auto pr-1"
    >
      {exchanges.length === 0 ? (
        <p className="text-sm text-fg-muted">{placeholder}</p>
      ) : (
        <div className="flex flex-col gap-3">
          {exchanges.map((ex, i) => (
            <article key={ex.key} className="flex flex-col gap-1.5" data-state={ex.state}>
              {ex.question && (
                <p className="self-end rounded-md bg-accent/15 px-2.5 py-1 text-sm">{ex.question}</p>
              )}
              <Chrome
                ex={ex}
                onCancel={onCancel}
                onRetry={i === exchanges.length - 1 ? onRetry : undefined}
              />
              {ex.text && <Markdown text={ex.text} />}
              {ex.state === "error" && ex.error && (
                <p role="alert" className="text-sm text-danger">
                  {ex.error}
                </p>
              )}
            </article>
          ))}
        </div>
      )}
    </section>
  );
}
