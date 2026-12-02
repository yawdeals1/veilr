import { useId, useState, type KeyboardEvent } from "react";
import { Button, Select } from "@/components/ui";
// Mirrors `Settings::default()`; the mock is bundled with every window anyway (ipc.ts).
import { defaultSettings } from "@/lib/ipc-mock/data";
import type { Hotkeys as HotkeysT } from "@/lib/bindings/Hotkeys";
import { ErrorText, Group, Row, Section } from "../fields";
import { useSettings } from "../store";
import {
  MOVE_MODIFIERS,
  SHORTCUTS,
  comboFromEvent,
  conflict,
  display,
  normalize,
  type ShortcutKey,
} from "../hotkeys";

/** Hotkeys section: rebind every hotkey, with conflict and OS error reporting (HKY-002). */
export function Hotkeys() {
  const { settings, save } = useSettings();
  const hk = settings.hotkeys;
  const [capturing, setCapturing] = useState<ShortcutKey | null>(null);
  const [errors, setErrors] = useState<Partial<Record<keyof HotkeysT, string>>>({});
  const [resetError, setResetError] = useState<string | null>(null);

  const setError = (key: keyof HotkeysT, msg: string | null) =>
    setErrors((e) => {
      const next = { ...e };
      if (msg) next[key] = msg;
      else delete next[key];
      return next;
    });

  // Registration happens in the Core when settings are saved; a refusal comes back as the
  // command's error and is shown on the row (HKY-002).
  const apply = async (key: keyof HotkeysT, value: string | null) => {
    const err = await save((s) => ({ ...s, hotkeys: { ...s.hotkeys, [key]: value } }));
    setError(key, err ? err.message : null);
  };

  const bind = (key: ShortcutKey, combo: string) => {
    setCapturing(null);
    const reason = conflict(hk, key, combo);
    if (reason) return setError(key, reason);
    if (hk[key] && normalize(hk[key]) === normalize(combo)) return setError(key, null);
    void apply(key, combo);
  };

  const resetAll = async () => {
    setErrors({});
    setCapturing(null);
    const err = await save((s) => ({ ...s, hotkeys: structuredClone(defaultSettings.hotkeys) }));
    setResetError(err ? err.message : null);
  };

  return (
    <Section
      title="Hotkeys"
      description="These shortcuts work in every app, even when Veilr isn't focused. Click Change, then press the new keys."
    >
      <Group>
        <ul className="flex flex-col divide-y divide-border">
          {SHORTCUTS.map((s) => (
            <ShortcutRow
              key={s.key}
              label={s.label}
              value={hk[s.key] ?? null}
              optional={!!s.optional}
              capturing={capturing === s.key}
              error={errors[s.key] ?? null}
              onStart={() => {
                setError(s.key, null);
                setCapturing(s.key);
              }}
              onCancel={() => setCapturing(null)}
              onCapture={(combo) => bind(s.key, combo)}
              onClear={() => {
                setCapturing(null);
                void apply(s.key, null);
              }}
              onHint={(msg) => setError(s.key, msg)}
            />
          ))}
        </ul>
      </Group>
      <MoveModifiers errors={errors} onApply={apply} onError={setError} />
      <div className="flex items-center justify-end gap-3">
        {resetError && <ErrorText>{resetError}</ErrorText>}
        <Button onClick={() => void resetAll()}>Reset all to defaults</Button>
      </div>
    </Section>
  );
}

