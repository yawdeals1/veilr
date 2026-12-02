import type { Hotkeys } from "@/lib/bindings/Hotkeys";

/** A rebindable global hotkey (PRD §7.2): every `Hotkeys` field except the move modifiers. */
export type ShortcutKey = Exclude<keyof Hotkeys, "moveModifier" | "nudgeModifier">;

/** Rebindable actions, in the order Settings lists them. */
export const SHORTCUTS: ReadonlyArray<{ key: ShortcutKey; label: string; optional?: boolean }> = [
  { key: "toggleOverlay", label: "Show or hide the panel" },
  { key: "say", label: "What should I say?" },
  { key: "assist", label: "Smart assist" },
  { key: "ask", label: "Ask anything" },
  { key: "recap", label: "Recap" },
  { key: "code", label: "Coding help" },
  { key: "queueShot", label: "Add a screenshot to Coding help", optional: true },
  { key: "toggleTier", label: "Switch Fast / Smart" },
  { key: "toggleListening", label: "Pause or resume listening" },
  { key: "toggleClickThrough", label: "Click-through on or off" },
  { key: "cancel", label: "Cancel the answer" },
];

/** Modifier choices for moving the panel with the arrow keys (OVL-007). */
export const MOVE_MODIFIERS = ["Ctrl", "Alt", "Ctrl+Shift", "Ctrl+Alt", "Alt+Shift"] as const;

const MODIFIER_ORDER = ["Ctrl", "Alt", "Shift", "Super"] as const;

/** `KeyboardEvent.code` → Tauri accelerator key name, for keys that aren't letters, digits or F-keys. */
const CODE_NAMES: Record<string, string> = {
  Enter: "Enter",
  NumpadEnter: "Enter",
  Space: "Space",
  Tab: "Tab",
  Backspace: "Backspace",
  Delete: "Delete",
  Insert: "Insert",
  Home: "Home",
  End: "End",
  PageUp: "PageUp",
  PageDown: "PageDown",
  ArrowUp: "Up",
  ArrowDown: "Down",
  ArrowLeft: "Left",
  ArrowRight: "Right",
  Escape: "Escape",
  Backslash: "\\",
  Slash: "/",
  Comma: ",",
  Period: ".",
  Semicolon: ";",
  Quote: "'",
  BracketLeft: "[",
  BracketRight: "]",
  Minus: "-",
  Equal: "=",
  Backquote: "`",
};

/** The part of a keyboard event {@link comboFromEvent} reads. */
export interface KeyLike {
  code: string;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
}

/** Result of reading one key press while capturing. */
export type Capture =
  | { kind: "combo"; combo: string }
  /** Only modifiers so far: keep listening. */
  | { kind: "partial" }
  /** A key that needs a modifier as a global hotkey. */
  | { kind: "needs_modifier"; key: string }
  | { kind: "unsupported" };

function keyName(code: string): string | null {
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return code;
  if (/^Numpad[0-9]$/.test(code)) return code;
  return CODE_NAMES[code] ?? null;
}

/**
 * Turns a key press into an accelerator in Tauri global-shortcut syntax, for example
 * `Ctrl+Shift+Space`. Global hotkeys need at least one modifier, except F-keys.
 */
export function comboFromEvent(e: KeyLike): Capture {
  if (/^(Control|Alt|Shift|Meta|OS)(Left|Right)?$/.test(e.code)) return { kind: "partial" };
  const key = keyName(e.code);
  if (!key) return { kind: "unsupported" };
  const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Super"].filter(
    (m): m is string => !!m,
  );
  if (mods.length === 0 && !/^F\d+$/.test(key)) return { kind: "needs_modifier", key };
  return { kind: "combo", combo: [...mods, key].join("+") };
}

/** Canonical form for comparing accelerators: lower case, modifiers in a fixed order. */
export function normalize(combo: string): string {
  const parts = combo
    .split("+")
    .map((p) => p.trim())
    .filter(Boolean);
  // `Ctrl++` style accelerators don't occur (`=` is used); a trailing `+` would be lost here.
  const alias: Record<string, string> = {
    control: "Ctrl",
    ctrl: "Ctrl",
    alt: "Alt",
    option: "Alt",
    shift: "Shift",
    super: "Super",
    cmd: "Super",
    command: "Super",
    meta: "Super",
    win: "Super",
  };
  const mods = new Set<string>();
  let key = "";
  for (const p of parts) {
    const m = alias[p.toLowerCase()];
    if (m) mods.add(m);
    else key = p;
  }
  const ordered = MODIFIER_ORDER.filter((m) => mods.has(m));
  return [...ordered, key].join("+").toLowerCase();
}

/** How an accelerator is shown: `Super` reads as `Win` on Windows. */
export function display(combo: string): string {
  return combo
    .split("+")
    .map((p) => (/^(super|meta|cmd|command)$/i.test(p) ? "Win" : p))
    .join(" + ");
}

/** Combos Windows keeps for itself; registering them fails or breaks the system shortcut. */
const RESERVED = [
  "Ctrl+Alt+Delete",
  "Super+L",
  "Alt+Tab",
  "Alt+F4",
  "Ctrl+Escape",
  "Ctrl+Shift+Escape",
  "Super+D",
];

/** A reason `combo` can't be used for `action` in `hotkeys`, or `null`. */
export function conflict(hotkeys: Hotkeys, action: ShortcutKey, combo: string): string | null {
  const n = normalize(combo);
  if (RESERVED.some((r) => normalize(r) === n))
    return `Windows uses ${display(combo)} itself. Pick another one.`;
  for (const s of SHORTCUTS) {
    if (s.key === action) continue;
    const other = hotkeys[s.key];
    if (other && normalize(other) === n) return `${display(combo)} is already used for "${s.label}".`;
  }
  // Moving the panel uses the move and nudge modifiers with the arrow keys (OVL-007).
  const arrow = /\+(up|down|left|right)$/.exec(n);
  if (arrow) {
    const mods = n.slice(0, arrow.index);
    if (
      [hotkeys.moveModifier, hotkeys.nudgeModifier].some((m) => normalize(`${m}+x`).slice(0, -2) === mods)
    ) {
      return `${display(combo)} is already used to move the panel.`;
    }
  }
  return null;
}
