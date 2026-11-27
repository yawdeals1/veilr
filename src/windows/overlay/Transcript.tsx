import { useLayoutEffect, useRef, useState } from "react";
import { cn } from "@/components/ui";
import type { Channel } from "@/lib/bindings/Channel";
import type { Line } from "./useTranscript";

const LABELS: Record<Channel, string> = { you: "You", them: "Them" };

/**
 * The collapsible live transcript (PRD §7.1): You/Them labels (F-AU-03), partials muted
 * until the final replaces them (STT-008), probable echoes dimmed (STT-011).
 */
export function TranscriptView({ lines }: { lines: Line[] }) {
  const [open, setOpen] = useState(true);
  const scroller = useRef<HTMLOListElement>(null);
  const stick = useRef(true);
  const last = lines[lines.length - 1];

  useLayoutEffect(() => {
    const el = scroller.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [last?.id, last?.text, open]);

  return (
    <section
      aria-label="Transcript"
      className="flex max-h-[35%] min-h-0 flex-col border-t border-border pt-2"
    >
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
        className="flex items-center gap-1 self-start text-[11px] font-medium tracking-wide text-fg-muted uppercase hover:text-fg"
      >
        <svg aria-hidden viewBox="0 0 16 16" className={cn("size-3 transition", open && "rotate-90")}>
          <path d="M6 4l4 4-4 4" fill="none" stroke="currentColor" strokeWidth="1.6" />
        </svg>
        Transcript
      </button>
      {open && (
        <ol
          ref={scroller}
          onScroll={(e) => {
            const el = e.currentTarget;
            stick.current = el.scrollHeight - el.scrollTop - el.clientHeight <= 16;
          }}
          className="mt-1 min-h-0 flex-1 space-y-0.5 overflow-y-auto pr-1 text-xs leading-relaxed"
        >
          {lines.length === 0 && <li className="text-fg-muted">Nothing heard yet.</li>}
          {lines.map((l) => (
            <li
              key={l.id}
              data-final={l.isFinal}
              data-echo={l.isEcho || undefined}
              title={l.isEcho ? "Probably your speakers picked up by your mic" : undefined}
              className={cn(l.isEcho && "opacity-45")}
            >
              <span
                className={cn("mr-1.5 font-semibold", l.channel === "them" ? "text-accent" : "text-success")}
              >
                {LABELS[l.channel]}:
              </span>
              <span className={cn(!l.isFinal && "text-fg-muted italic")}>{l.text}</span>
            </li>
          ))}
        </ol>
      )}
    </section>
  );
}
