import { describe, expect, it } from "vitest";
import { splitBlocks } from "./blocks";

describe("splitBlocks (PER-009)", () => {
  it("splits at blank lines and round-trips the text", () => {
    const text = "# Title\n\nFirst para\nstill first.\n\n- a\n- b\n\nLast";
    const { blocks, openFence } = splitBlocks(text);
    expect(blocks).toEqual(["# Title", "First para\nstill first.", "- a\n- b", "Last"]);
    expect(openFence).toBe(false);
  });

  it("never splits inside a code fence, and reports an open one", () => {
    const text = "Intro\n\n```py\na = 1\n\nb = 2";
    const { blocks, openFence } = splitBlocks(text);
    expect(blocks).toEqual(["Intro", "```py\na = 1\n\nb = 2"]);
    expect(openFence).toBe(true);
    expect(splitBlocks(text + "\n```\n\nAfter")).toEqual({
      blocks: ["Intro", "```py\na = 1\n\nb = 2\n```", "After"],
      openFence: false,
    });
  });

  it("only closes a fence with the same marker, at least as long", () => {
    expect(splitBlocks("````\n```\nstill code").openFence).toBe(true);
    expect(splitBlocks("~~~\n```\n~~~").openFence).toBe(false);
  });

  it("starts a block at an unindented fence right after a paragraph", () => {
    expect(splitBlocks("Here it is:\n```js\nx()\n```").blocks).toEqual(["Here it is:", "```js\nx()\n```"]);
  });

  it("keeps indented continuations and indented fences with their list item", () => {
    const text = "1. Step one\n\n   More about step one.\n\n   ```\n   code\n   ```\n2. Step two";
    expect(splitBlocks(text).blocks).toEqual([text]);
  });
});
