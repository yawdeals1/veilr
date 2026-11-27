import { describe, expect, it } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { ResponseView } from "./ResponseView";
import type { Exchange } from "./useAssistant";

function exchange(text: string, key = 0): Exchange {
  return {
    key,
    req: { mode: "say" },
    question: null,
    meta: { mode: "say", tier: "fast", model: "mock-fast" },
    text,
    state: "streaming",
    error: null,
  };
}

/** jsdom does no layout: give the scroller sizes the test controls. */
function fakeScroller(el: HTMLElement, size: { height: number; client: number }) {
  let top = 0;
  Object.defineProperty(el, "scrollHeight", { configurable: true, get: () => size.height });
  Object.defineProperty(el, "clientHeight", { configurable: true, get: () => size.client });
  Object.defineProperty(el, "scrollTop", {
    configurable: true,
    get: () => top,
    set: (v: number) => (top = v),
  });
}

const view = (exchanges: Exchange[]) => (
  <ResponseView exchanges={exchanges} onCancel={() => {}} onRetry={() => {}} placeholder="" />
);

describe("response auto-scroll (SRS A.4)", () => {
  it("follows the stream only while the user is at the bottom", () => {
    const { rerender } = render(view([exchange("a")]));
    const el = screen.getByRole("region", { name: "Response" });
    const size = { height: 1000, client: 200 };
    fakeScroller(el, size);

    // At the bottom: new text scrolls to the end.
    rerender(view([exchange("a b")]));
    expect(el.scrollTop).toBe(1000);

    // The user scrolls up to read: new text leaves the position alone.
    el.scrollTop = 100;
    fireEvent.scroll(el);
    size.height = 1500;
    rerender(view([exchange("a b c")]));
    expect(el.scrollTop).toBe(100);

    // Back at the bottom: following resumes.
    el.scrollTop = 1300;
    fireEvent.scroll(el);
    size.height = 1800;
    rerender(view([exchange("a b c d")]));
    expect(el.scrollTop).toBe(1800);
  });

  it("scrolls a new exchange into view even after the user scrolled up", () => {
    const { rerender } = render(view([exchange("first")]));
    const el = screen.getByRole("region", { name: "Response" });
    const size = { height: 900, client: 200 };
    fakeScroller(el, size);
    el.scrollTop = 0;
    fireEvent.scroll(el);

    size.height = 1200;
    rerender(view([exchange("first", 0), exchange("second", 1)]));
    expect(el.scrollTop).toBe(1200);
  });
});
