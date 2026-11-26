import { forwardRef, type InputHTMLAttributes } from "react";
import { cn } from "./cn";

/** Props for {@link Input}. */
export interface InputProps extends InputHTMLAttributes<HTMLInputElement> {
  /** Shows the error style and sets `aria-invalid`. */
  invalid?: boolean;
}

/** Single-line text input. */
export const Input = forwardRef<HTMLInputElement, InputProps>(function Input(
  { className, invalid, ...rest },
  ref,
) {
  return (
    <input
      ref={ref}
      aria-invalid={invalid || undefined}
      className={cn(
        "h-9 w-full rounded-md border bg-surface-raised px-3 text-sm text-fg placeholder:text-fg-muted",
        "focus:outline-none focus:ring-2 focus:ring-accent",
        invalid ? "border-danger" : "border-border",
        className,
      )}
      {...rest}
    />
  );
});
