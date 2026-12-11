import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ipc } from "@/lib/ipc";
import { MOCK_SESSION_IDS, resetMockData } from "@/lib/ipc-mock/data";
import { App } from "./App";
import { formatDuration, formatOffset } from "./format";

const list = () => screen.findByRole("list", { name: "Session list" });
const rows = async () =>
  within(await list())
    .queryAllByRole("button")
    .map((b) => b.querySelector("span span")?.textContent);

beforeEach(() => resetMockData());
afterEach(() => vi.restoreAllMocks());

describe("Session library: list and search (SES-005)", () => {
  it("lists sessions with title, duration and summary line, and opens the first one", async () => {
    render(<App />);
    await waitFor(async () => expect(await rows()).toEqual(["Weekly sync", "Session 20 Nov 2026 09:30"]));
    const items = within(await list()).getAllByRole("button");
    expect(items[0]).toHaveTextContent(/42 min/);
    expect(items[0]).toHaveTextContent("Weekly sync: agreed to ship the beta on Friday.");
    expect(items[1]).toHaveTextContent("No notes yet");
    expect(await screen.findByRole("heading", { name: "Weekly sync", level: 2 })).toBeInTheDocument();
  });

  it("searches transcripts and notes, not just titles", async () => {
    const user = userEvent.setup();
    const spy = vi.spyOn(ipc, "sessionList");
    render(<App />);
    await screen.findByRole("heading", { name: "Weekly sync", level: 2 });

    // "budget" only appears in the second session's transcript.
    await user.type(screen.getByRole("searchbox", { name: "Search sessions" }), "budget");
    await waitFor(async () => expect(await rows()).toEqual(["Session 20 Nov 2026 09:30"]));
    expect(spy).toHaveBeenLastCalledWith(50, 0, "budget");
    // The selection follows the results.
    expect(
      await screen.findByRole("heading", { name: "Session 20 Nov 2026 09:30", level: 2 }),
    ).toBeInTheDocument();

    // "release notes" only appears in the first session's notes.
    await user.clear(screen.getByRole("searchbox"));
    await user.type(screen.getByRole("searchbox"), "release notes");
    await waitFor(async () => expect(await rows()).toEqual(["Weekly sync"]));

    await user.clear(screen.getByRole("searchbox"));
    await user.type(screen.getByRole("searchbox"), "nothing like this");
    expect(await screen.findByText("No sessions match “nothing like this”.")).toBeInTheDocument();

    await user.clear(screen.getByRole("searchbox"));
    await waitFor(async () => expect(await rows()).toHaveLength(2));
  });

  it("debounces typing into one search", async () => {
    const user = userEvent.setup();
    render(<App />);
    await screen.findByRole("heading", { name: "Weekly sync", level: 2 });
    const spy = vi.spyOn(ipc, "sessionList");
    await user.type(screen.getByRole("searchbox"), "sync");
    await waitFor(() => expect(spy).toHaveBeenCalledWith(50, 0, "sync"));
    expect(spy.mock.calls.length).toBeLessThan(4);
  });
});

