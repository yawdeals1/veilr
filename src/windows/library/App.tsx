import { useCallback, useEffect, useRef, useState } from "react";
import { Badge, Button, Input, cn } from "@/components/ui";
import { asUserError, events, ipc } from "@/lib/ipc";
import type { SessionDetail as Detail } from "@/lib/bindings/SessionDetail";
import type { SessionId } from "@/lib/bindings/SessionId";
import type { SessionSummary } from "@/lib/bindings/SessionSummary";
import { formatDate, formatDuration } from "./format";
import { SessionDetail } from "./SessionDetail";

/** Sessions fetched per page. */
export const PAGE_SIZE = 50;
/** Pause after typing before the search runs. */
export const SEARCH_DEBOUNCE_MS = 200;

function without(set: ReadonlySet<SessionId>, id: SessionId): ReadonlySet<SessionId> {
  const next = new Set(set);
  next.delete(id);
  return next;
}

/** Session library window: list, full-text search and a detail view (SES-005, F-MM-05, F-MM-06). */
export function App() {
  const [query, setQuery] = useState("");
  const [sessions, setSessions] = useState<SessionSummary[]>([]);
  const [hasMore, setHasMore] = useState(false);
  const [loading, setLoading] = useState(true);
  const [listError, setListError] = useState<string | null>(null);
  const [selected, setSelected] = useState<SessionId | null>(null);
  const [detail, setDetail] = useState<Detail | null>(null);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [regenerating, setRegenerating] = useState<ReadonlySet<SessionId>>(new Set());
  const [notice, setNotice] = useState<string | null>(null);
  // Only the newest list request may write the list (typing fast starts several).
  const listSeq = useRef(0);
  const queryRef = useRef(query);
  const selectedRef = useRef(selected);
  useEffect(() => {
    queryRef.current = query;
  }, [query]);

  const loadList = useCallback(async (q: string, offset = 0) => {
    const seq = ++listSeq.current;
    setLoading(true);
    try {
      const page = await ipc.sessionList(PAGE_SIZE, offset, q.trim() || undefined);
      if (seq !== listSeq.current) return;
      setSessions((prev) => (offset === 0 ? page : [...prev, ...page]));
      setHasMore(page.length === PAGE_SIZE);
      setListError(null);
      if (offset === 0) {
        setSelected((cur) => (cur && page.some((s) => s.id === cur) ? cur : (page[0]?.id ?? null)));
      }
    } catch (e) {
      if (seq === listSeq.current) setListError(asUserError(e).message);
    } finally {
      if (seq === listSeq.current) setLoading(false);
    }
  }, []);

  const loadDetail = useCallback(async (id: SessionId) => {
    try {
      const d = await ipc.sessionGet(id);
      // A slow answer for a session the user has left is dropped.
      if (selectedRef.current !== id) return;
      setDetail(d);
      setDetailError(null);
    } catch (e) {
      if (selectedRef.current !== id) return;
      setDetail(null);
      setDetailError(asUserError(e).message);
    }
  }, []);

  // Search runs shortly after the user stops typing.
  useEffect(() => {
    const t = setTimeout(() => void loadList(query), query ? SEARCH_DEBOUNCE_MS : 0);
    return () => clearTimeout(t);
  }, [query, loadList]);

  // Opening a session loads its detail. An answer for a session the user has left is dropped.
  useEffect(() => {
    selectedRef.current = selected;
    if (!selected) return;
    let current = true;
    ipc.sessionGet(selected).then(
      (d) => {
        if (!current) return;
        setDetail(d);
        setDetailError(null);
      },
      (e) => {
        if (!current) return;
        setDetail(null);
        setDetailError(asUserError(e).message);
      },
    );
    return () => {
      current = false;
    };
  }, [selected]);

  // Notes finishing and sessions starting or ending change what the list shows.
  useEffect(() => {
    const offs = [
      events.onNotesReady(({ sessionId }) => {
        setRegenerating((cur) => without(cur, sessionId));
        void loadList(queryRef.current);
        if (selectedRef.current === sessionId) void loadDetail(sessionId);
      }),
      events.onSessionState(() => void loadList(queryRef.current)),
    ];
    return () => offs.forEach((p) => void p.then((off) => off()));
  }, [loadList, loadDetail]);

  const select = (id: SessionId) => {
    setNotice(null);
    setDetailError(null);
    setSelected(id);
  };

  const onRenamed = (id: SessionId, title: string) => {
    setSessions((list) => list.map((s) => (s.id === id ? { ...s, title } : s)));
    setDetail((d) => (d && d.summary.id === id ? { ...d, summary: { ...d.summary, title } } : d));
  };

  const onDeleted = (id: SessionId) => {
    const at = sessions.findIndex((s) => s.id === id);
    const rest = sessions.filter((s) => s.id !== id);
    setSessions(rest);
    setDetail(null);
    setSelected(rest[Math.min(at, rest.length - 1)]?.id ?? null);
    setNotice("Session deleted.");
  };

  const onRegenerate = async (id: SessionId) => {
    setNotice(null);
    setDetailError(null);
    setRegenerating((cur) => new Set(cur).add(id));
    try {
      await ipc.sessionRegenerateNotes(id);
    } catch (e) {
      setRegenerating((cur) => without(cur, id));
      setDetailError(`Couldn't write the notes. ${asUserError(e).message}`);
    }
  };

  const shown = detail && detail.summary.id === selected ? detail : null;

  return (
    <main className="flex h-full flex-col gap-4 p-6">
      <h1 className="text-xl font-semibold">Session library</h1>
      <div className="flex min-h-0 flex-1 gap-6">
        <nav aria-label="Sessions" className="flex w-80 shrink-0 flex-col gap-3">
          <Input
            type="search"
            aria-label="Search sessions"
            placeholder="Search titles, transcripts and notes"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
          {listError && (
            <p role="alert" className="text-sm text-danger">
              Couldn't load sessions. {listError}
            </p>
          )}
          <ul aria-label="Session list" className="flex min-h-0 flex-col gap-1 overflow-y-auto">
            {sessions.map((s) => (
              <li key={s.id}>
                <button
                  type="button"
                  aria-current={s.id === selected ? "true" : undefined}
                  onClick={() => select(s.id)}
                  className={cn(
                    "flex w-full flex-col gap-0.5 rounded-md px-3 py-2 text-left transition",
                    "focus-visible:outline-2 focus-visible:outline-accent",
                    s.id === selected ? "bg-white/10" : "hover:bg-white/5",
                  )}
                >
                  <span className="flex items-center gap-2">
                    <span className="truncate text-sm font-medium">{s.title}</span>
                    {s.status === "active" && <Badge tone="success">Live</Badge>}
                  </span>
                  <span className="text-xs text-fg-muted">
                    {formatDate(s.startedAt)} · {formatDuration(s.durationMs)}
                  </span>
                  <span className="truncate text-xs text-fg-muted">{s.summaryLine ?? "No notes yet"}</span>
                </button>
              </li>
            ))}
          </ul>
          {!loading && sessions.length === 0 && !listError && (
            <p className="text-sm text-fg-muted">
              {query.trim()
                ? `No sessions match “${query.trim()}”.`
                : "No sessions yet. Start one from the overlay."}
            </p>
          )}
          {hasMore && (
            <Button size="sm" onClick={() => void loadList(query, sessions.length)} disabled={loading}>
              Show more
            </Button>
          )}
        </nav>
        <section aria-label="Session details" className="min-w-0 flex-1 overflow-y-auto">
          {notice && (
            <p role="status" className="mb-3 text-sm text-success">
              {notice}
            </p>
          )}
          {detailError && (
            <p role="alert" className="mb-3 text-sm text-danger">
              {detailError}
            </p>
          )}
          {shown ? (
            <SessionDetail
              key={shown.summary.id}
              detail={shown}
              regenerating={regenerating.has(shown.summary.id)}
              onRenamed={(title) => onRenamed(shown.summary.id, title)}
              onDeleted={() => onDeleted(shown.summary.id)}
              onRegenerate={() => void onRegenerate(shown.summary.id)}
            />
          ) : (
            !selected && !loading && <p className="text-sm text-fg-muted">Pick a session to see it here.</p>
          )}
        </section>
      </div>
    </main>
  );
}
