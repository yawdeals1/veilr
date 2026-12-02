import { useEffect, useState } from "react";
import { Badge } from "@/components/ui";
import { asUserError, events, ipc } from "@/lib/ipc";
import type { GoUsage } from "@/lib/bindings/GoUsage";
import type { UsageWindow } from "@/lib/bindings/UsageWindow";
import { ErrorText, Group, Meter } from "../fields";

/** At or above this share of a window, the meter turns to a warning (OCG-007). */
const WARN = 0.9;

function share(w: UsageWindow): number {
  return w.limit > 0 ? w.used / w.limit : 0;
}

function resets(at: string | null): string {
  if (!at) return "";
  const d = new Date(at);
  return Number.isNaN(d.getTime())
    ? ""
    : ` · resets ${d.toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" })}`;
}

/**
 * OpenCode Go allowance meters (F-PR-09, OCG-006). Reads usage when shown (the Core reads
 * `/v1/usage` when Settings opens) and follows `opencode_go://usage` updates.
 */
export function GoUsagePanel() {
  const [usage, setUsage] = useState<GoUsage | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    ipc.opencodeGoUsage().then(
      (u) => alive && setUsage(u),
      (e) => alive && setError(asUserError(e).message),
    );
    const off = events.onGoUsage(({ fiveHour, weekly, monthly }) => {
      if (alive) setUsage({ fiveHour, weekly, monthly });
    });
    return () => {
      alive = false;
      void off.then((f) => f());
    };
  }, []);

  const rows: [string, UsageWindow][] = usage
    ? [
        ["5-hour", usage.fiveHour],
        ["Weekly", usage.weekly],
        ["Monthly", usage.monthly],
      ]
    : [];
  const warning = rows.some(([, w]) => share(w) >= WARN);

  return (
    <Group title="OpenCode Go usage">
      {warning && (
        <Badge tone="warning" className="self-start">
          Close to a Go limit
        </Badge>
      )}
      {error && <ErrorText>Couldn't read Go usage. {error}</ErrorText>}
      {!usage && !error && <p className="text-xs text-fg-muted">Reading usage…</p>}
      {rows.map(([label, w]) => {
        const s = share(w);
        return (
          <div key={label} className="flex flex-col gap-1">
            <div className="flex justify-between text-xs">
              <span>{label}</span>
              <span className="text-fg-muted">
                {Math.round(s * 100)}% used{resets(w.resetsAt)}
              </span>
            </div>
            <Meter
              label={`${label} Go usage`}
              value={s}
              tone={s >= 1 ? "danger" : s >= WARN ? "warning" : "accent"}
            />
          </div>
        );
      })}
    </Group>
  );
}
