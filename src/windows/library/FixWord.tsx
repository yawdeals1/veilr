import { useId, useState, type FormEvent } from "react";
import { Button, Input } from "@/components/ui";
import { asUserError, ipc } from "@/lib/ipc";
import { MAX_CORRECTION_CHARS, tidy } from "@/lib/corrections";

/** Props for {@link FixWord}. */
export interface FixWordProps {
  /** Whether the notes can be written again now (the session has ended). */
  canRegenerate: boolean;
  /** Writes the notes again, so the new correction shows up in them. */
  onRegenerate: () => void;
}

/** The text selected in the window, if it is short enough to be a word or phrase. */
function selectedWords(): string {
  const text = tidy(window.getSelection()?.toString() ?? "");
  return text.length <= MAX_CORRECTION_CHARS ? text : "";
}

/**
 * "Fix a word": saves a "heard as -> correct" word correction (`stt_correction_add`) for a word
 * the transcript and notes got wrong, then regenerates the notes. Opening it with text selected
 * fills in the wrong word.
 */
export function FixWord({ canRegenerate, onRegenerate }: FixWordProps) {
  const [open, setOpen] = useState(false);
  const [wrong, setWrong] = useState("");
  const [correct, setCorrect] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState<string | null>(null);
  const wrongId = useId();
  const correctId = useId();

  const start = () => {
    setWrong(selectedWords());
    setCorrect("");
    setError(null);
    setSaved(null);
    setOpen(true);
  };

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const w = tidy(wrong);
    const c = correct.trim();
    if (!w || !c) return;
    setSaving(true);
    setError(null);
    try {
      await ipc.sttCorrectionAdd(c, w);
      setOpen(false);
      setSaved(`"${w}" will be written as "${c}" from now on.`);
      if (canRegenerate) onRegenerate();
    } catch (err) {
      setError(asUserError(err).message);
    } finally {
      setSaving(false);
    }
  };

  if (!open) {
    return (
      <div className="flex flex-wrap items-center gap-3">
        {/* Keep the selection: a mousedown on the button would clear it before `start` reads it. */}
        <Button size="sm" variant="ghost" onMouseDown={(e) => e.preventDefault()} onClick={start}>
          Fix a word
        </Button>
        {saved && (
          <span role="status" className="text-xs text-fg-muted">
            {saved}
          </span>
        )}
      </div>
    );
  }

  return (
    <form
      aria-label="Fix a word"
      className="flex flex-col gap-2 rounded-md border border-border p-3"
      onSubmit={(e) => void submit(e)}
    >
      <p className="text-xs text-fg-muted">
        Veilr will listen for the correct spelling and fix this word in future notes.
        {canRegenerate && " These notes are written again with the fix."}
      </p>
      <div className="flex flex-wrap items-end gap-2">
        <div className="flex flex-col gap-1">
          <label htmlFor={wrongId} className="text-xs text-fg-muted">
            Written as
          </label>
          <Input
            id={wrongId}
            className="w-44"
            maxLength={MAX_CORRECTION_CHARS}
            placeholder="veiler"
            value={wrong}
            onChange={(e) => setWrong(e.target.value)}
          />
        </div>
        <div className="flex flex-col gap-1">
          <label htmlFor={correctId} className="text-xs text-fg-muted">
            Should be
          </label>
          <Input
            id={correctId}
            className="w-44"
            maxLength={MAX_CORRECTION_CHARS}
            placeholder="Veilr"
            autoFocus={wrong !== ""}
            value={correct}
            onChange={(e) => setCorrect(e.target.value)}
          />
        </div>
        <Button
          type="submit"
          size="sm"
          variant="primary"
          disabled={saving || !tidy(wrong) || !correct.trim()}
        >
          {canRegenerate ? "Save and regenerate notes" : "Save"}
        </Button>
        <Button size="sm" variant="ghost" onClick={() => setOpen(false)}>
          Cancel
        </Button>
      </div>
      {error && (
        <p role="alert" className="text-xs text-danger">
          {error}
        </p>
      )}
    </form>
  );
}
