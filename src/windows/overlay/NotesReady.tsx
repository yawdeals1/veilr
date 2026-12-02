import { Button } from "@/components/ui";

/**
 * Shown when an ended session's notes have been written (`notes://ready`, SES-004, J-02):
 * the notes live in the session library, so the notice offers to open it.
 */
export function NotesReady({ onOpen, onDismiss }: { onOpen: () => void; onDismiss: () => void }) {
  return (
    <div role="status" className="flex items-center gap-2 rounded-md bg-accent/10 px-2.5 py-1.5 text-xs">
      <p className="flex-1">Your meeting notes are ready.</p>
      <Button variant="ghost" size="sm" className="h-5 px-1.5" onClick={onOpen}>
        Open library
      </Button>
      <Button variant="ghost" size="sm" className="h-5 px-1.5" onClick={onDismiss}>
        Dismiss
      </Button>
    </div>
  );
}
