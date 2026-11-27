import { memo, useEffect, useState, type ReactNode } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import rehypeSanitize from "rehype-sanitize";
import remarkGfm from "remark-gfm";
import type { Element, ElementContent } from "hast";
import type { ThemedToken } from "shiki/core";
import { parseFence, splitBlocks } from "./blocks";
import { canHighlight, resolveLang, tokenizeInChunks, useGrammar } from "./highlight";

// Code blocks stay dark in both themes: the Shiki theme is dark, and its token colours
// meet AA only on a dark background (F-OV-08).
const preClass =
  "my-2 overflow-x-auto rounded-md bg-[rgb(13_17_23)] p-2.5 font-mono text-xs leading-relaxed text-[rgb(230_237_243)]";

/** Plain text of a hast subtree. */
function textOf(nodes: ElementContent[]): string {
  return nodes
    .map((n) => (n.type === "text" ? n.value : n.type === "element" ? textOf(n.children) : ""))
    .join("");
}

/** The fence language of a `<code>` element (`language-py` → `py`). */
function langOf(code: Element): string | null {
  const cls: unknown = code.properties.className;
  const list: string[] = Array.isArray(cls) ? cls.map(String) : typeof cls === "string" ? cls.split(" ") : [];
  const lang = list.find((c) => c.startsWith("language-"));
  return lang ? lang.slice("language-".length) : null;
}

/** One chunk of highlighted lines. Memoised: each chunk is drawn once. */
const HighlightedChunk = memo(function HighlightedChunk({ lines }: { lines: ThemedToken[][] }) {
  return lines.map((line, i) => (
    <span key={i} className="block min-h-[1lh]">
      {line.map((t, j) => (
        <span
          key={j}
          style={{
            color: t.color,
            fontStyle: t.fontStyle && t.fontStyle & 1 ? "italic" : undefined,
            fontWeight: t.fontStyle && t.fontStyle & 2 ? "bold" : undefined,
          }}
        >
          {t.content}
        </span>
      ))}
    </span>
  ));
});

/**
 * A fenced code block. Plain text while it is still streaming (`plain`) or its grammar is
 * loading. Then highlighted a chunk of lines at a time, each in a task of its own, so a
 * long block never stalls a frame (PER-009); lines not yet highlighted stay plain.
 */
function CodeBlock({ code, lang, plain }: { code: string; lang: string | null; plain: boolean }) {
  const id = plain ? null : resolveLang(lang);
  // Re-renders when a grammar finishes loading; `ready` then flips on the main-thread path.
  useGrammar(id);
  const ready = id !== null && canHighlight(id);
  const [highlighted, setHighlighted] = useState<{ code: string; chunks: ThemedToken[][][] } | null>(null);
  useEffect(() => {
    if (!id || !ready) return;
    return tokenizeInChunks(code, id, (chunks) => setHighlighted({ code, chunks }));
  }, [code, id, ready]);
  const chunks = id && highlighted?.code === code ? highlighted.chunks : [];
  const done = chunks.reduce((n, c) => n + c.length, 0);
  const rest = done ? code.split("\n").slice(done).join("\n") : code;
  return (
    <pre className={preClass}>
      <code data-lang={lang ?? undefined}>
        {chunks.map((c, i) => (
          <HighlightedChunk key={i} lines={c} />
        ))}
        {rest}
      </code>
    </pre>
  );
}

/** Element overrides; `plainCode` leaves fenced code unhighlighted (it is still streaming). */
const makeComponents = (plainCode: boolean): Components => ({
  pre({ node, children }) {
    const code = node?.children.find((c): c is Element => c.type === "element" && c.tagName === "code");
    if (!code) return <pre>{children}</pre>;
    return (
      <CodeBlock code={textOf(code.children).replace(/\n$/, "")} lang={langOf(code)} plain={plainCode} />
    );
  },
  // Links open in the default browser (SEC-002): the Core turns the new-window request into
  // a browser launch and never navigates the panel. Only http(s) and mailto are clickable;
  // the address is shown on hover.
  a({ href, children }) {
    const external = !!href && /^(https?:|mailto:)/i.test(href);
    return (
      <a
        href={href}
        title={href}
        target={external ? "_blank" : undefined}
        rel={external ? "noopener noreferrer" : undefined}
        className="text-accent underline underline-offset-2"
        onClick={external ? undefined : (e) => e.preventDefault()}
      >
        {children}
      </a>
    );
  },
  // Model output never loads remote images (no requests to endpoints the user didn't
  // configure); show the alt text instead.
  img({ alt }) {
    return alt ? <span className="text-fg-muted">[{alt}]</span> : null;
  },
});

