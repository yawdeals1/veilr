import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ipc } from "@/lib/ipc";
import { resetMockData } from "@/lib/ipc-mock/data";
import { App as SettingsApp } from "../settings/App";
import { App } from "./App";

const steps = () => screen.getByRole("navigation", { name: "Setup steps" });
const h2 = (name: string) => screen.findByRole("heading", { name, level: 2 });

beforeEach(() => resetMockData());
afterEach(() => vi.restoreAllMocks());

describe("Onboarding wizard (ONB-001, ONB-002)", () => {
  it("can't get past the responsible-use notice without acknowledging it", async () => {
    const user = userEvent.setup();
    render(<App />);
    expect(await h2("Welcome to Veilr")).toBeInTheDocument();

    expect(screen.queryByRole("button", { name: "Skip" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Continue" })).toBeDisabled();
    for (const label of [
      "Audio devices",
      "Transcription",
      "AI provider",
      "Hotkeys",
      "Capture test",
      "Done",
    ]) {
      expect(within(steps()).getByRole("button", { name: label })).toBeDisabled();
    }
    expect(screen.getByText(/This step can't be skipped/)).toBeInTheDocument();

    await user.click(screen.getByRole("checkbox", { name: /I understand and will use Veilr responsibly/ }));
    expect(screen.getByRole("button", { name: "Continue" })).toBeEnabled();
    expect(within(steps()).getByRole("button", { name: "Hotkeys" })).toBeEnabled();
  });

  it("completes every step in the browser with mocks, skipping one", async () => {
    const user = userEvent.setup();
    const setSpy = vi.spyOn(ipc, "settingsSet");
    const openSpy = vi.spyOn(ipc, "windowOpen");
    const captureSpy = vi.spyOn(ipc, "captureTest");
    render(<App />);

    await user.click(await screen.findByRole("checkbox", { name: /I understand/ }));
    await user.click(screen.getByRole("button", { name: "Continue" }));

    // Devices and level test.
    expect(await h2("Audio devices")).toBeInTheDocument();
    expect(screen.getByRole("meter", { name: "Microphone level" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Next" }));

    // Transcription choice: skipped.
    expect(await h2("Transcription")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Skip" }));
    expect(within(steps()).getByRole("button", { name: /Transcription\s*Skipped/ })).toBeInTheDocument();

    // Provider key, tiers and test.
    expect(await h2("Providers")).toBeInTheDocument();
    expect(await h2("Models")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Next" }));

    // Hotkey overview.
    expect(await h2("Hotkeys")).toBeInTheDocument();
    expect(screen.getByText("Ctrl+Enter")).toBeInTheDocument();
    expect(screen.getByText("Ctrl+\\")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Next" }));

    // Capture test.
    expect(await h2("Capture test")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Run capture test" }));
    expect(captureSpy).toHaveBeenCalledOnce();
    expect(await screen.findByText("The panel was hidden from the capture.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Next" }));

    // Finish.
    expect(await h2("You're ready")).toBeInTheDocument();
    expect(screen.getByText(/You skipped: transcription\./)).toBeInTheDocument();
    expect(screen.getByText("Step 7 of 7")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Finish" }));

    expect(await screen.findByRole("heading", { name: "Setup complete" })).toBeInTheDocument();
    expect(setSpy).toHaveBeenLastCalledWith(expect.objectContaining({ onboardingComplete: true }));
    expect((await ipc.settingsGet()).onboardingComplete).toBe(true);
    expect(openSpy).toHaveBeenCalledWith("overlay");
  });

  it("Back returns to the previous step and Next clears a skip", async () => {
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByRole("checkbox", { name: /I understand/ }));
    await user.click(screen.getByRole("button", { name: "Continue" }));
    await user.click(await screen.findByRole("button", { name: "Skip" }));
    expect(within(steps()).getByRole("button", { name: /Audio devices\s*Skipped/ })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Back" }));
    expect(await h2("Audio devices")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Next" }));
    expect(within(steps()).getByRole("button", { name: "Audio devices" })).toBeInTheDocument();
  });

  it("when revisited after setup, any step can be opened directly (F-ON-02)", async () => {
    const user = userEvent.setup();
    const s = await ipc.settingsGet();
    await ipc.settingsSet({ ...s, onboardingComplete: true });
    render(<App />);
    await waitFor(() => expect(within(steps()).getByRole("button", { name: "Capture test" })).toBeEnabled());
    expect(screen.getByRole("checkbox", { name: /I understand/ })).toBeChecked();
    await user.click(within(steps()).getByRole("button", { name: "Capture test" }));
    expect(await h2("Capture test")).toBeInTheDocument();
  });

  it("shows a save error instead of finishing", async () => {
    const user = userEvent.setup();
    vi.spyOn(ipc, "settingsSet").mockRejectedValueOnce({
      code: "storage",
      message: "Veilr couldn't save settings. Check free disk space.",
      action: null,
    });
    render(<App />);
    await user.click(await screen.findByRole("checkbox", { name: /I understand/ }));
    await user.click(within(steps()).getByRole("button", { name: "Done" }));
    await user.click(await screen.findByRole("button", { name: "Finish" }));
    expect(await screen.findAllByText(/Check free disk space/)).not.toHaveLength(0);
    expect(screen.queryByRole("heading", { name: "Setup complete" })).not.toBeInTheDocument();
  });

  it("Settings › About reopens the setup guide", async () => {
    const user = userEvent.setup();
    const openSpy = vi.spyOn(ipc, "windowOpen");
    history.replaceState(null, "", "#about");
    render(<SettingsApp />);
    await user.click(await screen.findByRole("button", { name: "Open setup" }));
    expect(openSpy).toHaveBeenCalledWith("onboarding");
  });
});
