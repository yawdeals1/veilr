import type { CaptureExclusion } from "@/lib/bindings/CaptureExclusion";

const messages: Partial<Record<CaptureExclusion, string>> = {
  monitor_fallback:
    "This panel shows as a black box in screen shares and recordings on this version of Windows. Update to Windows 10 version 2004 or later to hide it completely.",
  failed:
    "This panel can't be hidden from screen capture and will be visible in screen shares and recordings. Hide it before you share your screen.",
};

/**
 * Persistent warning when capture exclusion didn't fully work (OVL-002). Reads the
 * overlay state rather than the one-off `error://user` event, so it still shows if the
 * event fired before this page started listening.
 */
export function CaptureWarning({ status }: { status: CaptureExclusion }) {
  const message = messages[status];
  if (!message) return null;
  return (
    <p role="alert" className="rounded-md bg-warning/15 px-2.5 py-1.5 text-xs text-warning">
      {message}
    </p>
  );
}
