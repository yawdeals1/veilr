import { describe, expect, it } from "vitest";
import { act, render, screen } from "@testing-library/react";
import { emit } from "@/lib/ipc-mock";
import type { TranscriptSegmentEvent } from "@/lib/bindings/TranscriptSegmentEvent";
import { TranscriptView } from "./Transcript";
import { applySegment, MAX_LINES, useTranscript, type Line } from "./useTranscript";

function seg(p: Partial<TranscriptSegmentEvent> & Pick<TranscriptSegmentEvent, "segmentId" | "text">) {
  return {
    sessionId: "s1",
    channel: "them",
    isFinal: false,
    tStartMs: 0,
    tEndMs: null,
    isEcho: false,
    ...p,
  } satisfies TranscriptSegmentEvent;
}

function Live({ session }: { session: string | null }) {
  return <TranscriptView lines={useTranscript(session)} />;
}

describe("applySegment (STT-008)", () => {
  it("replaces a partial in place with its final", () => {
    let lines: Line[] = [];
    lines = applySegment(lines, seg({ segmentId: "a", text: "hel" }));
    lines = applySegment(lines, seg({ segmentId: "b", channel: "you", text: "yes" }));
    lines = applySegment(lines, seg({ segmentId: "a", text: "hello there", isFinal: true }));
    expect(lines.map((l) => [l.id, l.text, l.isFinal])).toEqual([
      ["a", "hello there", true],
      ["b", "yes", false],
    ]);
  });

  it("ignores a late partial after the final", () => {
    const final = applySegment([], seg({ segmentId: "a", text: "final", isFinal: true }));
    expect(applySegment(final, seg({ segmentId: "a", text: "fin" }))).toBe(final);
  });

  it("only marks finals as echo and caps the line count", () => {
    let lines: Line[] = applySegment([], seg({ segmentId: "p", text: "x", isEcho: true }));
    expect(lines[0]?.isEcho).toBe(false);
    for (let i = 0; i < MAX_LINES + 5; i++)
      lines = applySegment(lines, seg({ segmentId: `s${i}`, text: "t" }));
    expect(lines).toHaveLength(MAX_LINES);
    expect(lines[lines.length - 1]?.id).toBe(`s${MAX_LINES + 4}`);
  });
});

describe("transcript view (A4-04)", () => {
  it("labels You and Them, mutes partials and swaps in the final without remounting", async () => {
    render(<Live session="s1" />);
    await act(async () => {
      await Promise.resolve();
      emit("transcript://segment", seg({ segmentId: "a", text: "how would you" }));
    });
    const row = screen.getByText("how would you").closest("li");
    expect(row).toHaveTextContent("Them:");
    expect(row).toHaveAttribute("data-final", "false");
    expect(screen.getByText("how would you")).toHaveClass("italic");

    act(() =>
      emit("transcript://segment", seg({ segmentId: "a", text: "How would you scale it?", isFinal: true })),
    );
    const same = screen.getByText("How would you scale it?").closest("li");
    // Same DOM node: no flicker from a remount.
    expect(same).toBe(row);
    expect(same).toHaveAttribute("data-final", "true");
    expect(screen.getByText("How would you scale it?")).not.toHaveClass("italic");

    act(() =>
      emit(
        "transcript://segment",
        seg({ segmentId: "b", channel: "you", text: "Shard by key.", isFinal: true }),
      ),
    );
    expect(screen.getByText("Shard by key.").closest("li")).toHaveTextContent("You:");
  });

  it("dims probable echoes", async () => {
    render(<Live session="s1" />);
    await act(async () => {
      await Promise.resolve();
      emit(
        "transcript://segment",
        seg({ segmentId: "e", channel: "you", text: "echoed", isFinal: true, isEcho: true }),
      );
    });
    const row = screen.getByText("echoed").closest("li");
    expect(row).toHaveAttribute("data-echo", "true");
    expect(row).toHaveClass("opacity-45");
  });

  it("ignores segments from another session and collapses", async () => {
    render(<Live session="s1" />);
    await act(async () => {
      await Promise.resolve();
      emit(
        "transcript://segment",
        seg({ segmentId: "x", sessionId: "other", text: "not mine", isFinal: true }),
      );
    });
    expect(screen.queryByText("not mine")).toBeNull();
    const toggle = screen.getByRole("button", { name: "Transcript" });
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    act(() => toggle.click());
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByText("Nothing heard yet.")).toBeNull();
  });
});
