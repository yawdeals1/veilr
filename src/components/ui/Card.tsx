import type { HTMLAttributes } from "react";
import { cn } from "./cn";

/** Props for {@link Card}. */
export interface CardProps extends HTMLAttributes<HTMLDivElement> {
  /** Semi-transparent, blurred surface for the overlay panel (SRS §5.1). */
  translucent?: boolean;
}

/** Rounded surface that groups content. */
export function Card({ translucent, className, ...rest }: CardProps) {
  return (
    <div
      className={cn(
        "rounded-(--radius-panel) border border-border",
        translucent ? "bg-surface-overlay backdrop-blur-md" : "bg-surface-raised",
        className,
      )}
      {...rest}
    />
  );
}
