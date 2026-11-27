import { memo, type ReactNode } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import rehypeSanitize from "rehype-sanitize";
import remarkGfm from "remark-gfm";
import type { Element, ElementContent } from "hast";
import { resolveLang, tokenize, useGrammar } from "./highlight";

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

/** A fenced code block, highlighted once its grammar has loaded (plain text until then). */
function CodeBlock({ code, lang }: { code: string; lang: string | null }) {
  const id = resolveLang(lang);
  // Re-renders (and re-tokenizes) when a grammar finishes loading. The parent Markdown is
  // memoised, so this only runs when the text actually changed.
  useGrammar(id);
  const lines = id ? tokenize(code, id) : null;
  return (
    <pre className="my-2 overflow-x-auto rounded-md bg-black/40 p-2.5 font-mono text-xs leading-relaxed">
      <code data-lang={lang ?? undefined}>
        {lines
          ? lines.map((line, i) => (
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
            ))
          : code}
      </code>
    </pre>
  );
}

const components: Components = {
  pre({ node, children }) {
    const code = node?.children.find((c): c is Element => c.type === "element" && c.tagName === "code");
    if (!code) return <pre>{children}</pre>;
    return <CodeBlock code={textOf(code.children).replace(/\n$/, "")} lang={langOf(code)} />;
  },
  // Links never navigate the overlay webview; the address is shown on hover.
  a({ href, children }) {
    return (
      <a
        href={href}
        title={href}
        className="text-accent underline underline-offset-2"
        onClick={(e) => e.preventDefault()}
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
};

const prose = [
  "text-sm leading-relaxed break-words",
  "[&_p]:my-1.5 [&_ul]:my-1.5 [&_ol]:my-1.5 [&_ul]:list-disc [&_ol]:list-decimal [&_ul]:pl-5 [&_ol]:pl-5",
  "[&_li]:my-0.5 [&_h1]:mt-2 [&_h1]:text-base [&_h1]:font-semibold [&_h2]:mt-2 [&_h2]:font-semibold",
  "[&_h3]:mt-2 [&_h3]:font-semibold [&_strong]:font-semibold [&_blockquote]:border-l-2",
  "[&_blockquote]:border-border [&_blockquote]:pl-3 [&_blockquote]:text-fg-muted",
  "[&_:not(pre)>code]:rounded [&_:not(pre)>code]:bg-white/10 [&_:not(pre)>code]:px-1 [&_:not(pre)>code]:font-mono",
  "[&_:not(pre)>code]:text-[0.9em] [&_table]:my-2 [&_table]:text-xs [&_td]:border [&_td]:border-border",
  "[&_td]:px-2 [&_td]:py-1 [&_th]:border [&_th]:border-border [&_th]:px-2 [&_th]:py-1",
  "[&>:first-child]:mt-0 [&>:last-child]:mb-0",
].join(" ");

/**
 * Model output as Markdown (F-AI-05). Raw HTML in the text is never rendered: react-markdown
 * escapes it and `rehype-sanitize` strips anything unsafe that remains (SEC-005).
 * Memoised, so a parent re-render without new text doesn't re-parse.
 */
export const Markdown = memo(function Markdown({ text }: { text: string }): ReactNode {
  return (
    <div className={prose}>
      <ReactMarkdown remarkPlugins={[remarkGfm]} rehypePlugins={[rehypeSanitize]} components={components}>
        {text}
      </ReactMarkdown>
    </div>
  );
});
