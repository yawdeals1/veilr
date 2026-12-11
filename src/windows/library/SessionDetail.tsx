import { useState, type FormEvent } from "react";
import { Badge, Button, Card, Input, Select, Tabs, Toggle } from "@/components/ui";
import { asUserError, ipc } from "@/lib/ipc";
import type { Exchange } from "@/lib/bindings/Exchange";
import type { ExportFormat } from "@/lib/bindings/ExportFormat";
import type { Mode } from "@/lib/bindings/Mode";
import type { SessionDetail as Detail } from "@/lib/bindings/SessionDetail";
import type { SessionSummary } from "@/lib/bindings/SessionSummary";
import type { SttEngineId } from "@/lib/bindings/SttEngineId";
import { FixWord } from "./FixWord";
import { formatDate, formatDuration, formatOffset } from "./format";
import { Markdown } from "./Markdown";

const MODE_LABELS: Record<Mode, string> = {
  say: "What should I say?",
  assist: "Assist",
  ask: "Ask",
  recap: "Recap",
  code: "Code",
  notes: "Notes",
  follow_up: "Follow-up",
};

const ENGINE_LABELS: Record<SttEngineId, string> = {
  whisper_local: "Whisper (on this computer)",
  deepgram: "Deepgram",
  openai: "OpenAI",
  groq: "Groq",
  gemini: "Gemini",
};

type Tab = "notes" | "transcript" | "exchanges";

/** Props for {@link SessionDetail}. */
export interface SessionDetailProps {
  detail: Detail;
  /** True while notes are being written again for this session. */
  regenerating: boolean;
  onRenamed: (title: string) => void;
  onDeleted: () => void;
  onRegenerate: () => void;
}

/** One session: header with actions, then notes, transcript and AI exchanges (F-MM-05, F-MM-06). */
export function SessionDetail({
  detail,
  regenerating,
  onRenamed,
  onDeleted,
  onRegenerate,
}: SessionDetailProps) {
  const [tab, setTab] = useState<Tab>("notes");
  const s = detail.summary;

  return (
    <article aria-label={s.title} className="flex min-w-0 flex-col gap-4">
      <Header summary={s} onRenamed={onRenamed} onDeleted={onDeleted} />
      <Tabs
        label="Session contents"
        value={tab}
        onChange={setTab}
        items={[
          {
            value: "notes",
            label: "Notes",
            content: <NotesPanel detail={detail} regenerating={regenerating} onRegenerate={onRegenerate} />,
          },
          {
            value: "transcript",
            label: `Transcript (${detail.segments.length})`,
            content: <TranscriptPanel detail={detail} />,
          },
          {
            value: "exchanges",
            label: `AI answers (${detail.exchanges.length})`,
            content: <ExchangesPanel exchanges={detail.exchanges} />,
          },
        ]}
      />
      {tab !== "exchanges" && (
        <FixWord canRegenerate={s.status !== "active" && !regenerating} onRegenerate={onRegenerate} />
      )}
    </article>
  );
}

function Header({
  summary: s,
  onRenamed,
  onDeleted,
}: {
  summary: SessionSummary;
  onRenamed: (title: string) => void;
  onDeleted: () => void;
}) {
  const [renaming, setRenaming] = useState(false);
  const [draft, setDraft] = useState(s.title);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);
  // The library keys this view by session id, so switching sessions starts with fresh state.

  const rename = async (e: FormEvent) => {
    e.preventDefault();
    const title = draft.trim();
    if (!title) {
      setError("Give the session a title.");
      return;
    }
    if (title === s.title) {
      setRenaming(false);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await ipc.sessionRename(s.id, title);
      setRenaming(false);
      onRenamed(title);
    } catch (err) {
      setError(asUserError(err).message);
    } finally {
      setBusy(false);
    }
  };

  const remove = async () => {
    setBusy(true);
    setError(null);
    try {
      await ipc.sessionDelete(s.id);
      onDeleted();
    } catch (err) {
      setError(asUserError(err).message);
      setBusy(false);
    }
  };

  return (
    <header className="flex flex-col gap-3">
      {renaming ? (
        <form className="flex items-center gap-2" onSubmit={(e) => void rename(e)}>
          <Input
            aria-label="Session title"
            value={draft}
            maxLength={200}
            autoFocus
            invalid={!!error}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                setRenaming(false);
                setDraft(s.title);
                setError(null);
              }
            }}
          />
          <Button type="submit" variant="primary" disabled={busy}>
            Save
          </Button>
          <Button
            variant="ghost"
            onClick={() => {
              setRenaming(false);
              setDraft(s.title);
              setError(null);
            }}
          >
            Cancel
          </Button>
        </form>
      ) : (
        <div className="flex flex-wrap items-start justify-between gap-2">
          <h2 className="min-w-0 text-lg font-semibold break-words">{s.title}</h2>
          <div className="flex gap-2">
            <Button
              size="sm"
              onClick={() => {
                setDraft(s.title);
                setRenaming(true);
              }}
            >
              Rename
            </Button>
            <Button size="sm" variant="danger" onClick={() => setConfirmDelete(true)}>
              Delete…
            </Button>
          </div>
        </div>
      )}
      <p className="flex flex-wrap items-center gap-2 text-sm text-fg-muted">
        <span>{formatDate(s.startedAt)}</span>
        <span aria-hidden>·</span>
        <span>{formatDuration(s.durationMs)}</span>
        <span aria-hidden>·</span>
        <span>{ENGINE_LABELS[s.sttEngine]}</span>
        {s.status === "active" && <Badge tone="success">In progress</Badge>}
        {s.status === "recovered" && <Badge tone="warning">Interrupted</Badge>}
        {s.personalContextOn && <Badge>Personal context on</Badge>}
      </p>
      {error && (
        <p role="alert" className="text-sm text-danger">
          {error}
        </p>
      )}
      {confirmDelete && (
        <Card
          role="alertdialog"
          aria-label="Delete this session?"
          className="flex flex-col gap-3 border-danger/60 p-3"
        >
          <p className="text-sm">
            Delete “{s.title}” with its transcript, AI answers and notes? This can't be undone.
          </p>
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => setConfirmDelete(false)} disabled={busy}>
              Cancel
            </Button>
            <Button variant="danger" onClick={() => void remove()} disabled={busy}>
              Delete session
            </Button>
          </div>
        </Card>
      )}
      <ExportBar summary={s} />
    </header>
  );
}

