import { describe, expect, it } from "vitest";
import { act, render, screen } from "@testing-library/react";
import { ipc } from "@/lib/ipc";
import { emit } from "@/lib/ipc-mock";
import { App } from "./App";
import { CaptureWarning } from "./CaptureWarning";

describe("overlay", () => {
  it("shows no capture warning when exclusion worked", () => {
    const { container } = render(<CaptureWarning status="excluded" />);
    expect(container).toBeEmptyDOMElement();
  });

  it("warns about the black box on WDA_MONITOR fallback", () => {
    render(<CaptureWarning status="monitor_fallback" />);
    expect(screen.getByRole("alert")).toHaveTextContent(/black box/);
  });

  it("warns that the panel is visible when exclusion failed", () => {
    render(<CaptureWarning status="failed" />);
    expect(screen.getByRole("alert")).toHaveTextContent(/visible in screen shares/);
  });

  it("focuses the Ask input when the Ask hotkey fires", async () => {
    render(<App />);
    expect(screen.queryByRole("textbox", { name: "Ask anything" })).toBeNull();
    await act(async () => {
      await Promise.resolve();
      emit("hotkey://action", { action: "ask" });
    });
    expect(screen.getByRole("textbox", { name: "Ask anything" })).toHaveFocus();
  });

  it("shows the setup prompt when an AI hotkey fires with no provider (HKY-004)", async () => {
    render(<App />);
    await act(async () => {
      await Promise.resolve();
      emit("error://user", {
        code: "not_configured",
        message: "Add an AI provider to get started.",
        action: { type: "open_settings", section: "providers" },
      });
    });
    expect(screen.getByRole("status")).toHaveTextContent("Add an AI provider to get started.");
    await act(async () => {
      screen.getByRole("button", { name: "Open settings" }).click();
      await Promise.resolve();
    });
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("shows pause/resume in the header (AUD-007, F-AU-08)", async () => {
    render(<App />);
    expect(await screen.findByText("listening")).toBeInTheDocument();
    await act(async () => {
      screen.getByRole("button", { name: "Pause" }).click();
      await Promise.resolve();
    });
    expect(screen.getByText("paused")).toBeInTheDocument();
    expect(screen.queryByText("listening")).toBeNull();
    await act(async () => {
      screen.getByRole("button", { name: "Resume" }).click();
      await Promise.resolve();
    });
    expect(screen.getByText("listening")).toBeInTheDocument();
  });

  it("shows a disconnected channel from state://listening (REL-002)", async () => {
    render(<App />);
    await screen.findByText("listening");
    act(() => emit("state://listening", { mic: "disconnected", system: "listening" }));
    expect(screen.getByText("You: disconnected")).toBeInTheDocument();
    act(() => emit("state://listening", { mic: "listening", system: "listening" }));
    expect(screen.queryByText("You: disconnected")).toBeNull();
  });

  it("shows the click-through indicator from state://overlay", async () => {
    render(<App />);
    expect(await screen.findByText("fast")).toBeInTheDocument();
    expect(screen.queryByText("click-through")).toBeNull();
    // The mock emits state://overlay, as the Core does.
    await act(() => ipc.overlaySet({ clickThrough: true, opacity: null, layout: null }));
    expect(screen.getByText("click-through")).toBeInTheDocument();
    await act(() => ipc.overlaySet({ clickThrough: false, opacity: null, layout: null }));
    expect(screen.queryByText("click-through")).toBeNull();
  });
});
