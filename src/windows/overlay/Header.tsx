import type { ReactNode } from "react";
import { Badge, Button, cn } from "@/components/ui";
import type { ChannelState } from "@/lib/bindings/ChannelState";
import type { GoUsageEvent } from "@/lib/bindings/GoUsageEvent";
import type { ListeningState } from "@/lib/bindings/ListeningState";
import type { OverlayState } from "@/lib/bindings/OverlayState";
import type { SessionSummary } from "@/lib/bindings/SessionSummary";
import type { Tier } from "@/lib/bindings/Tier";

import { goPercent, isListening, isOpen } from "./labels";

const DOT: Record<ChannelState, string> = {
  listening: "bg-success",
  paused: "bg-warning",
  off: "bg-fg-muted/40",
  disconnected: "bg-danger",
};

const CHANNEL_HINT: Record<ChannelState, string> = {
  listening: "Listening",
  paused: "Paused. Nothing is sent for transcription. Press Ctrl+Shift+L to resume.",
  off: "Off",
  disconnected: "Disconnected. Reconnect the device; Veilr picks it up again on its own.",
};

/** One channel's state: a dot, and the words when the device is gone (REL-002). */
function ChannelChip({ who, state }: { who: string; state: ChannelState }) {
  if (state === "disconnected") {
    return (
      <Badge tone="danger" title={CHANNEL_HINT[state]}>
        {who}: disconnected
      </Badge>
    );
  }
  return (
    <span
      className="inline-flex items-center gap-1 text-[11px] text-fg-muted"
      title={`${who}: ${CHANNEL_HINT[state]}`}
    >
      <span aria-hidden className={cn("size-1.5 rounded-full", DOT[state])} />
      {who}
      <span className="sr-only">: {state}</span>
    </span>
  );
}

/** Listening state overall and per channel (USA-004, AUD-007, F-AU-08). */
function ListeningIndicator({ state }: { state: ListeningState }) {
  return (
    <span className="inline-flex items-center gap-1.5">
      {isListening(state) ? (
        <Badge tone="success">listening</Badge>
      ) : isOpen(state) ? (
        <Badge tone="warning" title="Nothing is sent for transcription. Press Ctrl+Shift+L to resume.">
          paused
        </Badge>
      ) : (
        <Badge title="Start a session to listen.">not listening</Badge>
      )}
      <ChannelChip who="You" state={state.mic} />
      <ChannelChip who="Them" state={state.system} />
    </span>
  );
}

/** The active tier as a two-state readout, toggled with Ctrl+Shift+M (LLM-006). */
function TierIndicator({ tier }: { tier: Tier }) {
  return (
    <span
      className="inline-flex overflow-hidden rounded-full border border-border text-[11px]"
      title="Model tier. Press Ctrl+Shift+M to switch."
    >
      {(["fast", "smart"] as const).map((t) => (
        <span
          key={t}
          aria-current={t === tier || undefined}
          className={cn(
            "px-1.5 py-px capitalize",
            t === tier ? "bg-accent/25 text-accent" : "text-fg-muted/70",
          )}
        >
          {t}
        </span>
      ))}
    </span>
  );
}

function IconButton({
  label,
  onClick,
  children,
}: {
  label: string;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <Button variant="ghost" size="sm" aria-label={label} title={label} onClick={onClick} className="px-1.5">
      <svg
        aria-hidden
        viewBox="0 0 16 16"
        className="size-3.5"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.4"
      >
        {children}
      </svg>
    </Button>
  );
}

/** Props for {@link Header}. */
export interface HeaderProps {
  overlay: OverlayState | null;
  listening: ListeningState | null;
  session: SessionSummary | null;
  goUsage: GoUsageEvent | null;
  onToggleListening: () => void;
  onToggleLayout: () => void;
  onOpenSettings: () => void;
  onOpenLibrary: () => void;
}

/**
 * Panel header (PRD §7.1, §7.4): listening per channel, session, tier and click-through
 * are always visible (USA-004), plus the OpenCode Go usage badge when Go reports usage.
 * The bar doubles as the drag handle.
 */
export function Header({
  overlay,
  listening,
  session,
  goUsage,
  onToggleListening,
  onToggleLayout,
  onOpenSettings,
  onOpenLibrary,
}: HeaderProps) {
  const compact = overlay?.layout === "compact";
  const go = goUsage ? goPercent(goUsage) : null;
  return (
    <header data-tauri-drag-region className="flex cursor-move items-start gap-2 select-none">
      {/* Status wraps onto more lines in a narrow panel; the controls stay top right. */}
      <div data-tauri-drag-region className="flex min-w-0 flex-1 flex-wrap items-center gap-x-2 gap-y-1 py-1">
        <span data-tauri-drag-region className="text-sm font-semibold">
          Veilr
        </span>
        {listening && <ListeningIndicator state={listening} />}
        {session ? (
          <Badge tone="success" title={session.title}>
            session
          </Badge>
        ) : (
          <Badge title="No session is running. Start one from the tray.">no session</Badge>
        )}
        {overlay && <TierIndicator tier={overlay.tier} />}
        {overlay?.clickThrough && (
          <Badge tone="warning" title="Clicks pass through the panel. Press Ctrl+Shift+T to turn this off.">
            click-through
          </Badge>
        )}
        {go !== null && goUsage && (
          <Badge
            tone={goUsage.warning ? "warning" : "neutral"}
            title="OpenCode Go allowance used (highest window)"
          >
            Go {go}%
          </Badge>
        )}
      </div>
      <div className="flex shrink-0 items-center gap-0.5">
        {listening && isOpen(listening) && (
          <Button variant="ghost" size="sm" title="Ctrl+Shift+L" onClick={onToggleListening}>
            {isListening(listening) ? "Pause" : "Resume"}
          </Button>
        )}
        <IconButton label={compact ? "Expand panel" : "Compact panel"} onClick={onToggleLayout}>
          {compact ? (
            <path d="M3 6V3h3M13 6V3h-3M3 10v3h3M13 10v3h-3" />
          ) : (
            <path d="M6 3v3H3M10 3v3h3M6 13v-3H3M10 13v-3h3" />
          )}
        </IconButton>
        <IconButton label="Session library" onClick={onOpenLibrary}>
          <path d="M3 3h3v10H3zM7 3h3v10H7zM11 4l2.5-.6 2 9.6-2.4.5z" />
        </IconButton>
        <IconButton label="Settings" onClick={onOpenSettings}>
          <circle cx="8" cy="8" r="2.2" />
          <path d="M8 1.5v2M8 12.5v2M1.5 8h2M12.5 8h2M3.4 3.4l1.4 1.4M11.2 11.2l1.4 1.4M3.4 12.6l1.4-1.4M11.2 4.8l1.4-1.4" />
        </IconButton>
      </div>
    </header>
  );
}