/** Export as Markdown or plain text, optionally with AI answers (SES-007, F-MM-06). */
function ExportBar({ summary: s }: { summary: SessionSummary }) {
  const [format, setFormat] = useState<ExportFormat>("markdown");
  const [withExchanges, setWithExchanges] = useState(true);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<{ ok: boolean; text: string } | null>(null);

  const run = async () => {
    setBusy(true);
    setResult(null);
    try {
      const path = await ipc.sessionExport(s.id, { format, includeExchanges: withExchanges, path: null });
      setResult({ ok: true, text: `Exported to ${path}` });
    } catch (e) {
      setResult({ ok: false, text: `Couldn't export. ${asUserError(e).message}` });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex flex-col gap-1">
      <div className="flex flex-wrap items-center gap-3">
        <Select
          aria-label="Export format"
          value={format}
          onChange={setFormat}
          options={[
            { value: "markdown", label: "Markdown (.md)" },
            { value: "text", label: "Plain text (.txt)" },
          ]}
        />
        <span className="flex items-center gap-2 text-sm">
          <Toggle label="Include AI answers" checked={withExchanges} onChange={setWithExchanges} />
          Include AI answers
        </span>
        <Button size="sm" onClick={() => void run()} disabled={busy}>
          {busy ? "Exporting…" : "Export"}
        </Button>
      </div>
      {result && (
        <p
          role={result.ok ? "status" : "alert"}
          className={result.ok ? "text-xs text-success" : "text-xs text-danger"}
        >
          {result.text}
        </p>
      )}
    </div>
  );
}

function NotesPanel({
  detail,
  regenerating,
  onRegenerate,
}: {
  detail: Detail;
  regenerating: boolean;
  onRegenerate: () => void;
}) {
  const { notes, summary } = detail;
  const canRegenerate = summary.status !== "active";
  return (
    <div className="flex flex-col gap-3">
      {notes ? (
        <Card className="p-4">
          <Markdown text={notes.markdown} />
          <p className="mt-3 text-xs text-fg-muted">
            Written by {notes.model} on {formatDate(notes.createdAt)}
          </p>
        </Card>
      ) : (
        <p className="text-sm text-fg-muted">
          {summary.status === "active"
            ? "Notes are written when the session ends."
            : "This session has no notes. They may have failed to generate; you can write them again."}
        </p>
      )}
      {canRegenerate && (
        <div className="flex items-center gap-3">
          <Button size="sm" onClick={onRegenerate} disabled={regenerating}>
            {regenerating ? "Writing notes…" : notes ? "Regenerate notes" : "Generate notes"}
          </Button>
          {regenerating && (
            <span role="status" className="text-xs text-fg-muted">
              Notes are being written in the background with your Smart tier.
            </span>
          )}
        </div>
      )}
    </div>
  );
}

function TranscriptPanel({ detail }: { detail: Detail }) {
  if (detail.segments.length === 0) {
    return <p className="text-sm text-fg-muted">No transcript was saved for this session.</p>;
  }
  return (
    <ol aria-label="Transcript" className="flex flex-col gap-2">
      {detail.segments.map((seg) => (
        <li key={seg.id} className="flex gap-3 text-sm">
          <span className="w-14 shrink-0 font-mono text-xs text-fg-muted">{formatOffset(seg.tStartMs)}</span>
          <span
            className={seg.channel === "you" ? "w-12 shrink-0 text-accent" : "w-12 shrink-0 text-warning"}
          >
            {seg.channel === "you" ? "You" : "Them"}
          </span>
          <span className={seg.isEcho ? "text-fg-muted italic" : undefined}>{seg.text}</span>
        </li>
      ))}
    </ol>
  );
}

function ExchangesPanel({ exchanges }: { exchanges: Exchange[] }) {
  if (exchanges.length === 0) {
    return <p className="text-sm text-fg-muted">No AI answers in this session.</p>;
  }
  return (
    <ol aria-label="AI answers" className="flex flex-col gap-3">
      {exchanges.map((x) => (
        <li key={x.id}>
          <Card className="flex flex-col gap-2 p-3">
            <p className="flex flex-wrap items-center gap-2 text-xs text-fg-muted">
              <Badge tone="accent">{MODE_LABELS[x.mode]}</Badge>
              <span>
                {x.tier === "fast" ? "Fast" : "Smart"} · {x.model}
              </span>
              <span>{formatDate(x.createdAt)}</span>
              {x.status === "cancelled" && <Badge tone="warning">Cancelled</Badge>}
              {x.status === "error" && <Badge tone="danger">Failed</Badge>}
            </p>
            {x.userText && <p className="text-sm font-medium">{x.userText}</p>}
            {x.responseText ? (
              <Markdown text={x.responseText} />
            ) : (
              <p className="text-sm text-fg-muted">No answer was received.</p>
            )}
          </Card>
        </li>
      ))}
    </ol>
  );
}
