import { beforeEach, describe, expect, it } from "vitest";
import { act, renderHook, waitFor } from "@testing-library/react";
import { ipc } from "@/lib/ipc";
import { failNextSettingsSet, resetMockData } from "@/lib/ipc-mock/data";
import { useSettingsStore } from "./store";

beforeEach(() => resetMockData());

describe("settings store", () => {
  it("saves through settings_set and keeps the saved copy", async () => {
    const { result } = renderHook(() => useSettingsStore());
    await waitFor(() => expect(result.current.api).not.toBeNull());
    let err: unknown;
    await act(async () => {
      err = await result.current.api?.save((s) => ({ ...s, launchAtStartup: true }));
    });
    expect(err).toBeNull();
    expect(result.current.api?.settings.launchAtStartup).toBe(true);
    expect(result.current.status.kind).toBe("saved");
    expect((await ipc.settingsGet()).launchAtStartup).toBe(true);
  });

  it("rolls back and reports the error when the save fails", async () => {
    const { result } = renderHook(() => useSettingsStore());
    await waitFor(() => expect(result.current.api).not.toBeNull());
    failNextSettingsSet({ code: "internal", message: "Disk is full.", action: null });
    let err: unknown;
    await act(async () => {
      err = await result.current.api?.save((s) => ({ ...s, launchAtStartup: true }));
    });
    expect(err).toMatchObject({ message: "Disk is full." });
    expect(result.current.api?.settings.launchAtStartup).toBe(false);
    expect(result.current.status).toMatchObject({ kind: "error" });
  });

  it("applies queued saves in order on top of each other", async () => {
    const { result } = renderHook(() => useSettingsStore());
    await waitFor(() => expect(result.current.api).not.toBeNull());
    await act(async () => {
      const api = result.current.api;
      await Promise.all([
        api?.save((s) => ({ ...s, launchAtStartup: true })),
        api?.save((s) => ({ ...s, personal: { enabled: false } })),
      ]);
    });
    const saved = await ipc.settingsGet();
    expect(saved.launchAtStartup).toBe(true);
    expect(saved.personal.enabled).toBe(false);
  });
});
