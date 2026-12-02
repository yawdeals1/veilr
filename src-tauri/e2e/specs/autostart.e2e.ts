// A5-06 (F-PR-06): launch at startup is off by default, and the setting adds and removes
// the per-user Run entry Windows reads at sign-in.
import { spawnSync } from "node:child_process";
import { browser, expect } from "@wdio/globals";
import { invoke, waitForPanel } from "../helpers";

const RUN_KEY = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run";

/** The `Veilr` value under the Run key, or null when there is none. */
function runEntry(): string | null {
  const r = spawnSync("reg", ["query", RUN_KEY, "/v", "Veilr"], { encoding: "utf8" });
  if (r.status !== 0) return null;
  const line = r.stdout.split(/\r?\n/).find((l) => l.includes("Veilr"));
  return line?.split("REG_SZ")[1]?.trim() ?? null;
}

interface Settings {
  launchAtStartup: boolean;
}

async function setLaunch(on: boolean): Promise<void> {
  const s = await invoke<Settings>("settings_get");
  await invoke("settings_set", { settings: { ...s, launchAtStartup: on } });
}

describe("launch at startup", () => {
  before(async () => {
    await waitForPanel();
    // Only the Settings, Library and onboarding windows may read and write settings.
    const overlay = await browser.getWindowHandle();
    await invoke("window_open", { window: "settings" });
    await browser.waitUntil(async () => (await browser.getWindowHandles()).length > 1, {
      timeoutMsg: "the Settings window never opened",
    });
    const settings = (await browser.getWindowHandles()).find((h) => h !== overlay)!;
    await browser.switchToWindow(settings);
  });

  after(async () => {
    await setLaunch(false);
  });

  it("is off by default and leaves no Run entry", async () => {
    expect((await invoke<Settings>("settings_get")).launchAtStartup).toBe(false);
    await browser.waitUntil(async () => runEntry() === null, {
      timeoutMsg: "a Run entry exists with the setting off",
    });
  });

  it("adds the Run entry when turned on and removes it when turned off", async () => {
    await setLaunch(true);
    await browser.waitUntil(async () => runEntry() !== null, {
      timeoutMsg: "no Run entry after turning launch at startup on",
    });
    expect(runEntry()).toContain("veilr.exe");

    await setLaunch(false);
    await browser.waitUntil(async () => runEntry() === null, {
      timeoutMsg: "the Run entry stayed after turning launch at startup off",
    });
  });
});