describe("Session library: rename (SES-005)", () => {
  it("renames through session_rename and updates the list and header", async () => {
    const user = userEvent.setup();
    const spy = vi.spyOn(ipc, "sessionRename");
    render(<App />);
    await user.click(await screen.findByRole("button", { name: "Rename" }));
    const input = screen.getByRole("textbox", { name: "Session title" });
    await user.clear(input);
    await user.type(input, "Beta go/no-go{Enter}");

    expect(spy).toHaveBeenCalledWith(MOCK_SESSION_IDS.sync, "Beta go/no-go");
    expect(await screen.findByRole("heading", { name: "Beta go/no-go", level: 2 })).toBeInTheDocument();
    expect(await rows()).toContain("Beta go/no-go");
    expect((await ipc.sessionGet(MOCK_SESSION_IDS.sync)).summary.title).toBe("Beta go/no-go");
  });

  it("refuses an empty title and Escape cancels", async () => {
    const user = userEvent.setup();
    const spy = vi.spyOn(ipc, "sessionRename");
    render(<App />);
    await user.click(await screen.findByRole("button", { name: "Rename" }));
    const input = screen.getByRole("textbox", { name: "Session title" });
    await user.clear(input);
    await user.type(input, "   {Enter}");
    expect(screen.getByRole("alert")).toHaveTextContent("Give the session a title.");
    expect(spy).not.toHaveBeenCalled();

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("textbox", { name: "Session title" })).not.toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Weekly sync", level: 2 })).toBeInTheDocument();
  });

  it("shows the backend's error when renaming fails", async () => {
    const user = userEvent.setup();
    vi.spyOn(ipc, "sessionRename").mockRejectedValueOnce({
      code: "storage",
      message: "Veilr couldn't save the change. Try again.",
      action: null,
    });
    render(<App />);
    await user.click(await screen.findByRole("button", { name: "Rename" }));
    await user.type(screen.getByRole("textbox", { name: "Session title" }), " 2{Enter}");
    expect(await screen.findByRole("alert")).toHaveTextContent("Veilr couldn't save the change. Try again.");
    expect(screen.getByRole("textbox", { name: "Session title" })).toBeInTheDocument();
  });
});

