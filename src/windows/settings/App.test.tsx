import { beforeEach, describe, expect, it } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { resetMockData } from "@/lib/ipc-mock/data";
import { App } from "./App";

const LABELS = [
  "Providers",
  "Models",
  "Transcription",
  "Audio devices",
  "Hotkeys",
  "Personal context",
  "Sessions and privacy",
  "Appearance",
  "Advanced",
  "About",
];

beforeEach(() => {
  resetMockData();
  history.replaceState(null, "", "#");
});

describe("Settings window shell (SET-004)", () => {
  it("lists every section in order and opens each one", async () => {
    render(<App />);
    const tabs = await screen.findAllByRole("tab");
    expect(tabs.map((t) => t.textContent)).toEqual(LABELS);
    for (const label of LABELS) {
      await userEvent.click(screen.getByRole("tab", { name: label }));
      expect(screen.getByRole("tab", { name: label })).toHaveAttribute("aria-selected", "true");
      expect(screen.getByRole("tabpanel")).toHaveAccessibleName(label);
      expect(location.hash).toBe(`#${hashOf(label)}`);
    }
  });

  it("opens the section named in the URL hash", async () => {
    history.replaceState(null, "", "#hotkeys");
    render(<App />);
    await waitFor(() =>
      expect(screen.getByRole("tab", { name: "Hotkeys" })).toHaveAttribute("aria-selected", "true"),
    );
  });
});

function hashOf(label: string): string {
  return {
    Providers: "providers",
    Models: "models",
    Transcription: "transcription",
    "Audio devices": "audio",
    Hotkeys: "hotkeys",
    "Personal context": "personal",
    "Sessions and privacy": "privacy",
    Appearance: "appearance",
    Advanced: "advanced",
    About: "about",
  }[label] as string;
}
