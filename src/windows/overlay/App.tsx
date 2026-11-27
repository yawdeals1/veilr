import { useEffect, useRef, useState, type FormEvent } from "react";
import { Badge, Button, Card, Input } from "@/components/ui";
import { asUserError, events, ipc } from "@/lib/ipc";
import type { AiRunRequest } from "@/lib/bindings/AiRunRequest";
import type { ListeningState } from "@/lib/bindings/ListeningState";
import type { OverlayState } from "@/lib/bindings/OverlayState";
import type { RequestId } from "@/lib/bindings/RequestId";
import { CaptureWarning } from "./CaptureWarning";
import { SetupPrompt } from "./SetupPrompt";

const isListening = (s: ListeningState) => s.mic === "listening" || s.system === "listening";
const isOpen = (s: ListeningState) => [s.mic, s.system].some((c) => c === "listening" || c === "paused");

/** Header indicator for pause/resume (F-AU-08) and per-channel device loss (REL-002). */
function ListeningIndicator({ state }: { state: ListeningState }) {
  const lost = (
    [
      ["You", state.mic],
      ["Them", state.system],
    ] as const
  ).filter(([, c]) => c === "disconnected");
  return (
    <>
      {isListening(state) ? (
        <Badge tone="success">listening</Badge>
      ) : (
        isOpen(state) && (
          <Badge tone="warning" title="Nothing is sent for transcription. Press Ctrl+Shift+L to resume.">
            paused
          </Badge>
        )
      )}
      {lost.map(([who]) => (
        <Badge key={who} tone="danger" title="Reconnect the device. Veilr picks it up again on its own.">
          {who}: disconnected
        </Badge>
      ))}
    </>
  );
}

/** Placeholder overlay. The real layout arrives in A4-01, the full Ask flow in A4-05. */
export function App() {
  const [overlay, setOverlay] = useState<OverlayState | null>(null);
  const [listening, setListening] = useState<ListeningState | null>(null);
  const [text, setText] = useState("");
  const [requestId, setRequestId] = useState<RequestId | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);
  const [question, setQuestion] = useState("");
  const [setupPrompt, setSetupPrompt] = useState<string | null>(null);
  const buffer = useRef("");
  const askInput = useRef<HTMLInputElement>(null);

  useEffect(() => {
    ipc.overlayGet().then(setOverlay, (e) => setError(asUserError(e).message));
    ipc.listeningGet().then(setListening, (e) => setError(asUserError(e).message));
    const offs = [
      events.onOverlayState(setOverlay),
      // AUD-007: the header follows pause/resume and device loss as soon as the Core emits.
      events.onListeningState(setListening),
      // The Core focuses the window for Ask (OVL-005); the UI focuses the input.
      events.onHotkeyAction(({ action }) => {
        if (action === "ask") setAsking(true);
      }),
      // HKY-004: an AI hotkey with no provider configured shows the panel and this prompt.
      events.onUserError((e) => {
        if (e.code === "not_configured") setSetupPrompt(e.message);
        else if (e.code !== "capture_exclusion") setError(e.message);
      }),
    ];
    return () => {
      offs.forEach((off) => off.then((f) => f()));
    };
  }, []);

  useEffect(() => {
    if (asking) askInput.current?.focus();
  }, [asking]);

  const run = async (req: AiRunRequest) => {
    buffer.current = "";
    setText("");
    setError(null);
    try {
      const { requestId: id } = await ipc.aiRun(req, (ev) => {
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

  const submitAsk = (e: FormEvent) => {
    e.preventDefault();
    const q = question.trim();
    if (!q) return;
    setQuestion("");
    setAsking(false);
    void run({ mode: "ask", text: q });
  };

  return (
    <main className="h-full p-2">
      <Card translucent className="flex h-full flex-col gap-3 p-3">
        <header data-tauri-drag-region className="flex cursor-move items-center gap-2 select-none">
          <span data-tauri-drag-region className="text-sm font-semibold">
            Veilr
          </span>
          {overlay && <Badge tone="accent">{overlay.tier}</Badge>}
          {listening && <ListeningIndicator state={listening} />}
          {overlay?.clickThrough && (
            <Badge tone="warning" title="Clicks pass through the panel. Press Ctrl+Shift+T to turn this off.">
              click-through
            </Badge>
          )}
        </header>
        {overlay && <CaptureWarning status={overlay.captureExclusion} />}
        {setupPrompt && (
          <SetupPrompt
            message={setupPrompt}
            onOpenSettings={() => {
              setSetupPrompt(null);
              void ipc.windowOpen("settings");
            }}
            onDismiss={() => setSetupPrompt(null)}
          />
        )}
        <section aria-live="polite" className="min-h-0 flex-1 overflow-auto text-sm whitespace-pre-wrap">
          {text || <span className="text-fg-muted">Press "What should I say?" to stream a mock answer.</span>}
        </section>
        {error && (
          <p role="alert" className="text-sm text-danger">
            {error}
          </p>
        )}
        {asking && (
          <form onSubmit={submitAsk}>
            <Input
              ref={askInput}
              aria-label="Ask anything"
              placeholder="Ask anything, then press Enter"
              value={question}
              onChange={(e) => setQuestion(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape") setAsking(false);
              }}
            />
          </form>
        )}
        <footer className="flex flex-wrap gap-2">
          <Button variant="primary" size="sm" onClick={() => run({ mode: "say" })}>
            What should I say?
          </Button>
          {requestId && (
            <Button size="sm" onClick={() => ipc.aiCancel(requestId)}>
              Cancel
            </Button>
          )}
          <span className="flex-1" />
          {listening && isOpen(listening) && (
            <Button
              variant="ghost"
              size="sm"
              title="Ctrl+Shift+L"
              onClick={() => {
                const resume = !isListening(listening);
                ipc.listeningSet(resume, resume).then(setListening, (e) => setError(asUserError(e).message));
              }}
            >
              {isListening(listening) ? "Pause" : "Resume"}
            </Button>
          )}
          <Button variant="ghost" size="sm" onClick={() => ipc.windowOpen("settings")}>
            Settings
          </Button>
          <Button variant="ghost" size="sm" onClick={() => ipc.windowOpen("library")}>
            Library
          </Button>
          <Button variant="ghost" size="sm" onClick={() => ipc.windowOpen("onboarding")}>
            Setup
          </Button>
        </footer>
      </Card>
    </main>
  );
}