describe("Session library: detail, delete, export, regenerate", () => {
  it("shows notes, transcript and AI answers", async () => {
    const user = userEvent.setup();
    render(<App />);
    expect(await screen.findByRole("heading", { name: "Decisions" })).toBeInTheDocument();

    await user.click(screen.getByRole("tab", { name: "Transcript (3)" }));
    const transcript = screen.getByRole("list", { name: "Transcript" });
    expect(within(transcript).getAllByRole("listitem")).toHaveLength(3);
    expect(within(transcript).getAllByText("Them")).toHaveLength(2);
    expect(within(transcript).getByText("0:05")).toBeInTheDocument();

    await user.click(screen.getByRole("tab", { name: "AI answers (1)" }));
    const answers = screen.getByRole("list", { name: "AI answers" });
    expect(within(answers).getByText("What should I say?")).toBeInTheDocument();
    expect(within(answers).getByText("release notes").tagName).toBe("STRONG");
  });

  it("deletes after confirmation and selects the next session", async () => {
    const user = userEvent.setup();
    const spy = vi.spyOn(ipc, "sessionDelete");
    render(<App />);
    await user.click(await screen.findByRole("button", { name: "Delete…" }));
    const dialog = screen.getByRole("alertdialog", { name: "Delete this session?" });
    await user.click(within(dialog).getByRole("button", { name: "Delete session" }));

    expect(spy).toHaveBeenCalledWith(MOCK_SESSION_IDS.sync);
    expect(await screen.findByText("Session deleted.")).toBeInTheDocument();
    expect(await rows()).toEqual(["Session 20 Nov 2026 09:30"]);
    expect(
      await screen.findByRole("heading", { name: "Session 20 Nov 2026 09:30", level: 2 }),
    ).toBeInTheDocument();
  });

  it("exports as plain text without AI answers", async () => {
    const user = userEvent.setup();
    const spy = vi.spyOn(ipc, "sessionExport");
    render(<App />);
    await screen.findByRole("heading", { name: "Weekly sync", level: 2 });
    await user.selectOptions(screen.getByRole("combobox", { name: "Export format" }), "text");
    await user.click(screen.getByRole("switch", { name: "Include AI answers" }));
    await user.click(screen.getByRole("button", { name: "Export" }));

    expect(spy).toHaveBeenCalledWith(MOCK_SESSION_IDS.sync, {
      format: "text",
      includeExchanges: false,
      path: null,
    });
    expect(await screen.findByText(/Exported to .*\.txt$/)).toBeInTheDocument();
  });

  it("generates missing notes and shows them when notes://ready arrives", async () => {
    const user = userEvent.setup();
    const spy = vi.spyOn(ipc, "sessionRegenerateNotes");
    render(<App />);
    await user.click(await screen.findByRole("button", { name: /Session 20 Nov 2026 09:30/ }));
    expect(await screen.findByText(/This session has no notes/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Generate notes" }));
    expect(spy).toHaveBeenCalledWith(MOCK_SESSION_IDS.interview);
    expect(screen.getByRole("button", { name: "Writing notes…" })).toBeDisabled();

    expect(
      await screen.findByText(/Discussed: Can you walk me through/, { selector: "p" }),
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Regenerate notes" })).toBeEnabled();
    // The list's summary line updates too.
    expect(within(await list()).getByText(/Discussed: Can you walk me through/)).toBeInTheDocument();
  });

  it("shows an error when regenerating fails", async () => {
    const user = userEvent.setup();
    vi.spyOn(ipc, "sessionRegenerateNotes").mockRejectedValueOnce({
      code: "internal",
      message: "Notes for this session are already being written.",
      action: null,
    });
    render(<App />);
    await user.click(await screen.findByRole("button", { name: "Regenerate notes" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Couldn't write the notes. Notes for this session are already being written.",
    );
    expect(screen.getByRole("button", { name: "Regenerate notes" })).toBeEnabled();
  });
});

describe("format helpers", () => {
  it("formats durations and offsets", () => {
    expect(formatDuration(20_000)).toBe("Under 1 min");
    expect(formatDuration(42 * 60_000)).toBe("42 min");
    expect(formatDuration(65 * 60_000)).toBe("1 h 5 min");
    expect(formatDuration(120 * 60_000)).toBe("2 h");
    expect(formatOffset(5_000)).toBe("0:05");
    expect(formatOffset(3_725_000)).toBe("1:02:05");
  });
});

describe("Session library: fix a word", () => {
  it("saves a word correction and regenerates the notes", async () => {
    const user = userEvent.setup();
    const regen = vi.spyOn(ipc, "sessionRegenerateNotes");
    render(<App />);
    await screen.findByRole("heading", { name: "Weekly sync", level: 2 });
    await user.click(screen.getByRole("button", { name: "Fix a word" }));
    const form = screen.getByRole("form", { name: "Fix a word" });
    await user.type(within(form).getByLabelText("Written as"), "veiler");
    await user.type(within(form).getByLabelText("Should be"), "Veilr");
    await user.click(within(form).getByRole("button", { name: "Save and regenerate notes" }));

    expect(await screen.findByText('"veiler" will be written as "Veilr" from now on.')).toBeInTheDocument();
    expect((await ipc.settingsGet()).stt.corrections).toEqual([{ correct: "Veilr", heardAs: ["veiler"] }]);
    expect(regen).toHaveBeenCalledWith(MOCK_SESSION_IDS.sync);
  });

  it("fills in the selected text and shows save errors", async () => {
    const user = userEvent.setup();
    vi.spyOn(window, "getSelection").mockReturnValue({ toString: () => "  cooper   netties " } as Selection);
    vi.spyOn(ipc, "sttCorrectionAdd").mockRejectedValueOnce({
      code: "internal",
      message: "You can keep up to 500 word corrections. Remove some first.",
      action: null,
    });
    render(<App />);
    await screen.findByRole("heading", { name: "Weekly sync", level: 2 });
    await user.click(screen.getByRole("button", { name: "Fix a word" }));
    const form = screen.getByRole("form", { name: "Fix a word" });
    expect(within(form).getByLabelText("Written as")).toHaveValue("cooper netties");
    await user.type(within(form).getByLabelText("Should be"), "Kubernetes");
    await user.click(within(form).getByRole("button", { name: "Save and regenerate notes" }));
    expect(await within(form).findByRole("alert")).toHaveTextContent("up to 500 word corrections");

    await user.click(within(form).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("form", { name: "Fix a word" })).not.toBeInTheDocument();
  });
});
