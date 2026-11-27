import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen, waitFor } from "@testing-library/react";
import { Profiler, useEffect } from "react";
import { Markdown } from "./Markdown";
import { useStreamBuffer, type StreamBuffer } from "./useStreamBuffer";

/** A manual requestAnimationFrame, so the test decides when a frame happens. */
function manualFrames() {
  let queue: FrameRequestCallback[] = [];
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
    queue.push(cb);
    return queue.length;
  });
  vi.stubGlobal("cancelAnimationFrame", () => {
    queue = [];
  });
  return {
    frame() {
      const q = queue;
      queue = [];
      act(() => q.forEach((cb) => cb(performance.now())));
    },
    pending: () => queue.length,
  };
}

function Harness({ onReady }: { onReady: (b: StreamBuffer) => void }) {
  const buffer = useStreamBuffer();
  useEffect(() => {
    onReady(buffer);
  }, [buffer, onReady]);
  return <Markdown text={buffer.text} />;
}

describe("streaming renderer (A4-02)", () => {
  let frames: ReturnType<typeof manualFrames>;
  beforeEach(() => {
    frames = manualFrames();
  });
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("renders a 2,000-token stream with one render per animation frame (PER-009)", () => {
    let buffer: StreamBuffer | null = null;
    let renders = 0;
    render(
      <Profiler id="md" onRender={() => (renders += 1)}>
        <Harness onReady={(b) => (buffer = b)} />
      </Profiler>,
    );
    const start = renders;

    // 2,000 tokens: prose, a list and a code block, arriving 25 tokens per frame.
    const tokens: string[] = ["**Plan:** "];
    for (let i = 0; i < 1500; i++) tokens.push(`word${i} `);
    tokens.push("\n\n");
    for (let i = 0; i < 100; i++) tokens.push(`- item ${i}\n`);
    tokens.push("\n```python\n");
    while (tokens.length < 1999) tokens.push(`x = ${tokens.length}\n`);
    tokens.push("```\n");
    expect(tokens).toHaveLength(2000);

    let frameCount = 0;
    for (let i = 0; i < tokens.length; i += 25) {
      act(() => tokens.slice(i, i + 25).forEach((t) => buffer?.append(t)));
      // However many deltas arrived, at most one frame is queued.
      expect(frames.pending()).toBeLessThanOrEqual(1);
      frames.frame();
      frameCount += 1;
    }

    expect(renders - start).toBe(frameCount);
    expect(screen.getByText("Plan:").tagName).toBe("STRONG");
    expect(screen.getByText("word1499", { exact: false })).toBeInTheDocument();
    expect(screen.getAllByRole("listitem")).toHaveLength(100);
    expect(document.querySelector("pre code")?.textContent).toContain("x = 1998");
  });

  it("does not render until the next frame, then shows everything buffered", () => {
    let buffer: StreamBuffer | null = null;
    const { container } = render(<Harness onReady={(b) => (buffer = b)} />);
    act(() => {
      buffer?.append("Hello ");
      buffer?.append("there");
    });
    expect(container).not.toHaveTextContent("Hello");
    frames.frame();
    expect(container).toHaveTextContent("Hello there");
  });

  it("flushNow shows pending text at once and returns it", () => {
    let buffer: StreamBuffer | null = null;
    const { container } = render(<Harness onReady={(b) => (buffer = b)} />);
    let full = "";
    act(() => {
      buffer?.append("done");
      full = buffer?.flushNow() ?? "";
    });
    expect(full).toBe("done");
    expect(container).toHaveTextContent("done");
    expect(frames.pending()).toBe(0);
  });
});

describe("Markdown sanitising (SEC-005)", () => {
  afterEach(() => {
    delete (window as unknown as Record<string, unknown>).__pwned;
  });

  it("never executes or renders raw HTML from model output", () => {
    const evil = [
      "Hi <script>window.__pwned = 1</script>",
      '<img src="x" onerror="window.__pwned = 2">',
      '<iframe src="https://example.com"></iframe>',
      '<a href="javascript:window.__pwned=3">html link</a>',
      "[md link](javascript:window.__pwned=4)",
      '<div onclick="window.__pwned=5">click</div>',
    ].join("\n\n");
    const { container } = render(<Markdown text={evil} />);
    expect(container.querySelector("script, iframe, img, [onerror], [onclick]")).toBeNull();
    for (const a of container.querySelectorAll("a")) {
      expect(a.getAttribute("href") ?? "").not.toMatch(/^javascript:/i);
    }
    container.querySelectorAll("a, div").forEach((el) => (el as HTMLElement).click());
    expect((window as unknown as Record<string, unknown>).__pwned).toBeUndefined();
  });

  it("shows image alt text instead of loading remote images", () => {
    const { container } = render(<Markdown text="![a chart](https://tracker.example/pixel.png)" />);
    expect(container.querySelector("img")).toBeNull();
    expect(container).toHaveTextContent("[a chart]");
  });

  it("highlights code once the grammar loads, as React spans (no HTML string)", async () => {
    const { container } = render(<Markdown text={"```python\ndef answer():\n    return 42\n```"} />);
    const code = () => container.querySelector("pre code");
    // Plain text first, so nothing waits on the grammar.
    expect(code()).toHaveTextContent("def answer():");
    await waitFor(() => expect(code()?.querySelector("span[style]")).not.toBeNull(), { timeout: 10_000 });
    const colored = [...(code()?.querySelectorAll<HTMLElement>("span[style]") ?? [])];
    expect(colored.some((s) => s.textContent === "def" && s.style.color !== "")).toBe(true);
    expect(code()?.querySelectorAll(":scope > span")).toHaveLength(2);
    expect(code()).toHaveTextContent("return 42");
  });

  it("keeps a still-open fence as plain text, then highlights it once closed", async () => {
    const open = "Intro\n\n```python\ndef answer():\n    return 42";
    const { container, rerender } = render(<Markdown text={open} />);
    const code = () => container.querySelector("pre code");
    expect(code()).toHaveAttribute("data-lang", "python");
    expect(code()).toHaveTextContent("return 42");
    await new Promise((r) => setTimeout(r, 300));
    expect(code()?.querySelector("span[style]")).toBeNull();

    rerender(<Markdown text={open + "\n```\n"} />);
    await waitFor(() => expect(code()?.querySelector("span[style]")).not.toBeNull(), { timeout: 10_000 });
  });

  it("leaves code in an unknown language as plain text", () => {
    const { container } = render(<Markdown text={"```brainfork\n+++.\n```"} />);
    expect(container.querySelector("pre code span")).toBeNull();
    expect(container.querySelector("pre code")).toHaveTextContent("+++.");
  });

  it("renders fenced code as a code block with its language", () => {
    const { container } = render(<Markdown text={"```py\nprint('hi')\n```"} />);
    const code = container.querySelector("pre code");
    expect(code).toHaveAttribute("data-lang", "py");
    expect(code).toHaveTextContent("print('hi')");
  });
});
