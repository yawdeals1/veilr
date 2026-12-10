import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ipc } from "@/lib/ipc";
import { resetMockData } from "@/lib/ipc-mock/data";
import { App } from "../App";
import pkgJson from "../../../../package.json?raw";

/** The app version About shows, so the test doesn't need updating on every release. */
const VERSION = (JSON.parse(pkgJson) as { version: string }).version;

function open(section: string) {
  history.replaceState(null, "", `#${section}`);
  return render(<App />);
}

/** Types `value` into a number field and commits it with Enter. */
async function setNumber(label: string, value: string) {
  const user = userEvent.setup();
  const input = await screen.findByLabelText(label);
  await user.clear(input);
  await user.type(input, `${value}{Enter}`);
}

const saved = () => ipc.settingsGet();
let setSpy: ReturnType<typeof vi.spyOn>;

beforeEach(() => {
  resetMockData();
  setSpy = vi.spyOn(ipc, "settingsSet");
});
afterEach(() => setSpy.mockRestore());

describe("Personal context section (F-PC-01..04)", () => {
  it("saves the global toggle through settings_set", async () => {
    const user = userEvent.setup();
    open("personal");
    await user.click(await screen.findByRole("switch", { name: "Use personal context" }));
    await waitFor(async () => expect((await saved()).personal.enabled).toBe(false));
    expect(setSpy).toHaveBeenCalled();
  });

  it("saves the profile, limits it to 4,000 characters and lists documents", async () => {
    const user = userEvent.setup();
    open("personal");
    const box = await screen.findByLabelText(/Your role, experience/);
    fireEvent.change(box, { target: { value: "x".repeat(4001) } });
    expect(screen.getByText("Shorten your profile to 4,000 characters or fewer.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Save profile" })).toBeDisabled();

    await user.clear(box);
    await user.type(box, "Product manager, 8 years in fintech.");
    await user.click(screen.getByRole("button", { name: "Save profile" }));
    expect(await screen.findByText("Profile saved.")).toBeInTheDocument();
    expect(screen.getByLabelText(/Your profile is saved \(36 characters\)/)).toBeInTheDocument();

    const resumePath = screen.getByLabelText("Résumé file path");
    await user.type(resumePath, "C:\\docs\\cv.png");
    await user.click(screen.getByRole("button", { name: "Add résumé" }));
    expect(screen.getByText("Pick a PDF, DOCX, TXT, MD file.")).toBeInTheDocument();
    await user.clear(resumePath);
    await user.type(resumePath, "C:\\docs\\cv.pdf");
    await user.click(screen.getByRole("button", { name: "Add résumé" }));
    expect(await screen.findByRole("group", { name: "cv.pdf" })).toBeInTheDocument();

    await user.type(screen.getByLabelText("Document file path"), "C:\\docs\\job.md");
    await user.click(screen.getByRole("button", { name: "Add document" }));
    const job = await screen.findByRole("group", { name: "job.md" });
    await user.click(within(job).getByRole("button", { name: "Remove job.md" }));
    await waitFor(() => expect(screen.queryByRole("group", { name: "job.md" })).not.toBeInTheDocument());
    expect((await ipc.personalList()).map((d) => d.name).sort()).toEqual(["About me", "cv.pdf"]);
  });
});

