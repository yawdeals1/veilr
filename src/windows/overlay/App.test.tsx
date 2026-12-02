import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { ipc } from "@/lib/ipc";
import { emit } from "@/lib/ipc-mock";
import { failNextAiRun, setMockOverlay, startHotkeyRequest } from "@/lib/ipc-mock/overlay";
import type { AiRunRequest } from "@/lib/bindings/AiRunRequest";
import type { ThreadId } from "@/lib/bindings/ThreadId";
import { App } from "./App";
import { CaptureWarning } from "./CaptureWarning";

/** Lets the mock's async IPC hops settle. */
const settle = () => act(async () => void (await Promise.resolve()));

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
    await settle();
    const input = screen.getByRole("textbox", { name: "Ask anything" });
    expect(input).not.toHaveFocus();
    act(() => emit("hotkey://action", { action: "ask" }));
    expect(input).toHaveFocus();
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

  it("says when meeting notes are ready and opens the library (SES-004, J-02)", async () => {
    const open = vi.spyOn(ipc, "windowOpen");
    render(<App />);
    await settle();
    expect(screen.queryByText(/notes are ready/)).toBeNull();
    act(() => emit("notes://ready", { sessionId: "00000000-0000-0000-0000-000000000001" }));
    expect(screen.getByText(/notes are ready/)).toBeInTheDocument();
    await act(async () => {
      screen.getByRole("button", { name: "Open library" }).click();
      await Promise.resolve();
    });
    expect(open).toHaveBeenCalledWith("library");
    expect(screen.queryByText(/notes are ready/)).toBeNull();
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

describe("overlay layout (A4-01, USA-004)", () => {
  it("shows listening per channel, session, tier and click-through in the header", async () => {
    render(<App />);
    await settle();
    const header = screen.getByRole("banner");
    expect(within(header).getByText("listening")).toBeInTheDocument();
    expect(within(header).getByTitle("You: Listening")).toBeInTheDocument();
    expect(within(header).getByTitle("Them: Listening")).toBeInTheDocument();
    expect(within(header).getByText("no session")).toBeInTheDocument();
    expect(within(header).getByText("fast")).toHaveAttribute("aria-current", "true");

    await act(async () => {
      emit("state://session", {
        id: "s1",
        title: "Standup",
        status: "active",
        startedAt: new Date().toISOString(),
        endedAt: null,
        durationMs: 0,
        sttEngine: "whisper_local",
        summaryLine: null,
        personalContextOn: false,
      });
      emit("opencode_go://usage", {
        warning: true,
        fiveHour: { used: 93, limit: 100, resetsAt: null },
        weekly: { used: 10, limit: 100, resetsAt: null },
        monthly: { used: 1, limit: 100, resetsAt: null },
      });
    });
    expect(within(header).getByText("session")).toHaveAttribute("title", "Standup");
    expect(within(header).getByText("Go 93%")).toBeInTheDocument();
    act(() => emit("state://session", null));
  });

  it("compact layout shows only the header and response; Ask still opens the input", async () => {
    render(<App />);
    await settle();
    expect(screen.getByRole("region", { name: "Transcript" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Say" })).toBeInTheDocument();

    await act(async () => {
      screen.getByRole("button", { name: "Compact panel" }).click();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.queryByRole("region", { name: "Transcript" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Say" })).toBeNull();
    expect(screen.queryByRole("textbox", { name: "Ask anything" })).toBeNull();
    expect(screen.getByRole("region", { name: "Response" })).toBeInTheDocument();

    act(() => emit("hotkey://action", { action: "ask" }));
    expect(screen.getByRole("textbox", { name: "Ask anything" })).toHaveFocus();

    await act(async () => {
      screen.getByRole("button", { name: "Expand panel" }).click();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.getByRole("region", { name: "Transcript" })).toBeInTheDocument();
  });

  it("shows live transcript lines from transcript://segment", async () => {
    render(<App />);
    await settle();
    act(() =>
      emit("transcript://segment", {
        sessionId: "any",
        segmentId: "t1",
        channel: "them",
        text: "What's your timeline?",
        isFinal: true,
        tStartMs: 0,
        tEndMs: 900,
        isEcho: false,
      }),
    );
    const transcript = screen.getByRole("region", { name: "Transcript" });
    expect(within(transcript).getByText("What's your timeline?").closest("li")).toHaveTextContent("Them:");
  });
});

describe("responses (A4-02, A4-03, A4-05)", () => {
  let writeText: ReturnType<typeof vi.fn>;

  beforeEach(() => {
    vi.useFakeTimers({
      toFake: [
        "setTimeout",
        "clearTimeout",
        "setInterval",
        "clearInterval",
        "requestAnimationFrame",
        "cancelAnimationFrame",
      ],
    });
    writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
  const response = () => screen.getByRole("region", { name: "Response" });

  async function startSay() {
    render(<App />);
    await advance(0);
    act(() => screen.getByRole("button", { name: "Say" }).click());
    await advance(0);
  }

  it("streams Markdown with mode, tier and model (MOD-007)", async () => {
    await startSay();
    await advance(2000);
    const r = within(response());
    expect(r.getByText("Say")).toBeInTheDocument();
    expect(r.getByText("fast")).toBeInTheDocument();
    expect(r.getByText("mock-fast")).toBeInTheDocument();
    expect(r.getByText("Suggested reply:").tagName).toBe("STRONG");
    expect(response().querySelector("pre code")).toHaveTextContent("def answer():");
    expect(r.getByRole("button", { name: "Copy" })).toBeInTheDocument();
  });

  it("Cancel stops the stream within 200 ms (F-AI-07)", async () => {
    const aiCancel = vi.spyOn(ipc, "aiCancel");
    await startSay();
    await advance(450);
    const before = response().textContent ?? "";
    expect(before).toContain("Suggested");

    act(() => within(response()).getByRole("button", { name: "Cancel" }).click());
    await advance(200);
    expect(within(response()).getByText("Cancelled")).toBeInTheDocument();
    expect(aiCancel).toHaveBeenCalledTimes(1);
    const frozen = response().textContent;
    await advance(2000);
    expect(response().textContent).toBe(frozen);
    expect(frozen).not.toContain("def answer");
  });

  it("Esc and the cancel hotkey both cancel", async () => {
    await startSay();
    await advance(400);
    act(() => void fireEvent.keyDown(document.body, { key: "Escape" }));
    expect(within(response()).getByText("Cancelled")).toBeInTheDocument();

    act(() => screen.getByRole("button", { name: "Recap" }).click());
    await advance(400);
    expect(within(response()).queryByText("Cancelled")).toBeNull();
    act(() => emit("hotkey://action", { action: "cancel" }));
    expect(within(response()).getByText("Cancelled")).toBeInTheDocument();
  });

  it("copies the response with the button and with Ctrl+C (F-AI-08)", async () => {
    await startSay();
    await advance(2000);
    await act(async () => within(response()).getByRole("button", { name: "Copy" }).click());
    expect(writeText).toHaveBeenCalledTimes(1);
    const copied = String(writeText.mock.calls[0]?.[0]);
    expect(copied).toMatch(/^\*\*Suggested reply:\*\*/);
    expect(copied).toContain("def answer():");
    expect(within(response()).getByRole("button", { name: "Copied" })).toBeInTheDocument();

    act(() => void fireEvent.keyDown(document.body, { key: "c", ctrlKey: true }));
    expect(writeText).toHaveBeenCalledTimes(2);
    expect(writeText.mock.calls[1]?.[0]).toBe(copied);
  });

  it("shows the error with Retry, and Retry runs the request again (LLM-007)", async () => {
    failNextAiRun("Couldn't reach the provider. Check your connection.");
    const aiRun = vi.spyOn(ipc, "aiRun");
    await startSay();
    await advance(100);
    expect(within(response()).getByRole("alert")).toHaveTextContent("Couldn't reach the provider.");

    act(() => within(response()).getByRole("button", { name: "Retry" }).click());
    await advance(2000);
    expect(aiRun).toHaveBeenCalledTimes(2);
    expect(aiRun.mock.calls[1]?.[0]).toEqual(aiRun.mock.calls[0]?.[0]);
    expect(within(response()).queryByRole("alert")).toBeNull();
    expect(within(response()).getByText("Suggested reply:")).toBeInTheDocument();
  });

  it("Ask sends the question with the transcript and screen toggles (MOD-003)", async () => {
    const aiRun = vi.spyOn(ipc, "aiRun");
    render(<App />);
    await advance(0);
    const input = screen.getByRole("textbox", { name: "Ask anything" });
    expect(screen.getByRole("switch", { name: "Transcript" })).toHaveAttribute("aria-checked", "true");
    const screenToggle = screen.getByRole("switch", { name: "Screen" });
    expect(screenToggle).toHaveAttribute("aria-checked", "false");
    act(() => screenToggle.click());
    fireEvent.change(input, { target: { value: "  What is a token bucket?  " } });
    fireEvent.submit(input);
    await advance(0);
    expect(aiRun.mock.calls[0]?.[0]).toEqual({
      mode: "ask",
      text: "What is a token bucket?",
      includeTranscript: true,
      includeScreen: true,
    } satisfies AiRunRequest);
    expect(input).toHaveValue("");
    expect(within(response()).getByText("What is a token bucket?")).toBeInTheDocument();
  });

  it("a follow-up carries the same thread_id (MOD-006)", async () => {
    const threads: ThreadId[] = [];
    const original = ipc.aiRun;
    const aiRun = vi.spyOn(ipc, "aiRun").mockImplementation((req, onEvent) =>
      original(req, (ev) => {
        if (ev.type === "started") threads.push(ev.threadId);
        onEvent(ev);
      }),
    );
    await startSay();
    expect(screen.queryByRole("textbox", { name: "Follow-up" })).toBeNull();
    await advance(2000);

    const followUp = screen.getByRole("textbox", { name: "Follow-up" });
    fireEvent.change(followUp, { target: { value: "Shorter, please" } });
    fireEvent.submit(followUp);
    await advance(2000);

    expect(aiRun).toHaveBeenCalledTimes(2);
    const req = aiRun.mock.calls[1]?.[0];
    expect(req).toMatchObject({ mode: "follow_up", text: "Shorter, please", threadId: threads[0] });
    expect(threads[1]).toBe(threads[0]);
    // Both exchanges stay visible, the question above the new answer.
    expect(response().querySelectorAll("article")).toHaveLength(2);
    expect(within(response()).getByText("Shorter, please")).toBeInTheDocument();

    // A new mode starts a new thread.
    act(() => screen.getByRole("button", { name: "Recap" }).click());
    await advance(0);
    expect(aiRun.mock.calls[2]?.[0]).toEqual({ mode: "recap" });
    expect(response().querySelectorAll("article")).toHaveLength(1);
  });
  it("streams a hotkey-started answer into the panel and Esc cancels it (HKY-003)", async () => {
    const aiCancel = vi.spyOn(ipc, "aiCancel");
    render(<App />);
    await advance(0);
    let id: string | null = null;
    act(() => {
      id = startHotkeyRequest("say");
    });
    expect(id).not.toBeNull();
    await advance(2000);
    const r = within(response());
    expect(r.getByText("Suggested reply:")).toBeInTheDocument();
    expect(r.getByText("mock-fast")).toBeInTheDocument();
    // It is a normal thread: follow-ups work.
    expect(screen.getByRole("textbox", { name: "Follow-up" })).toBeInTheDocument();

    act(() => void startHotkeyRequest("recap"));
    await advance(400);
    act(() => void fireEvent.keyDown(document.body, { key: "Escape" }));
    expect(within(response()).getByText("Cancelled")).toBeInTheDocument();
    expect(aiCancel).toHaveBeenCalledTimes(1);
  });

  it("a hotkey answer replaces one the panel started, and the old stream can't write into it", async () => {
    await startSay();
    await advance(400);
    act(() => void startHotkeyRequest("assist"));
    await advance(2000);
    const articles = response().querySelectorAll("article");
    expect(articles).toHaveLength(1);
    expect(within(response()).getByText("Assist")).toBeInTheDocument();
    expect(within(response()).queryByText("Cancelled")).toBeNull();
  });
});

describe("panel look (A4-11, A4-12)", () => {
  afterEach(() => act(() => setMockOverlay({ opacity: 0.92, fontSizePx: 14, theme: "dark" })));

  it("applies opacity, font size and theme from state://overlay", async () => {
    render(<App />);
    await settle();
    const main = screen.getByRole("main");
    expect(main).toHaveStyle({ opacity: "0.92" });
    expect(document.documentElement.dataset.theme).toBe("dark");
    expect(document.documentElement.style.fontSize).toBe("16px");

    act(() => setMockOverlay({ opacity: 0.4, fontSizePx: 20, theme: "light" }));
    expect(main).toHaveStyle({ opacity: "0.4" });
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(document.documentElement.style.fontSize).toBe("22.857px");
  });

  it("system theme follows Windows", async () => {
    const mq = { matches: true, addEventListener: vi.fn(), removeEventListener: vi.fn() };
    // jsdom has no matchMedia; stand in for Windows set to light mode.
    Object.defineProperty(window, "matchMedia", { value: () => mq, configurable: true });
    render(<App />);
    await settle();
    act(() => setMockOverlay({ theme: "system" }));
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(mq.addEventListener).toHaveBeenCalledWith("change", expect.any(Function));
    Reflect.deleteProperty(window, "matchMedia");
  });
});
