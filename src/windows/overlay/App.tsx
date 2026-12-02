import { useCallback, useEffect, useRef, useState } from "react";
import { Button, Card } from "@/components/ui";
import { asUserError, events, ipc } from "@/lib/ipc";
import type { GoUsageEvent } from "@/lib/bindings/GoUsageEvent";
import type { ListeningState } from "@/lib/bindings/ListeningState";
import type { OverlayState } from "@/lib/bindings/OverlayState";
import type { SessionSummary } from "@/lib/bindings/SessionSummary";
import { ActionBar, AskForm, FollowUpForm } from "./ActionBar";
import { CaptureWarning } from "./CaptureWarning";
import { Header } from "./Header";
import { NotesReady } from "./NotesReady";
import { copyText, isListening } from "./labels";
import { ResponseView } from "./ResponseView";
import { SetupPrompt } from "./SetupPrompt";
import { usePanelLook } from "./theme";
import { TranscriptView } from "./Transcript";
import { useAssistant } from "./useAssistant";
import { useTranscript } from "./useTranscript";

/** True when a key event comes from a text field (where Ctrl+C / Esc keep their usual meaning). */
function inTextField(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName))
  );
}

/**
 * The overlay panel (PRD §7.1). Expanded: header, response, transcript, action bar with
 * Ask. Compact: header and response only; the Ask hotkey still brings up the input.
 */
export function App() {
  const [overlay, setOverlay] = useState<OverlayState | null>(null);
  const [listening, setListening] = useState<ListeningState | null>(null);
  const [session, setSession] = useState<SessionSummary | null>(null);
  const [goUsage, setGoUsage] = useState<GoUsageEvent | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [setupPrompt, setSetupPrompt] = useState<string | null>(null);
  /** Notes of an ended session were written (J-02). */
  const [notesReady, setNotesReady] = useState(false);
  /** Ask input shown in compact layout after the Ask hotkey. */
  const [asking, setAsking] = useState(false);
  const [focusAsk, setFocusAsk] = useState(0);
  const askInput = useRef<HTMLInputElement>(null);
  const assistant = useAssistant();
  const transcript = useTranscript(session?.id ?? null);
  const { cancel } = assistant;
  // F-OV-08, USA-003: theme and font size follow the overlay state (and so Settings).
  usePanelLook(overlay?.theme ?? "dark", overlay?.fontSizePx ?? 14);

  const fail = useCallback((e: unknown) => setError(asUserError(e).message), []);

  useEffect(() => {
    ipc.overlayGet().then(setOverlay, fail);
    ipc.listeningGet().then(setListening, fail);
    ipc.sessionActive().then(setSession, fail);
    const offs = [
      events.onOverlayState(setOverlay),
      // AUD-007: the header follows pause/resume and device loss as soon as the Core emits.
      events.onListeningState(setListening),
      events.onSessionState(setSession),
      events.onGoUsage(setGoUsage),
      events.onNotesReady(() => setNotesReady(true)),
      events.onHotkeyAction(({ action }) => {
        // The Core focuses the window for Ask (OVL-005); the UI focuses the input.
        if (action === "ask") {
          setAsking(true);
          setFocusAsk((n) => n + 1);
        }
        // Ctrl+Shift+X is global; it also stops a request this panel started (F-AI-07).
        if (action === "cancel") cancel();
      }),
      // HKY-004: an AI hotkey with no provider configured shows the panel and this prompt.
      events.onUserError((e) => {
        if (e.code === "not_configured") setSetupPrompt(e.message);
        else if (e.code !== "capture_exclusion") setError(e.message);
      }),
    ];
    return () => {
      offs.forEach((off) => void off.then((f) => f()));
    };
  }, [cancel, fail]);

  useEffect(() => {
    if (focusAsk) askInput.current?.focus();
  }, [focusAsk]);

  const last = assistant.exchanges[assistant.exchanges.length - 1];
  const lastText = last && !assistant.running ? last.text : "";

  // Panel-local keys: Esc cancels (F-AI-07); Ctrl+C with nothing selected copies the
  // latest response (F-AI-08). Ctrl+Shift+X here only matters in a browser, where the
  // global shortcut doesn't exist.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const key = e.key.toLowerCase();
      if (e.key === "Escape" && !inTextField(e.target)) {
        cancel();
      } else if (e.ctrlKey && e.shiftKey && key === "x") {
        e.preventDefault();
        cancel();
      } else if (e.ctrlKey && !e.shiftKey && !e.altKey && key === "c" && !inTextField(e.target)) {
        if (lastText && !window.getSelection()?.toString()) {
          e.preventDefault();
          void copyText(lastText);
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [cancel, lastText]);

  const compact = overlay?.layout === "compact";
  const canFollowUp = !!assistant.threadId && last?.state === "done";

  const askProps = {
    inputRef: askInput,
    onSubmit: (req: Parameters<typeof assistant.run>[0]) => {
      setAsking(false);
      assistant.run(req);
    },
    onEscape: () => {
      setAsking(false);
      askInput.current?.blur();
    },
  };

  return (
    // OVL-009: opacity is CSS on the panel root; the window itself stays transparent.
    <main className="h-full p-2" style={{ opacity: overlay?.opacity ?? 1 }}>
      <Card translucent className="flex h-full flex-col gap-2 p-3">
        <Header
          overlay={overlay}
          listening={listening}
          session={session}
          goUsage={goUsage}
          onToggleListening={() => {
            if (!listening) return;
            const resume = !isListening(listening);
            ipc.listeningSet(resume, resume).then(setListening, fail);
          }}
          onToggleLayout={() =>
            ipc
              .overlaySet({ clickThrough: null, opacity: null, layout: compact ? "expanded" : "compact" })
              .then(setOverlay, fail)
          }
          onOpenSettings={() => void ipc.windowOpen("settings").catch(fail)}
          onOpenLibrary={() => void ipc.windowOpen("library").catch(fail)}
        />
        {overlay && <CaptureWarning status={overlay.captureExclusion} />}
        {setupPrompt && (
          <SetupPrompt
            message={setupPrompt}
            onOpenSettings={() => {
              setSetupPrompt(null);
              void ipc.windowOpen("settings").catch(fail);
            }}
            onDismiss={() => setSetupPrompt(null)}
          />
        )}
        {notesReady && (
          <NotesReady
            onOpen={() => {
              setNotesReady(false);
              void ipc.windowOpen("library").catch(fail);
            }}
            onDismiss={() => setNotesReady(false)}
          />
        )}
        {error && (
          <div
            role="alert"
            className="flex items-start gap-2 rounded-md bg-danger/10 px-2.5 py-1.5 text-xs text-danger"
          >
            <p className="flex-1">{error}</p>
            <Button variant="ghost" size="sm" className="h-5 px-1.5" onClick={() => setError(null)}>
              Dismiss
            </Button>
          </div>
        )}
        <ResponseView
          exchanges={assistant.exchanges}
          onCancel={assistant.cancel}
          onRetry={assistant.retry}
          placeholder="Press Say for a suggested reply, or ask anything below."
        />
        {canFollowUp && <FollowUpForm onSubmit={assistant.followUp} />}
        {!compact && <TranscriptView lines={transcript} />}
        {compact ? (
          asking && <AskForm {...askProps} />
        ) : (
          <ActionBar onRun={(mode) => assistant.run({ mode })} {...askProps} />
        )}
      </Card>
    </main>
  );
}
