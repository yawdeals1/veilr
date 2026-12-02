import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ipc } from "@/lib/ipc";
import { defaultSettings, resetMockData } from "@/lib/ipc-mock/data";
import type { Settings } from "@/lib/bindings/Settings";
import { App } from "./App";
import { EXPORT_KIND, exportSettings, importSettings, looksLikeKey } from "./transfer";

const FAKE_KEYS = [
  "sk-test-000",
  "sk-ant-test-000",
  "AIzaTEST0000000000000000000000",
  "gsk_test000000000000",
];

function settingsWith(patch: Partial<Settings>): Settings {
  return { ...structuredClone(defaultSettings), ...patch };
}

beforeEach(() => resetMockData());

describe("settings export (SET-005)", () => {
  it("contains no key material, even when a key was pasted into the wrong field", async () => {
    for (const k of FAKE_KEYS) await ipc.secretSet("opencode_go", k);
    const s = settingsWith({
      providers: [
        {
          id: "openai_compat:box",
          kind: "openai_compat",
          name: "Box",
          baseUrl: "https://box.lan/v1?api_key=sk-test-000",
          requiresKey: true,
          allowInsecureHttp: false,
        },
      ],
      tiers: {
        fast: { ...defaultSettings.tiers.fast, provider: "openai_compat:box", model: "sk-ant-test-000" },
        smart: { ...defaultSettings.tiers.smart, model: "AIzaTEST0000000000000000000000" },
      },
    });
    const text = exportSettings(s, new Date("2026-12-02T10:00:00Z"));
    for (const k of FAKE_KEYS) expect(text).not.toContain(k);
    expect(text).not.toMatch(/api_key=/);
    const doc = JSON.parse(text);
    expect(doc).toMatchObject({ kind: EXPORT_KIND, exportedAt: "2026-12-02T10:00:00.000Z" });
    expect(doc.settings.providers[0]).toMatchObject({ id: "openai_compat:box", baseUrl: "" });
    expect(doc.settings.tiers.fast.model).toBe("");
  });

  it("round-trips ordinary settings unchanged", () => {
    const s = settingsWith({ launchAtStartup: true, onboardingComplete: true });
    s.hotkeys.recap = "Ctrl+Alt+R";
    s.tiers.smart = { ...s.tiers.smart, provider: "openai", model: "gpt-4.1" };
    const r = importSettings(exportSettings(s), s);
    expect(r).toEqual({ ok: true, settings: s });
  });

  it("does not treat model ids and URLs as keys", () => {
    for (const v of [
      "gpt-4.1-mini",
      "claude-sonnet-4-5-20250929",
      "https://api.openai.com/v1",
      "whisper-large-v3-turbo",
    ]) {
      expect(looksLikeKey(v)).toBe(false);
    }
    for (const k of FAKE_KEYS) expect(looksLikeKey(k)).toBe(true);
  });
});

describe("settings import", () => {
  const current = settingsWith({ onboardingComplete: true });

  it("fills missing fields, drops unknown ones and keeps onboarding state", () => {
    const r = importSettings(
      JSON.stringify({ schemaVersion: 1, launchAtStartup: true, hotkeys: { say: "Ctrl+J" }, bogus: 1 }),
      current,
    );
    if (!r.ok) throw new Error(r.error);
    expect(r.settings.launchAtStartup).toBe(true);
    expect(r.settings.hotkeys.say).toBe("Ctrl+J");
    expect(r.settings.hotkeys.ask).toBe(defaultSettings.hotkeys.ask);
    expect(r.settings.onboardingComplete).toBe(true);
    expect("bogus" in r.settings).toBe(false);
  });

  it("rejects files that aren't Veilr settings, newer versions and wrong types", () => {
    expect(importSettings("{", current)).toMatchObject({
      ok: false,
      error: expect.stringMatching(/valid JSON/),
    });
    expect(importSettings('{"hello":1}', current)).toMatchObject({ ok: false });
    expect(importSettings('{"schemaVersion":99}', current)).toMatchObject({
      ok: false,
      error: expect.stringMatching(/newer version/),
    });
    expect(importSettings('{"schemaVersion":1,"overlay":{"opacity":"high"}}', current)).toMatchObject({
      ok: false,
      error: expect.stringMatching(/wrong format/),
    });
  });
});

describe("Back up settings UI", () => {
  afterEach(() => vi.restoreAllMocks());

  it("exports a file without keys and imports one after confirmation", async () => {
    const user = userEvent.setup();
    await ipc.secretSet("opencode_go", "sk-test-000");
    let exported: Blob | null = null;
    vi.spyOn(URL, "createObjectURL").mockImplementation((b) => {
      exported = b as Blob;
      return "blob:mock";
    });
    vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});

    history.replaceState(null, "", "#advanced");
    render(<App />);
    await user.click(await screen.findByRole("button", { name: "Export settings" }));
    expect(screen.getByText("Settings exported. API keys are not included.")).toBeInTheDocument();
    const text = await (exported as unknown as Blob).text();
    expect(text).not.toContain("sk-test-000");
    expect(JSON.parse(text).kind).toBe(EXPORT_KIND);

    const file = new File([JSON.stringify({ schemaVersion: 1, launchAtStartup: true })], "backup.json", {
      type: "application/json",
    });
    await user.upload(screen.getByLabelText("Settings file to import"), file);
    await user.click(await screen.findByRole("button", { name: "Replace settings" }));
    await waitFor(async () => expect((await ipc.settingsGet()).launchAtStartup).toBe(true));
    expect(screen.getByText(/Settings imported/)).toBeInTheDocument();
  });

  it("shows why a file can't be imported", async () => {
    const user = userEvent.setup();
    history.replaceState(null, "", "#advanced");
    render(<App />);
    const input = await screen.findByLabelText("Settings file to import");
    await user.upload(input, new File(["not json"], "notes.json", { type: "application/json" }));
    expect(await screen.findByText(/isn't valid JSON/)).toBeInTheDocument();
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  });
});