const components = makeComponents(false);
const streamingComponents = makeComponents(true);

const prose = [
  "text-sm leading-relaxed break-words",
  "[&_p]:my-1.5 [&_ul]:my-1.5 [&_ol]:my-1.5 [&_ul]:list-disc [&_ol]:list-decimal [&_ul]:pl-5 [&_ol]:pl-5",
  "[&_li]:my-0.5 [&_h1]:mt-2 [&_h1]:text-base [&_h1]:font-semibold [&_h2]:mt-2 [&_h2]:font-semibold",
  "[&_h3]:mt-2 [&_h3]:font-semibold [&_strong]:font-semibold [&_blockquote]:border-l-2",
  "[&_blockquote]:border-border [&_blockquote]:pl-3 [&_blockquote]:text-fg-muted",
  "[&_:not(pre)>code]:rounded [&_:not(pre)>code]:bg-fg/10 [&_:not(pre)>code]:px-1 [&_:not(pre)>code]:font-mono",
  "[&_:not(pre)>code]:text-[0.9em] [&_table]:my-2 [&_table]:text-xs [&_td]:border [&_td]:border-border",
  "[&_td]:px-2 [&_td]:py-1 [&_th]:border [&_th]:border-border [&_th]:px-2 [&_th]:py-1",
  "[&>:first-child]:mt-0 [&>:last-child]:mb-0",
].join(" ");

/** Lines per memoised chunk of a streaming code block. */
const CHUNK_LINES = 64;

const CodeChunk = memo(function CodeChunk({ text }: { text: string }) {
  return <>{text}</>;
});

/**
 * A code block whose fence is still open, rendered without Markdown parsing. The text is
 * split into memoised chunks of lines, so a frame only updates the last chunk's text node.
 * Plain text nodes only (SEC-005).
 */
function StreamingCode({ code, lang }: { code: string; lang: string | null }) {
  // Fetch the grammar while the code streams, so it is ready when the fence closes.
  useGrammar(resolveLang(lang));
  const rest = code.split("\n");
  const chunks: string[] = [];
  for (let i = 0; i < rest.length; i += CHUNK_LINES) {
    const end = Math.min(i + CHUNK_LINES, rest.length);
    chunks.push(rest.slice(i, end).join("\n") + (end < rest.length ? "\n" : ""));
  }
  return (
    <pre className={preClass}>
      <code data-lang={lang ?? undefined}>
        {chunks.map((c, i) => (
          <CodeChunk key={i} text={c} />
        ))}
      </code>
    </pre>
  );
}

const remarkPlugins = [remarkGfm];
const rehypePlugins = [rehypeSanitize];

/** One top-level block. Memoised: finished blocks are parsed once, however long the stream. */
const Block = memo(function Block({ text, open }: { text: string; open: boolean }): ReactNode {
  // A block that is just a code fence skips Markdown parsing entirely, open or closed.
  const fence = parseFence(text);
  if (fence) {
    return fence.closed ? (
      <CodeBlock code={fence.code} lang={fence.lang} plain={false} />
    ) : (
      <StreamingCode code={fence.code} lang={fence.lang} />
    );
  }
  return (
    <ReactMarkdown
      remarkPlugins={remarkPlugins}
      rehypePlugins={rehypePlugins}
      components={open ? streamingComponents : components}
    >
      {text}
    </ReactMarkdown>
  );
});

/**
 * Model output as Markdown (F-AI-05). Raw HTML in the text is never rendered: react-markdown
 * escapes it and `rehype-sanitize` strips anything unsafe that remains (SEC-005).
 *
 * The text is split into top-level blocks and each is parsed on its own, so a stream frame
 * only re-parses the block that is still growing (PER-009). A code block whose fence is
 * still open stays plain text until it closes.
 */
export const Markdown = memo(function Markdown({ text }: { text: string }): ReactNode {
  const { blocks, openFence } = splitBlocks(text);
  return (
    <div className={prose}>
      {blocks.map((b, i) => (
        <Block key={i} text={b} open={openFence && i === blocks.length - 1} />
      ))}
    </div>
  );
});
