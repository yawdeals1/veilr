import type { SelectHTMLAttributes } from "react";
import { cn } from "./cn";

/** One option of a {@link Select}. */
export interface SelectOption<V extends string> {
  value: V;
  label: string;
}

/** Props for {@link Select}. */
export interface SelectProps<V extends string> extends Omit<
  SelectHTMLAttributes<HTMLSelectElement>,
  "onChange" | "value"
> {
  value: V;
  options: ReadonlyArray<SelectOption<V>>;
  onChange: (value: V) => void;
}

/** Native select, styled. */
export function Select<V extends string>({ value, options, onChange, className, ...rest }: SelectProps<V>) {
  return (
    <select
      value={value}
      onChange={(e) => onChange(e.target.value as V)}
      className={cn(
        "h-9 rounded-md border border-border bg-surface-raised px-2 text-sm text-fg",
        "focus:outline-none focus:ring-2 focus:ring-accent",
        className,
      )}
      {...rest}
    >
      {options.map((o) => (
        <option key={o.value} value={o.value}>
          {o.label}
        </option>
      ))}
    </select>
  );
}