function ShortcutRow({
  label,
  value,
  optional,
  capturing,
  error,
  onStart,
  onCancel,
  onCapture,
  onClear,
  onHint,
}: {
  label: string;
  value: string | null;
  optional: boolean;
  capturing: boolean;
  error: string | null;
  onStart: () => void;
  onCancel: () => void;
  onCapture: (combo: string) => void;
  onClear: () => void;
  onHint: (msg: string | null) => void;
}) {
  const errId = useId();

  const onKeyDown = (e: KeyboardEvent<HTMLButtonElement>) => {
    if (!capturing) return;
    e.preventDefault();
    e.stopPropagation();
    const plain = !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey;
    if (plain && e.key === "Escape") return onCancel();
    if (plain && (e.key === "Backspace" || e.key === "Delete") && optional) return onClear();
    const c = comboFromEvent(e);
    if (c.kind === "combo") onCapture(c.combo);
    else if (c.kind === "needs_modifier")
      onHint(`Add Ctrl, Alt, Shift or Win to ${c.key} so it works everywhere.`);
    else if (c.kind === "unsupported") onHint("That key can't be used for a hotkey. Try another one.");
  };

  return (
    <li className="flex flex-col gap-1 py-2" aria-label={label}>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="text-sm">{label}</span>
        <div className="flex items-center gap-2">
          <kbd className="min-w-24 rounded border border-border bg-surface px-2 py-1 text-center font-mono text-xs">
            {capturing ? "Press keys…" : value ? display(value) : "Not set"}
          </kbd>
          <Button
            size="sm"
            variant={capturing ? "primary" : "secondary"}
            aria-label={capturing ? `Press the new keys for ${label}` : `Change hotkey for ${label}`}
            aria-describedby={error ? errId : undefined}
            onClick={() => (capturing ? onCancel() : onStart())}
            onKeyDown={onKeyDown}
            onBlur={() => capturing && onCancel()}
          >
            {capturing ? "Cancel" : "Change"}
          </Button>
          {optional && value && !capturing && (
            <Button size="sm" variant="ghost" aria-label={`Remove hotkey for ${label}`} onClick={onClear}>
              Remove
            </Button>
          )}
        </div>
      </div>
      {capturing && (
        <p className="text-xs text-fg-muted">
          Press the new combination. Esc cancels{optional ? ", Backspace removes the hotkey" : ""}.
        </p>
      )}
      {error && <ErrorText id={errId}>{error}</ErrorText>}
    </li>
  );
}

function MoveModifiers({
  errors,
  onApply,
  onError,
}: {
  errors: Partial<Record<keyof HotkeysT, string>>;
  onApply: (key: keyof HotkeysT, value: string) => Promise<void>;
  onError: (key: keyof HotkeysT, msg: string | null) => void;
}) {
  const { settings } = useSettings();
  const hk = settings.hotkeys;
  const moveId = useId();
  const nudgeId = useId();
  const options = [
    ...MOVE_MODIFIERS,
    ...[hk.moveModifier, hk.nudgeModifier].filter((m) => !MOVE_MODIFIERS.some((x) => x === m)),
  ].map((m) => ({ value: m, label: `${display(m)} + arrow keys` }));

  const pick = (key: "moveModifier" | "nudgeModifier", value: string) => {
    const other = key === "moveModifier" ? hk.nudgeModifier : hk.moveModifier;
    if (normalize(`${value}+x`) === normalize(`${other}+x`)) {
      return onError(key, "Moving and nudging need different modifier keys.");
    }
    const clash = SHORTCUTS.find((s) => {
      const v = hk[s.key];
      return v && ["up", "down", "left", "right"].some((a) => normalize(v) === normalize(`${value}+${a}`));
    });
    if (clash) return onError(key, `${display(value)} + an arrow key is already used for "${clash.label}".`);
    void onApply(key, value);
  };

  return (
    <Group title="Move the panel">
      <Row label="Move 40 px" htmlFor={moveId}>
        <Select
          id={moveId}
          value={hk.moveModifier}
          onChange={(v) => pick("moveModifier", v)}
          options={options}
        />
      </Row>
      {errors.moveModifier && <ErrorText>{errors.moveModifier}</ErrorText>}
      <Row label="Nudge 10 px" htmlFor={nudgeId}>
        <Select
          id={nudgeId}
          value={hk.nudgeModifier}
          onChange={(v) => pick("nudgeModifier", v)}
          options={options}
        />
      </Row>
      {errors.nudgeModifier && <ErrorText>{errors.nudgeModifier}</ErrorText>}
    </Group>
  );
}
