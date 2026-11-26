import { useId, type KeyboardEvent, type ReactNode } from "react";
import { cn } from "./cn";

/** One tab of {@link Tabs}. */
export interface TabItem<V extends string> {
  value: V;
  label: string;
  content: ReactNode;
}

/** Props for {@link Tabs}. */
export interface TabsProps<V extends string> {
  items: ReadonlyArray<TabItem<V>>;
  value: V;
  onChange: (value: V) => void;
  /** Accessible name of the tab list. */
  label: string;
  orientation?: "horizontal" | "vertical";
  className?: string;
}

/** Accessible tabs (arrow keys move between tabs). */
export function Tabs<V extends string>({
  items,
  value,
  onChange,
  label,
  orientation = "horizontal",
  className,
}: TabsProps<V>) {
  const id = useId();
  const vertical = orientation === "vertical";
  const active = items.find((i) => i.value === value) ?? items[0];

  const onKey = (e: KeyboardEvent) => {
    const next = vertical ? "ArrowDown" : "ArrowRight";
    const prev = vertical ? "ArrowUp" : "ArrowLeft";
    if (e.key !== next && e.key !== prev) return;
    e.preventDefault();
    const i = items.findIndex((t) => t.value === value);
    const j = (i + (e.key === next ? 1 : -1) + items.length) % items.length;
    const target = items[j];
    if (target) onChange(target.value);
  };

  return (
    <div className={cn(vertical ? "flex gap-4" : "flex flex-col gap-3", className)}>
      <div
        role="tablist"
        aria-label={label}
        aria-orientation={orientation}
        onKeyDown={onKey}
        className={cn("flex gap-1", vertical ? "w-48 shrink-0 flex-col" : "border-b border-border")}
      >
        {items.map((t) => {
          const selected = t.value === active?.value;
          return (
            <button
              key={t.value}
              type="button"
              role="tab"
              id={`${id}-tab-${t.value}`}
              aria-selected={selected}
              aria-controls={`${id}-panel-${t.value}`}
              tabIndex={selected ? 0 : -1}
              onClick={() => onChange(t.value)}
              className={cn(
                "rounded-md px-3 py-1.5 text-left text-sm transition",
                "focus-visible:outline-2 focus-visible:outline-accent",
                selected ? "bg-white/10 text-fg" : "text-fg-muted hover:text-fg",
              )}
            >
              {t.label}
            </button>
          );
        })}
      </div>
      {active && (
        <div
          role="tabpanel"
          id={`${id}-panel-${active.value}`}
          aria-labelledby={`${id}-tab-${active.value}`}
          className="min-w-0 flex-1"
        >
          {active.content}
        </div>
      )}
    </div>
  );
}
