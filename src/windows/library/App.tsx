import { useEffect, useState } from "react";
import { Card, Input } from "@/components/ui";
import { asUserError, ipc } from "@/lib/ipc";
import type { SessionSummary } from "@/lib/bindings/SessionSummary";

/** Phase 0 placeholder session library. The real window arrives in B6-07. */
export function App() {
  const [query, setQuery] = useState("");
  const [sessions, setSessions] = useState<SessionSummary[]>([]);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    ipc.sessionList(50, 0, query || undefined).then(setSessions, (e) => setError(asUserError(e).message));
  }, [query]);

  return (
    <main className="mx-auto flex max-w-3xl flex-col gap-4 p-6">
      <h1 className="text-xl font-semibold">Session library</h1>
      <Input
        aria-label="Search sessions"
        placeholder="Search sessions"
        value={query}
        onChange={(e) => setQuery(e.target.value)}
      />
      {error && <p role="alert">{error}</p>}
      <ul className="flex flex-col gap-2">
        {sessions.map((s) => (
          <li key={s.id}>
            <Card className="p-3">
              <p className="font-medium">{s.title}</p>
              <p className="text-sm text-fg-muted">
                {Math.round(s.durationMs / 60_000)} min · {s.summaryLine ?? "No notes yet"}
              </p>
            </Card>
          </li>
        ))}
      </ul>
    </main>
  );
}
