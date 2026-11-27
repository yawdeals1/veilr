import type { GoUsageEvent } from "@/lib/bindings/GoUsageEvent";
import type { ListeningState } from "@/lib/bindings/ListeningState";
import type { Mode } from "@/lib/bindings/Mode";

/** True when at least one channel is capturing. */
export const isListening = (s: ListeningState) => s.mic === "listening" || s.system === "listening";

/** True when at least one channel is open (capturing or paused). */
export const isOpen = (s: ListeningState) =>
  [s.mic, s.system].some((c) => c === "listening" || c === "paused");

/** The highest share of any OpenCode Go allowance window, 0..=100. */
export function goPercent(u: GoUsageEvent): number {
  const pct = (w: { used: number; limit: number }) => (w.limit > 0 ? (w.used / w.limit) * 100 : 0);
  return Math.round(Math.max(pct(u.fiveHour), pct(u.weekly), pct(u.monthly)));
}

/** Display names of the modes (MOD-007). */
export const MODE_LABELS: Record<Mode, string> = {
  say: "Say",
  assist: "Assist",
  ask: "Ask",
  recap: "Recap",
  code: "Code",
  notes: "Notes",
  follow_up: "Follow-up",
};

/** Puts `text` on the clipboard (F-AI-08). Resolves to false if the webview refused. */
export async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}
