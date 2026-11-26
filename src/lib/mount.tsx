import { StrictMode, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import "../styles.css";

/** Renders a window's root component into `#root`. */
export function mount(node: ReactNode, opts: { transparent?: boolean } = {}): void {
  if (opts.transparent) document.body.classList.add("transparent");
  const el = document.getElementById("root");
  if (!el) throw new Error("Missing #root element");
  createRoot(el).render(<StrictMode>{node}</StrictMode>);
}
