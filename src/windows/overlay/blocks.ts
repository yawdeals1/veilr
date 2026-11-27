/** Result of {@link splitBlocks}. */
export interface Blocks {
  /** Top-level Markdown blocks, in order. Joined with blank lines they give the input back. */
  blocks: string[];
  /** True when the last block ends inside a code fence that hasn't been closed yet. */
  openFence: boolean;
}

const FENCE = /^ {0,3}(`{3,}|~{3,})/;

/** A block that is exactly one fenced code block. */
export interface FenceBlock {
  /** First word of the info string, if any. */
  lang: string | null;
  /** The code, without the fence lines. */
  code: string;
  /** True once the closing fence has arrived. */
  closed: boolean;
}

/**
 * Reads a block that is nothing but one fenced code block (open or closed), so it can be
 * rendered without Markdown parsing. Returns `null` for anything else.
 */
export function parseFence(block: string): FenceBlock | null {
  const lines = block.split("\n");
  const first = lines[0] ?? "";
  const open = FENCE.exec(first)?.[1];
  if (!open) return null;
  const info = first.slice(first.indexOf(open) + open.length).trim();
  // A backtick fence's info string can't contain backticks (CommonMark).
  if (open[0] === "`" && info.includes("`")) return null;
  const lang = info.split(/\s+/)[0] || null;
  let end = lines.length;
  while (end > 1 && (lines[end - 1] ?? "").trim() === "") end--;
  for (let i = 1; i < end; i++) {
    const m = FENCE.exec(lines[i] ?? "")?.[1];
    if (m && m[0] === open[0] && m.length >= open.length && (lines[i] ?? "").trim() === m) {
      // Closed: only valid if nothing but blank lines follow.
      return i === end - 1 ? { lang, code: lines.slice(1, i).join("\n"), closed: true } : null;
    }
  }
  return { lang, code: lines.slice(1).join("\n"), closed: false };
}

/**
 * Splits Markdown into top-level blocks at blank lines, never inside a code fence and never
 * before an indented continuation (a list item's second paragraph, say).
 *
 * The streaming renderer parses each block on its own and memoises every block but the
 * last, so the cost of a frame stays flat as a long answer grows (PER-009).
 */
export function splitBlocks(text: string): Blocks {
  const lines = text.split("\n");
  const blocks: string[] = [];
  let current: string[] = [];
  let fence: string | null = null;

  for (let i = 0; i < lines.length; i++) {
    const line = lines[i] ?? "";
    const m = FENCE.exec(line);
    if (fence) {
      if (m?.[1] && m[1][0] === fence[0] && m[1].length >= fence.length && line.trim() === m[1]) fence = null;
      current.push(line);
      continue;
    }
    if (m?.[1]) {
      // An unindented fence interrupts a paragraph (CommonMark), so it can start its own
      // block. Indented fences may belong to a list item and stay where they are.
      if (!/^\s/.test(line) && current.some((l) => l.trim() !== "")) {
        blocks.push(current.join("\n"));
        current = [];
      }
      fence = m[1];
      current.push(line);
      continue;
    }
    if (line.trim() === "") {
      // Look past the blank run: an indented line continues the block (lists, quotes).
      let j = i + 1;
      while (j < lines.length && (lines[j] ?? "").trim() === "") j++;
      const next = lines[j];
      if (current.length && next !== undefined && !/^\s/.test(next)) {
        blocks.push(current.join("\n"));
        current = [];
        i = j - 1;
        continue;
      }
    }
    current.push(line);
  }
  if (current.length) blocks.push(current.join("\n"));
  return { blocks, openFence: fence !== null };
}
