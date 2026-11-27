import { Button } from "@/components/ui";

/**
 * Shown when an AI hotkey fires with no provider configured (HKY-004), so the press never
 * fails silently. The Core brings the panel up; this offers the way to Settings.
 */
export function SetupPrompt({
  message,
  onOpenSettings,
  onDismiss,
}: {
  message: string;
  onOpenSettings: () => void;
  onDismiss: () => void;
}) {
  return (
    <div role="status" className="flex flex-col gap-2 rounded-md bg-accent/10 px-3 py-2.5 text-sm">
      <p>{message}</p>
      <div className="flex gap-2">
        <Button variant="primary" size="sm" onClick={onOpenSettings}>
          Open settings
        </Button>
        <Button variant="ghost" size="sm" onClick={onDismiss}>
          Not now
        </Button>
      </div>
    </div>
  );
}
