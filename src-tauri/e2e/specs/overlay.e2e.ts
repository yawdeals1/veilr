// A5-04: the three E2E flows from SRS §10.1 against the real shell with mock services.
import { $, $$, browser, expect } from "@wdio/globals";
import { invoke, lastDoneAnswer, pressHotkey, waitForPanel } from "../helpers";

interface OverlayState {
  clickThrough: boolean;
}

const RESPONSE = '[aria-label="Response"]';
const BADGE = "//*[normalize-space(text())='click-through']";

async function doneCount(): Promise<number> {
  return $$(`${RESPONSE} article[data-state="done"]`).length;
}

describe("overlay panel", () => {
  before(async () => {
    await waitForPanel();
  });

  it("streams the mock answer after the Say hotkey (HKY-001, HKY-003)", async () => {
    const before = await doneCount();
    pressHotkey("^{ENTER}");
    await browser.waitUntil(async () => (await $(RESPONSE).getAttribute("aria-busy")) === "true", {
      timeout: 10_000,
      timeoutMsg: "the answer never started streaming",
    });
    await browser.waitUntil(async () => (await doneCount()) > before, {
      timeout: 30_000,
      timeoutMsg: "the hotkey answer never finished",
    });
    await expect(lastDoneAnswer()).toHaveText(expect.stringContaining("Suggested reply"));
  });

  it("answers a question typed into Ask (MOD-003)", async () => {
    const question = "What is the capital of France?";
    const input = $('input[aria-label="Ask anything"]');
    await input.waitForDisplayed();
    await input.click();
    await input.setValue(question);
    await browser.keys("Enter");
    // A new question replaces the panel's exchanges, so wait for the one showing it.
    await browser.waitUntil(
      async () => {
        const ex = lastDoneAnswer();
        return (await ex.isExisting()) && (await ex.getText()).includes(question);
      },
      { timeout: 30_000, timeoutMsg: "the Ask answer never finished" },
    );
    await expect(lastDoneAnswer()).toHaveText(expect.stringContaining("Suggested reply"));
    await expect(input).toHaveValue("");
  });

  it("toggles click-through with the hotkey (OVL-004)", async () => {
    expect((await invoke<OverlayState>("overlay_get")).clickThrough).toBe(false);

    pressHotkey("^+t");
    await browser.waitUntil(async () => (await invoke<OverlayState>("overlay_get")).clickThrough, {
      timeoutMsg: "click-through did not turn on",
    });
    await expect($(BADGE)).toBeDisplayed();

    pressHotkey("^+t");
    await browser.waitUntil(async () => !(await invoke<OverlayState>("overlay_get")).clickThrough, {
      timeoutMsg: "click-through did not turn off",
    });
    await expect($(BADGE)).not.toBeExisting();
  });
});
