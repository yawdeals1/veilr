import { useEffect, useState, type ReactNode } from "react";
import { Button, cn } from "@/components/ui";
import { asUserError, ipc } from "@/lib/ipc";
import type { SessionSummary } from "@/lib/bindings/SessionSummary";
import { Audio } from "../settings/sections/Audio";
import { Models } from "../settings/sections/Models";
import { Providers } from "../settings/sections/Providers";
import { Transcription } from "../settings/sections/Transcription";
import { SettingsContext, useSettingsStore, type SaveStatus } from "../settings/store";
import { RecoveryPrompt } from "./recovery/RecoveryPrompt";
import { CaptureTest, Done, HotkeyOverview, Welcome } from "./steps";

/** Wizard step ids, in order (ONB-001). */
export type StepId = "welcome" | "audio" | "transcription" | "ai" | "hotkeys" | "capture" | "done";

interface Step {
  id: StepId;
  label: string;
  /** Every step but the responsible-use notice can be skipped (ONB-002). */
  skippable: boolean;
  render: () => ReactNode;
}

function SaveLine({ status }: { status: SaveStatus }) {
  if (status.kind !== "error") return null;
  return (
    <p role="alert" className="text-sm text-danger">
      Not saved. {status.error.message}
    </p>
  );
}

/**
 * Onboarding window. Shows the crash-recovery prompt first when a session was interrupted
 * (SES-003), then the first-run wizard (ONB-001, ONB-002, F-ON-01, F-ON-02).
 */
export function App() {
  const [pending, setPending] = useState<SessionSummary[] | null>(null);
  /** At least one interrupted session was resolved in this window. */
  const [recovered, setRecovered] = useState(false);

  useEffect(() => {
    // If the check fails, go straight to the wizard: recovery is offered again next launch.
    ipc.sessionPendingRecovery().then(setPending, () => setPending([]));
  }, []);

  if (pending === null) return <p className="p-8 text-sm text-fg-muted">Loading…</p>;
  if (pending.length > 0) {
    return (
      <main className="mx-auto flex max-w-xl flex-col gap-4 p-8">
        <RecoveryPrompt
          session={pending[0]!}
          onResolved={() => {
            setRecovered(true);
            setPending(pending.slice(1));
          }}
        />
      </main>
    );
  }
  return recovered ? <AfterRecovery /> : <Wizard />;
}

/**
 * After the recovery prompt (J-02: Veilr opens this window at launch when a session was
 * interrupted): someone who already finished setup is done; anyone else continues with
 * the wizard.
 */
function AfterRecovery() {
  const { api } = useSettingsStore();
  if (!api) return <p className="p-8 text-sm text-fg-muted">Loading…</p>;
  if (!api.settings.onboardingComplete) return <Wizard />;
  return (
    <main className="mx-auto flex max-w-xl flex-col gap-2 p-8">
      <h1 className="text-lg font-semibold">All set</h1>
      <p className="text-sm text-fg-muted">Your session is taken care of. You can close this window.</p>
    </main>
  );
}

