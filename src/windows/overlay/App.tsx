import { useEffect, useRef, useState } from "react";
import { Badge, Button, Card } from "@/components/ui";
import { asUserError, events, ipc } from "@/lib/ipc";
import type { OverlayState } from "@/lib/bindings/OverlayState";
import type { RequestId } from "@/lib/bindings/RequestId";

/** Phase 0 placeholder overlay. The real layout arrives in A4-01. */
export function App() {
  const [overlay, setOverlay] = useState<OverlayState | null>(null);
  const [text, setText] = useState("");
  const [requestId, setRequestId] = useState<RequestId | null>(null);
  const [error, setError] = useState<string | null>(null);
  const buffer = useRef("");

  useEffect(() => {
    ipc.overlayGet().then(setOverlay, (e) => setError(asUserError(e).message));
    const off = events.onOverlayState(setOverlay);
    return () => {
      off.then((f) => f());
    };
  }, []);

  const say = async () => {
    buffer.current = "";
    setText("");
    setError(null);
    try {
      const { requestId: id } = await ipc.aiRun({ mode: "say" }, (ev) => {
        if (ev.type === "delta") {
          buffer.current += ev.text;
          setText(buffer.current);
        } else if (ev.type === "error") {
          setError(ev.message);
        }
        if (ev.type === "done" || ev.type === "cancelled" || ev.type === "error") setRequestId(null);
      });
      setRequestId(id);
    } catch (e) {
      setError(asUserError(e).message);
    }
  };

  return (
    <main className="h-full p-2">
      <Card translucent className="flex h-full flex-col gap-3 p-3">
        <header className="flex items-center gap-2">
          <span className="text-sm font-semibold">Veilr</span>
          {overlay && <Badge tone="accent">{overlay.tier}</Badge>}
          {overlay?.clickThrough && <Badge tone="warning">click-through</Badge>}
        </header>
        <section aria-live="polite" className="min-h-0 flex-1 overflow-auto text-sm whitespace-pre-wrap">
          {text || <span className="text-fg-muted">Press "What should I say?" to stream a mock answer.</span>}
        </section>
        {error && (
          <p role="alert" className="text-sm text-danger">
            {error}
          </p>
        )}
        <footer className="flex gap-2">
          <Button variant="primary" size="sm" onClick={say}>
            What should I say?
          </Button>
          {requestId && (
            <Button size="sm" onClick={() => ipc.aiCancel(requestId)}>
              Cancel
            </Button>
          )}
        </footer>
      </Card>
    </main>
  );
}
