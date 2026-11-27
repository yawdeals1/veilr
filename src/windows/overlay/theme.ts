import { useEffect, useState } from "react";
import type { Theme } from "@/lib/bindings/Theme";

/** The theme actually shown: `system` follows Windows (F-OV-08). */
export type ResolvedTheme = "dark" | "light";

/** Resolves `system` against the OS preference. */
export function resolveTheme(theme: Theme, prefersLight: boolean): ResolvedTheme {
  if (theme === "system") return prefersLight ? "light" : "dark";
  return theme;
}

/** Panel font size range (USA-003). */
export const FONT_SIZE_RANGE = [12, 20] as const;

/**
 * Root `font-size` that makes body text (Tailwind `text-sm`, 0.875rem) exactly `px`, so
 * every rem-based size in the panel scales with the setting (USA-003).
 */
export function rootFontSize(px: number): string {
  const clamped = Math.min(FONT_SIZE_RANGE[1], Math.max(FONT_SIZE_RANGE[0], px));
  return `${Number((clamped / 0.875).toFixed(3))}px`;
}

const LIGHT_QUERY = "(prefers-color-scheme: light)";

function prefersLight(): boolean {
  return typeof window !== "undefined" && !!window.matchMedia?.(LIGHT_QUERY).matches;
}

/** Applies theme and font size to the overlay's <html>, following OS changes for `system`. */
export function usePanelLook(theme: Theme, fontSizePx: number): ResolvedTheme {
  const [light, setLight] = useState(prefersLight);
  useEffect(() => {
    const mq = window.matchMedia?.(LIGHT_QUERY);
    if (!mq) return;
    const on = () => setLight(mq.matches);
    mq.addEventListener("change", on);
    return () => mq.removeEventListener("change", on);
  }, []);
  const resolved = resolveTheme(theme, light);
  useEffect(() => {
    document.documentElement.dataset.theme = resolved;
  }, [resolved]);
  useEffect(() => {
    document.documentElement.style.fontSize = rootFontSize(fontSizePx);
  }, [fontSizePx]);
  return resolved;
}
