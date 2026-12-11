import { useId, useState } from "react";
import { Button, Input } from "@/components/ui";
import type { WordCorrection } from "@/lib/bindings/WordCorrection";
import { MAX_CORRECTION_CHARS, MAX_CORRECTIONS, addCorrection, splitHeard } from "@/lib/corrections";
import { Group } from "../fields";
import { useSettings } from "../store";

/**
 * Word corrections (`stt.corrections`): names and terms transcription gets wrong. The correct
 * spellings are passed to the engine as vocabulary hints; the "heard as" variants are replaced in
 * the transcript and notes when meeting notes are written.
 */
export function WordCorrections() {
  const { settings, save } = useSettings();
  const list = settings.stt.corrections;
  const [correct, setCorrect] = useState("");
  const [heard, setHeard] = useState("");
  const correctId = useId();
  const heardId = useId();

  const update = (f: (l: WordCorrection[]) => WordCorrection[]) =>
    save((s) => ({ ...s, stt: { ...s.stt, corrections: f(s.stt.corrections) } }));

  const add = () => {
    const c = correct.trim();
    if (!c) return;
    const variants = splitHeard(heard);
    setCorrect("");
    setHeard("");
    void update((l) =>
      variants.length === 0
        ? addCorrection(l, c, "")
        : variants.reduce((acc, v) => addCorrection(acc, c, v), l),
    );
  };

  const full = list.length >= MAX_CORRECTIONS;

  return (
    <Group title="Word corrections">
      <p className="-mt-2 text-xs text-fg-muted">
        Names and terms transcription gets wrong. Veilr tells the speech engine to listen for the correct
        spelling, and fixes what it heard when it writes meeting notes. Regenerate a session&apos;s notes in
        the library to apply new corrections to it.
      </p>

      {list.length > 0 && (
        <ul className="flex flex-col gap-2" aria-label="Word corrections">
          {list.map((c, i) => (
            <CorrectionRow
              key={`${i}:${c.correct}`}
              value={c}
              onChange={(next) => void update((l) => l.map((e, j) => (j === i ? next : e)))}
              onRemove={() => void update((l) => l.filter((_, j) => j !== i))}
            />
          ))}
        </ul>
      )}

      <form
        className="flex flex-wrap items-end gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          add();
        }}
      >
        <div className="flex flex-col gap-1">
          <label htmlFor={correctId} className="text-xs text-fg-muted">
            Correct spelling
          </label>
          <Input
            id={correctId}
            className="w-40"
            placeholder="Veilr"
            maxLength={MAX_CORRECTION_CHARS}
            value={correct}
            onChange={(e) => setCorrect(e.target.value)}
          />
        </div>
        <div className="flex min-w-48 flex-1 flex-col gap-1">
          <label htmlFor={heardId} className="text-xs text-fg-muted">
            Heard as (optional, separate with commas)
          </label>
          <Input
            id={heardId}
            placeholder="veiler, vailer"
            value={heard}
            onChange={(e) => setHeard(e.target.value)}
          />
        </div>
        <Button type="submit" size="sm" variant="primary" disabled={!correct.trim() || full}>
          Add
        </Button>
      </form>
      {full && (
        <p className="text-xs text-warning">
          You have {MAX_CORRECTIONS} corrections. Remove some to add more.
        </p>
      )}
    </Group>
  );
}

/** One saved correction. Edits save when a field loses focus or Enter is pressed. */
function CorrectionRow({
  value,
  onChange,
  onRemove,
}: {
  value: WordCorrection;
  onChange: (next: WordCorrection) => void;
  onRemove: () => void;
}) {
  const [correct, setCorrect] = useState<string | null>(null);
  const [heard, setHeard] = useState<string | null>(null);
  const shownHeard = value.heardAs.join(", ");

  const commit = () => {
    const c = (correct ?? value.correct).trim();
    const h = heard === null ? value.heardAs : splitHeard(heard).filter((v) => v !== c);
    setCorrect(null);
    setHeard(null);
    // A blank spelling is not saved; the row goes back to what it was. Use Remove to delete.
    if (!c) return;
    if (c !== value.correct || h.join("\n") !== value.heardAs.join("\n"))
      onChange({ correct: c, heardAs: h });
  };
  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Enter") commit();
  };

  return (
    <li className="flex flex-wrap items-center gap-2" aria-label={value.correct}>
      <Input
        aria-label={`Correct spelling for ${value.correct}`}
        className="w-40"
        maxLength={MAX_CORRECTION_CHARS}
        value={correct ?? value.correct}
        onChange={(e) => setCorrect(e.target.value)}
        onBlur={commit}
        onKeyDown={onKeyDown}
      />
      <Input
        aria-label={`Heard as for ${value.correct}`}
        className="min-w-48 flex-1"
        placeholder="Only a hint for the engine"
        value={heard ?? shownHeard}
        onChange={(e) => setHeard(e.target.value)}
        onBlur={commit}
        onKeyDown={onKeyDown}
      />
      <Button size="sm" variant="ghost" aria-label={`Remove ${value.correct}`} onClick={onRemove}>
        Remove
      </Button>
    </li>
  );
}
