import { useState } from "react";
import { Button, Card } from "@/components/ui";
import { asUserError, ipc } from "@/lib/ipc";
import type { RecoveryChoice } from "@/lib/bindings/RecoveryChoice";
import type { SessionSummary } from "@/lib/bindings/SessionSummary";

/** Props for {@link RecoveryPrompt}. */
export interface RecoveryPromptProps {
  /** A session that was still `active` when Veilr last closed. */
  session: SessionSummary;
  /** Called with the user's choice once `session_resolve_recovery` succeeded. */
  onResolved: (choice: RecoveryChoice) => void;
}

const CHOICES: ReadonlyArray<{
  choice: RecoveryChoice;
  label: string;
  hint: string;
  variant: "primary" | "secondary" | "ghost";
}> = [
  {
    choice: "resume",
    label: "Resume",
    hint: "Carry on with this session. New transcript is added to it.",
    variant: "primary",
  },
  {
    choice: "end_and_generate_notes",
    label: "End and generate notes",
    hint: "Close the session and write its notes in the background.",
    variant: "secondary",
  },
  {
    choice: "keep_as_is",
    label: "Keep as is",
    hint: "Keep what was saved, marked as interrupted, without notes.",
    variant: "ghost",
  },
];

/**
 * Asks what to do with a session that was interrupted by a crash or power loss (SES-003).
 * Mount it wherever the app shows it on launch; it calls `session_resolve_recovery`.
 */
export function RecoveryPrompt({ session, onResolved }: RecoveryPromptProps) {
  const [busy, setBusy] = useState<RecoveryChoice | null>(null);
  const [error, setError] = useState<string | null>(null);

  const resolve = async (choice: RecoveryChoice) => {
    setBusy(choice);
    setError(null);
    try {
      await ipc.sessionResolveRecovery(session.id, choice);
      onResolved(choice);
    } catch (e) {
      setError(asUserError(e).message);
    } finally {
      setBusy(null);
    }
  };

  const titleId = `recovery-${session.id}`;
  return (
    <Card role="alertdialog" aria-labelledby={titleId} className="flex flex-col gap-4 p-5">
      <div className="flex flex-col gap-1">
        <h1 id={titleId} className="text-lg font-semibold">
          Your last session was interrupted
        </h1>
        <p className="text-sm text-fg-muted">
          Veilr closed while “{session.title}” was still running. Everything up to that point was saved.
        </p>
      </div>
      <ul className="flex flex-col gap-2">
        {CHOICES.map((c) => (
          <li key={c.choice} className="flex items-center justify-between gap-4">
            <span className="text-xs text-fg-muted">{c.hint}</span>
            <Button
              variant={c.variant}
              className="w-48 shrink-0"
              disabled={busy !== null}
              onClick={() => void resolve(c.choice)}
            >
              {busy === c.choice ? "Working…" : c.label}
            </Button>
          </li>
        ))}
      </ul>
      {error && (
        <p role="alert" className="text-sm text-danger">
          {error}
        </p>
      )}
    </Card>
  );
}
