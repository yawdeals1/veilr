import { useId, useState, type ReactNode } from "react";
import { Card, Input, cn } from "@/components/ui";

/** A titled block of settings. */
export function Section({
  title,
  description,
  children,
}: {
  title: string;
  description?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <section aria-label={title} className="flex flex-col gap-4">
      <header>
        <h2 className="text-lg font-semibold">{title}</h2>
        {description && <p className="mt-1 text-sm text-fg-muted">{description}</p>}
      </header>
      {children}
    </section>
  );
}

/** A card holding related rows. */
export function Group({
  title,
  children,
  className,
}: {
  title?: string;
  children: ReactNode;
  className?: string;
}) {
  return (
    <Card className={cn("flex flex-col gap-3 p-4", className)}>
      {title && <h3 className="text-sm font-semibold">{title}</h3>}
      {children}
    </Card>
  );
}

/** One labelled setting: label and hint on the left, control on the right. */
export function Row({
  label,
  hint,
  htmlFor,
  children,
}: {
  label: string;
  hint?: ReactNode;
  htmlFor?: string;
  children: ReactNode;
}) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1">
      <div className="min-w-0 flex-1">
        {htmlFor ? (
          <label htmlFor={htmlFor} className="text-sm">
            {label}
          </label>
        ) : (
          <span className="text-sm">{label}</span>
        )}
        {hint && <p className="text-xs text-fg-muted">{hint}</p>}
      </div>
      <div className="flex items-center gap-2">{children}</div>
    </div>
  );
}

/** Small inline error text. */
export function ErrorText({ children, id }: { children: ReactNode; id?: string }) {
  return (
    <p id={id} role="alert" className="text-xs text-danger">
      {children}
    </p>
  );
}

/**
 * Number input that commits on blur or Enter. Out-of-range or non-numeric input shows an
 * error and is not saved.
 */
export function NumberField({
  label,
  hint,
  value,
  min,
  max,
  step = 1,
  unit,
  integer = true,
  onCommit,
}: {
  label: string;
  hint?: ReactNode;
  value: number;
  min: number;
  max?: number;
  step?: number;
  unit?: string;
  integer?: boolean;
  onCommit: (value: number) => void;
}) {
  const id = useId();
  const [draft, setDraft] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const commit = () => {
    if (draft === null) return;
    const n = Number(draft);
    const range = max === undefined ? `${min} or more` : `between ${min} and ${max}`;
    if (draft.trim() === "" || !Number.isFinite(n) || (integer && !Number.isInteger(n))) {
      setError(`Enter a ${integer ? "whole " : ""}number ${range}.`);
      return;
    }
    if (n < min || (max !== undefined && n > max)) {
      setError(`Enter a number ${range}.`);
      return;
    }
    setError(null);
    setDraft(null);
    if (n !== value) onCommit(n);
  };

  return (
    <div className="flex flex-col gap-1">
      <Row label={label} hint={hint} htmlFor={id}>
        <Input
          id={id}
          type="number"
          inputMode={integer ? "numeric" : "decimal"}
          className="w-28"
          min={min}
          max={max}
          step={step}
          value={draft ?? String(value)}
          invalid={!!error}
          aria-describedby={error ? `${id}-err` : undefined}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => {
            if (e.key === "Enter") commit();
          }}
        />
        {unit && <span className="text-xs text-fg-muted">{unit}</span>}
      </Row>
      {error && <ErrorText id={`${id}-err`}>{error}</ErrorText>}
    </div>
  );
}

/** Horizontal bar from 0 to 1, used for level and usage meters. */
export function Meter({
  label,
  value,
  tone = "accent",
}: {
  label: string;
  value: number;
  tone?: "accent" | "warning" | "danger" | "success";
}) {
  const pct = Math.round(Math.min(1, Math.max(0, value)) * 100);
  const color = { accent: "bg-accent", warning: "bg-warning", danger: "bg-danger", success: "bg-success" }[
    tone
  ];
  return (
    <div
      role="meter"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={pct}
      className="h-2 w-full overflow-hidden rounded-full bg-white/10"
    >
      <div className={cn("h-full transition-[width] duration-100", color)} style={{ width: `${pct}%` }} />
    </div>
  );
}
