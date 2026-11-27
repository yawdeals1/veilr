/// <reference types="node" />
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { resolveTheme, rootFontSize } from "./theme";

type Rgba = [number, number, number, number];

// Read from disk: Vite runs CSS imports through Tailwind, even with `?raw`.
const sharedCss = readFileSync(resolve(import.meta.dirname, "../../styles.css"), "utf8");
const overlayCss = readFileSync(resolve(import.meta.dirname, "overlay.css"), "utf8");

/** `--color-<name>: rgb(r g b / a);` declarations in a block of CSS. */
function tokens(css: string): Record<string, Rgba> {
  const out: Record<string, Rgba> = {};
  for (const m of css.matchAll(/--color-([\w-]+):\s*rgb\((\d+)\s+(\d+)\s+(\d+)(?:\s*\/\s*([\d.]+))?\)/g)) {
    const [, name, r, g, b, a] = m;
    if (name) out[name] = [Number(r), Number(g), Number(b), a === undefined ? 1 : Number(a)];
  }
  return out;
}

/** The body of the first `selector { ... }` block. */
function block(css: string, selector: string): string {
  const start = css.indexOf(selector);
  expect(start, `missing ${selector}`).toBeGreaterThanOrEqual(0);
  return css.slice(start, css.indexOf("}", start));
}

const luminance = ([r, g, b]: Rgba) => {
  const lin = (c: number) => {
    const s = c / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
};

const contrast = (a: Rgba, b: Rgba) => {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number];
  return (hi + 0.05) / (lo + 0.05);
};

/** `top` composited over an opaque `bottom`. */
const over = (top: Rgba, bottom: Rgba): Rgba => {
  const a = top[3];
  return [0, 1, 2].map((i) => top[i]! * a + bottom[i]! * (1 - a)).concat(1) as Rgba;
};

const dark = {
  ...tokens(block(sharedCss, "@theme")),
  ...tokens(block(overlayCss, ':root[data-theme="dark"]')),
};
const light = { ...dark, ...tokens(block(overlayCss, ':root[data-theme="light"]')) };
const BLACK: Rgba = [0, 0, 0, 1];
const WHITE: Rgba = [255, 255, 255, 1];

describe("overlay theme", () => {
  it("resolves system against the OS preference", () => {
    expect(resolveTheme("dark", true)).toBe("dark");
    expect(resolveTheme("light", false)).toBe("light");
    expect(resolveTheme("system", true)).toBe("light");
    expect(resolveTheme("system", false)).toBe("dark");
  });

  it("scales body text to the chosen font size, clamped to 12..20 px", () => {
    expect(rootFontSize(14)).toBe("16px");
    expect(rootFontSize(20)).toBe("22.857px");
    expect(rootFontSize(8)).toBe(rootFontSize(12));
    expect(rootFontSize(40)).toBe(rootFontSize(20));
  });

  // F-OV-08 / SRS 5.1: text meets WCAG AA (4.5:1) at 100% opacity. The panel surface is
  // translucent, so check it over the worst desktop behind it: black and white.
  for (const [name, t] of [
    ["dark", dark],
    ["light", light],
  ] as const) {
    it(`${name}: text tokens meet WCAG AA on the panel surface`, () => {
      const surface = t["surface-overlay"]!;
      for (const backdrop of [BLACK, WHITE]) {
        const bg = over(surface, backdrop);
        for (const fg of ["fg", "fg-muted", "accent", "danger", "warning", "success"]) {
          const ratio = contrast(t[fg]!, bg);
          expect(
            ratio,
            `${name} ${fg} on surface over ${backdrop[0] ? "white" : "black"}`,
          ).toBeGreaterThanOrEqual(4.5);
        }
      }
      expect(contrast(t["accent-fg"]!, t["accent"]!), `${name} button text`).toBeGreaterThanOrEqual(4.5);
    });
  }

  it("light theme overrides every shared colour token", () => {
    const shared = Object.keys(tokens(block(sharedCss, "@theme")));
    const overridden = Object.keys(tokens(block(overlayCss, ':root[data-theme="light"]')));
    expect(overridden.sort()).toEqual(shared.sort());
  });
});
