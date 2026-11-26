import { describe, expect, it } from "vitest";
import { asUserError, events, ipc, isTauri } from "./ipc";
import type { ResponseEvent } from "./bindings/ResponseEvent";

describe("ipc (mock backend)", () => {
  it("uses the mock outside Tauri", () => {
    expect(isTauri()).toBe(false);
  });

  it("round-trips settings", async () => {
    const s = await ipc.settingsGet();
    expect(s.hotkeys.say).toBe("Ctrl+Enter");
    const saved = await ipc.settingsSet({ ...s, overlay: { ...s.overlay, opacity: 0.5 } });
    expect(saved.overlay.opacity).toBe(0.5);
    expect((await ipc.settingsGet()).overlay.opacity).toBe(0.5);
  });

  it("emits state://overlay on overlay_set", async () => {
    const seen: boolean[] = [];
    const off = await events.onOverlayState((s) => seen.push(s.clickThrough));
    const state = await ipc.overlaySet({ clickThrough: true, opacity: null, layout: null });
    expect(state.clickThrough).toBe(true);
    expect(seen).toEqual([true]);
    off();
  });

  it("streams an AI response in order", async () => {
    const got: ResponseEvent["type"][] = [];
    await new Promise<void>((resolve) => {
      void ipc.aiRun({ mode: "say" }, (ev) => {
        got.push(ev.type);
        if (ev.type === "done") resolve();
      });
    });
    expect(got[0]).toBe("started");
    expect(got).toContain("delta");
    expect(got.slice(-2)).toEqual(["usage", "done"]);
  });

  it("cancels an AI request", async () => {
    let last: ResponseEvent["type"] | undefined;
    const { requestId } = await ipc.aiRun({ mode: "recap" }, (ev) => (last = ev.type));
    await ipc.aiCancel(requestId);
    expect(last).toBe("cancelled");
  });

  it("rejects with a UserError for unknown sessions", async () => {
    await expect(ipc.sessionGet("missing")).rejects.toMatchObject({ code: "storage" });
  });

  it("session lifecycle emits state://session", async () => {
    const seen: Array<string | null> = [];
    const off = await events.onSessionState((s) => seen.push(s?.status ?? null));
    const s = await ipc.sessionStart("Standup");
    await ipc.sessionEnd(s.id);
    expect(seen).toEqual(["active", null]);
    off();
  });

  it("asUserError wraps unknown values", () => {
    expect(asUserError("boom")).toEqual({ code: "internal", message: "boom", action: null });
  });
});
