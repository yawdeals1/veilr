import { beforeEach, describe, expect, it } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ipc } from "@/lib/ipc";
import { defaultSettings, failNextSettingsSet, resetMockData } from "@/lib/ipc-mock/data";
import { App } from "../App";
import { comboFromEvent, conflict, display, normalize } from "../hotkeys";

function open() {
  history.replaceState(null, "", "#hotkeys");
  return render(<App />);
}

const row = (label: string) => screen.getByRole("listitem", { name: label });

async function rebind(label: string, keys: string) {
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: `Change hotkey for ${label}` }));
  await user.keyboard(keys);
  return user;
}

beforeEach(() => resetMockData());

describe("Hotkeys editor (HKY-002)", () => {
  it("captures a new combination and saves it", async () => {
    open();
    await rebind("Recap", "{Control>}{Alt>}r{/Alt}{/Control}");
    await waitFor(async () => expect((await ipc.settingsGet()).hotkeys.recap).toBe("Ctrl+Alt+R"));
    expect(within(row("Recap")).getByText("Ctrl + Alt + R")).toBeInTheDocument();
  });

  it("shows a conflict with another Veilr hotkey and doesn't save", async () => {
    open();
    await rebind("Recap", "{Control>}{Enter}{/Control}");
    expect(within(row("Recap")).getByRole("alert")).toHaveTextContent(
      'Ctrl + Enter is already used for "What should I say?".',
    );
    expect((await ipc.settingsGet()).hotkeys.recap).toBe(defaultSettings.hotkeys.recap);
  });

  it("shows a conflict with the panel move keys", async () => {
    open();
    await rebind("Recap", "{Control>}{ArrowUp}{/Control}");
    expect(within(row("Recap")).getByRole("alert")).toHaveTextContent("already used to move the panel");
  });

  it("shows the OS error from the command result when Windows refuses the hotkey", async () => {
    open();
    failNextSettingsSet({
      code: "internal",
      message:
        "Windows wouldn't register Ctrl+Alt+K. Another app is probably using it. Pick a different one.",
      action: null,
    });
    await rebind("Coding help", "{Control>}{Alt>}k{/Alt}{/Control}");
    expect(await within(row("Coding help")).findByRole("alert")).toHaveTextContent(
      "Windows wouldn't register Ctrl+Alt+K",
    );
    expect((await ipc.settingsGet()).hotkeys.code).toBe(defaultSettings.hotkeys.code);
    expect(within(row("Coding help")).getByText(display(defaultSettings.hotkeys.code))).toBeInTheDocument();
  });

  it("asks for a modifier, cancels with Esc, and removes the optional screenshot hotkey", async () => {
    open();
    const user = await rebind("Recap", "q");
    expect(within(row("Recap")).getByRole("alert")).toHaveTextContent("Add Ctrl, Alt, Shift or Win to Q");
    await user.keyboard("{Escape}");
    expect(within(row("Recap")).getByRole("button", { name: "Change hotkey for Recap" })).toBeInTheDocument();

    await rebind("Add a screenshot to Coding help", "{Control>}{Shift>}s{/Shift}{/Control}");
    await waitFor(async () => expect((await ipc.settingsGet()).hotkeys.queueShot).toBe("Ctrl+Shift+S"));
    await user.click(
      screen.getByRole("button", { name: "Remove hotkey for Add a screenshot to Coding help" }),
    );
    await waitFor(async () => expect((await ipc.settingsGet()).hotkeys.queueShot).toBeNull());
    expect(within(row("Add a screenshot to Coding help")).getByText("Not set")).toBeInTheDocument();
  });

  it("changes the move modifier and rejects using the same one for nudging", async () => {
    const user = userEvent.setup();
    open();
    await user.selectOptions(await screen.findByLabelText("Move 40 px"), "Alt");
    await waitFor(async () => expect((await ipc.settingsGet()).hotkeys.moveModifier).toBe("Alt"));
    await user.selectOptions(screen.getByLabelText("Nudge 10 px"), "Alt");
    expect(screen.getByText("Moving and nudging need different modifier keys.")).toBeInTheDocument();
    expect((await ipc.settingsGet()).hotkeys.nudgeModifier).toBe("Ctrl+Shift");
  });

  it("resets every hotkey to the defaults", async () => {
    const s = await ipc.settingsGet();
    await ipc.settingsSet({ ...s, hotkeys: { ...s.hotkeys, recap: "Ctrl+Alt+R" } });
    const user = userEvent.setup();
    open();
    await user.click(await screen.findByRole("button", { name: "Reset all to defaults" }));
    await waitFor(async () => expect((await ipc.settingsGet()).hotkeys).toEqual(defaultSettings.hotkeys));
  });
});

describe("hotkey helpers", () => {
  const ev = (
    code: string,
    mods: Partial<Record<"ctrlKey" | "altKey" | "shiftKey" | "metaKey", boolean>> = {},
  ) => ({
    code,
    ctrlKey: false,
    altKey: false,
    shiftKey: false,
    metaKey: false,
    ...mods,
  });

  it("builds accelerators in Tauri syntax", () => {
    expect(comboFromEvent(ev("Space", { ctrlKey: true, shiftKey: true }))).toEqual({
      kind: "combo",
      combo: "Ctrl+Shift+Space",
    });
    expect(comboFromEvent(ev("Backslash", { ctrlKey: true }))).toEqual({ kind: "combo", combo: "Ctrl+\\" });
    expect(comboFromEvent(ev("KeyL", { metaKey: true }))).toEqual({ kind: "combo", combo: "Super+L" });
    expect(comboFromEvent(ev("F9"))).toEqual({ kind: "combo", combo: "F9" });
    expect(comboFromEvent(ev("ControlLeft", { ctrlKey: true }))).toEqual({ kind: "partial" });
    expect(comboFromEvent(ev("KeyA"))).toEqual({ kind: "needs_modifier", key: "A" });
    expect(comboFromEvent(ev("IntlRo", { ctrlKey: true }))).toEqual({ kind: "unsupported" });
  });

  it("compares accelerators regardless of case and modifier order", () => {
    expect(normalize("shift+CTRL+c")).toBe(normalize("Ctrl+Shift+C"));
    expect(normalize("Control+Enter")).toBe("ctrl+enter");
  });

  it("finds conflicts with Veilr hotkeys and Windows shortcuts", () => {
    const hk = defaultSettings.hotkeys;
    expect(conflict(hk, "recap", "ctrl+shift+c")).toMatch(/Coding help/);
    expect(conflict(hk, "code", "Ctrl+Shift+C")).toBeNull();
    expect(conflict(hk, "recap", "Super+L")).toMatch(/Windows uses/);
    expect(conflict(hk, "recap", "Ctrl+Shift+Left")).toMatch(/move the panel/);
  });
});