describe("Sessions and privacy section (SES-008, SES-009)", () => {
  it("saves retention and screenshot settings", async () => {
    const user = userEvent.setup();
    open("privacy");
    await user.selectOptions(await screen.findByLabelText("Keep sessions"), "days");
    await waitFor(async () => expect((await saved()).privacy.retentionDays).toBe(30));
    await setNumber("Delete sessions older than", "0");
    expect(screen.getByText("Enter a number between 1 and 3650.")).toBeInTheDocument();
    await setNumber("Delete sessions older than", "90");
    await user.click(screen.getByRole("switch", { name: "Keep screenshots with sessions" }));
    await waitFor(async () =>
      expect((await saved()).privacy).toEqual({ retentionDays: 90, attachScreenshotsToSession: true }),
    );
    await user.selectOptions(screen.getByLabelText("Keep sessions"), "forever");
    await waitFor(async () => expect((await saved()).privacy.retentionDays).toBeNull());
  });

  it("deletes all data only after confirmation", async () => {
    const user = userEvent.setup();
    const wipe = vi.spyOn(ipc, "dataWipe");
    open("privacy");
    await user.click(await screen.findByRole("button", { name: "Delete all data…" }));
    const dialog = screen.getByRole("alertdialog", { name: "Delete all data?" });
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(wipe).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "Delete all data…" }));
    await user.click(screen.getByRole("switch", { name: "Also delete downloaded Whisper models" }));
    await user.click(screen.getByRole("button", { name: "Delete everything" }));
    expect(await screen.findByText("All Veilr data was deleted.")).toBeInTheDocument();
    expect(wipe).toHaveBeenCalledWith(true);
    expect(await ipc.sessionList()).toEqual([]);
    wipe.mockRestore();
  });
});

describe("Appearance section", () => {
  it("saves every panel and window setting", async () => {
    const user = userEvent.setup();
    open("appearance");
    const opacity = await screen.findByLabelText("Opacity");
    fireEvent.change(opacity, { target: { value: "70" } });
    fireEvent.pointerUp(opacity);
    await user.selectOptions(screen.getByLabelText("Layout"), "compact");
    await setNumber("Text size", "21");
    expect(screen.getByText("Enter a number between 12 and 20.")).toBeInTheDocument();
    await setNumber("Text size", "16");
    await user.selectOptions(screen.getByLabelText("Theme"), "system");
    await user.click(screen.getByRole("switch", { name: "Hide Settings and Library from screen sharing" }));
    await user.click(screen.getByRole("switch", { name: "Start Veilr when Windows starts" }));
    await waitFor(async () => {
      const s = await saved();
      expect(s.overlay).toMatchObject({
        opacity: 0.7,
        layout: "compact",
        fontSizePx: 16,
        theme: "system",
        excludeSettingsFromCapture: false,
      });
      expect(s.launchAtStartup).toBe(true);
    });
  });
});

describe("Advanced section", () => {
  it("saves context windows, budgets, timeouts and threads", async () => {
    const user = userEvent.setup();
    open("advanced");
    await setNumber("What should I say", "60");
    await setNumber("Smart assist", "150");
    await setNumber("Ask anything", "90");
    await setNumber("Fast tier input budget", "6000");
    await setNumber("Smart tier input budget", "40000");
    await setNumber("Connect", "5");
    await setNumber("First word, Fast tier", "20");
    await setNumber("First word, Smart tier", "45");
    await setNumber("Pause while streaming", "25");
    await user.click(screen.getByRole("switch", { name: "Choose threads automatically" }));
    await setNumber("Whisper threads", "6");
    await waitFor(async () => {
      const s = await saved();
      expect(s.context).toEqual({
        sayWindowSec: 60,
        assistWindowSec: 150,
        askWindowSec: 90,
        fastBudgetTokens: 6000,
        smartBudgetTokens: 40000,
      });
      expect(s.timeouts).toEqual({
        connectSec: 5,
        firstTokenFastSec: 20,
        firstTokenSmartSec: 45,
        idleSec: 25,
      });
      expect(s.stt.threads).toBe(6);
    });
  });
});

describe("About section", () => {
  it("shows the version, license and responsible-use notice", async () => {
    open("about");
    expect(await screen.findByText(VERSION)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "MIT License" })).toHaveAttribute(
      "href",
      "https://github.com/yawdeals1/veilr/blob/main/LICENSE",
    );
    expect(screen.getByText(/best-effort and not guaranteed/)).toBeInTheDocument();
  });
});