/** First-run setup wizard. Revisit any step from Settings › About › Run setup again. */
export function Wizard() {
  const { api, status, loadError } = useSettingsStore();
  const [index, setIndex] = useState(0);
  // `null` until the user touches the box: someone who already finished setup has
  // acknowledged the notice before.
  const [ackChoice, setAcknowledged] = useState<boolean | null>(null);
  const acknowledged = ackChoice ?? api?.settings.onboardingComplete ?? false;
  const [skipped, setSkipped] = useState<ReadonlySet<StepId>>(new Set());
  const [finishing, setFinishing] = useState(false);
  const [finished, setFinished] = useState(false);
  const [finishError, setFinishError] = useState<string | null>(null);

  const steps: Step[] = [
    {
      id: "welcome",
      label: "Welcome",
      skippable: false,
      render: () => <Welcome acknowledged={acknowledged} onAcknowledge={setAcknowledged} />,
    },
    { id: "audio", label: "Audio devices", skippable: true, render: () => <Audio /> },
    { id: "transcription", label: "Transcription", skippable: true, render: () => <Transcription /> },
    {
      id: "ai",
      label: "AI provider",
      skippable: true,
      render: () => (
        <div className="flex flex-col gap-8">
          <Providers />
          <Models />
        </div>
      ),
    },
    { id: "hotkeys", label: "Hotkeys", skippable: true, render: () => <HotkeyOverview /> },
    { id: "capture", label: "Capture test", skippable: true, render: () => <CaptureTest /> },
    {
      id: "done",
      label: "Done",
      skippable: false,
      render: () => (
        <Done skipped={steps.filter((s) => skipped.has(s.id)).map((s) => s.label.toLowerCase())} />
      ),
    },
  ];
  const step = steps[index]!;
  const last = index === steps.length - 1;
  const locked = !acknowledged;

  const go = (to: number) => {
    if (to > 0 && locked) return;
    setIndex(Math.max(0, Math.min(steps.length - 1, to)));
  };
  const next = () => {
    setSkipped((cur) => {
      const s = new Set(cur);
      s.delete(step.id);
      return s;
    });
    go(index + 1);
  };
  const skip = () => {
    setSkipped((cur) => new Set(cur).add(step.id));
    go(index + 1);
  };

  const finish = async () => {
    if (!api) return;
    setFinishing(true);
    setFinishError(null);
    const error = await api.save((s) => ({ ...s, onboardingComplete: true }));
    if (error) {
      setFinishError(error.message);
      setFinishing(false);
      return;
    }
    setFinished(true);
    setFinishing(false);
    try {
      await ipc.windowOpen("overlay");
    } catch (e) {
      setFinishError(`Setup is saved, but the panel didn't open. ${asUserError(e).message}`);
    }
  };

  if (finished) {
    return (
      <main className="mx-auto flex max-w-xl flex-col gap-3 p-8">
        <h1 className="text-2xl font-semibold">Setup complete</h1>
        <p className="text-sm text-fg-muted">
          Veilr is ready. Press {api?.settings.hotkeys.toggleOverlay ?? "the panel hotkey"} to show or hide
          the panel. You can close this window.
        </p>
        {finishError && (
          <p role="alert" className="text-sm text-danger">
            {finishError}
          </p>
        )}
      </main>
    );
  }

  return (
    <main className="mx-auto flex h-full max-w-5xl flex-col gap-4 p-6">
      <header className="flex items-baseline justify-between gap-4">
        <h1 className="text-xl font-semibold">Set up Veilr</h1>
        <p className="text-sm text-fg-muted">
          Step {index + 1} of {steps.length}
        </p>
      </header>
      {loadError && (
        <p role="alert" className="text-sm text-danger">
          Couldn't load settings. {loadError.message}
        </p>
      )}
      <div className="flex min-h-0 flex-1 gap-6">
        <nav aria-label="Setup steps" className="w-48 shrink-0">
          <ol className="flex flex-col gap-1">
            {steps.map((s, i) => (
              <li key={s.id}>
                <button
                  type="button"
                  aria-current={i === index ? "step" : undefined}
                  disabled={i > 0 && locked}
                  onClick={() => go(i)}
                  className={cn(
                    "flex w-full items-center justify-between rounded-md px-3 py-1.5 text-left text-sm transition",
                    "focus-visible:outline-2 focus-visible:outline-accent disabled:cursor-not-allowed disabled:opacity-40",
                    i === index ? "bg-white/10 text-fg" : "text-fg-muted hover:text-fg",
                  )}
                >
                  {s.label}
                  {skipped.has(s.id) && <span className="text-xs text-fg-muted">Skipped</span>}
                </button>
              </li>
            ))}
          </ol>
        </nav>
        <section aria-label={step.label} className="flex min-w-0 flex-1 flex-col gap-4 overflow-y-auto">
          {api ? (
            <SettingsContext.Provider value={api}>{step.render()}</SettingsContext.Provider>
          ) : (
            !loadError && <p className="text-sm text-fg-muted">Loading…</p>
          )}
        </section>
      </div>
      <footer className="flex flex-wrap items-center justify-between gap-3 border-t border-border pt-4">
        <div className="flex flex-col gap-1">
          <SaveLine status={status} />
          {finishError && (
            <p role="alert" className="text-sm text-danger">
              {finishError}
            </p>
          )}
          {index === 0 && locked && (
            <p className="text-xs text-fg-muted">
              Tick the box above to continue. This step can't be skipped.
            </p>
          )}
        </div>
        <div className="ml-auto flex gap-2">
          {index > 0 && (
            <Button variant="ghost" onClick={() => go(index - 1)}>
              Back
            </Button>
          )}
          {step.skippable && (
            <Button variant="ghost" onClick={skip}>
              Skip
            </Button>
          )}
          {last ? (
            <Button variant="primary" onClick={() => void finish()} disabled={!api || finishing}>
              {finishing ? "Saving…" : "Finish"}
            </Button>
          ) : (
            <Button variant="primary" onClick={next} disabled={locked}>
              {index === 0 ? "Continue" : "Next"}
            </Button>
          )}
        </div>
      </footer>
    </main>
  );
}
