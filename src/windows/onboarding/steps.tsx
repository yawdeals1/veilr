import { useState } from "react";
import { Badge, Button, Card } from "@/components/ui";
import { asUserError, ipc } from "@/lib/ipc";
import type { CaptureTestResult } from "@/lib/bindings/CaptureTestResult";
import { SHORTCUTS } from "../settings/hotkeys";
import { useSettings } from "../settings/store";
import { Group, Section } from "../settings/fields";

/** Welcome and the responsible-use notice the user must acknowledge (ONB-001, PRD §4). */
export function Welcome({
  acknowledged,
  onAcknowledge,
}: {
  acknowledged: boolean;
  onAcknowledge: (on: boolean) => void;
}) {
  return (
    <Section
      title="Welcome to Veilr"
      description="A free, private copilot for your calls and meetings. It listens, transcribes and suggests what to say. Your keys, transcripts and notes stay on this computer."
    >
      <Group title="Use Veilr responsibly">
        <ul className="list-disc pl-5 text-sm text-fg-muted">
          <li>Veilr is a productivity and accessibility tool. Use it only where you're allowed to.</li>
          <li>
            Using a hidden assistant in proctored exams, job interviews or anywhere it breaks rules, laws or
            consent requirements is your responsibility and may violate those rules.
          </li>
          <li>Recording or transcribing other people may need their consent, depending on where you are.</li>
          <li>Hiding the panel from screen sharing is best-effort and may not work in every app.</li>
        </ul>
        <label className="flex items-center gap-2 text-sm">
          <input
            type="checkbox"
            className="h-4 w-4 accent-(--color-accent)"
            checked={acknowledged}
            onChange={(e) => onAcknowledge(e.target.checked)}
          />
          I understand and will use Veilr responsibly.
        </label>
      </Group>
    </Section>
  );
}

/** Read-only list of the global hotkeys, with a way to change them in Settings (ONB-001). */
export function HotkeyOverview() {
  const { settings } = useSettings();
  const hk = settings.hotkeys;
  const rows = SHORTCUTS.filter((s) => hk[s.key]);
  return (
    <Section
      title="Hotkeys"
      description="Veilr works from anywhere with these shortcuts, even while the panel is hidden or click-through is on."
    >
      <Group>
        <dl className="grid grid-cols-[1fr_auto] gap-x-6 gap-y-2 text-sm">
          {rows.map((s) => (
            <div key={s.key} className="contents">
              <dt className="text-fg-muted">{s.label}</dt>
              <dd>
                <kbd className="rounded border border-border bg-white/5 px-1.5 py-0.5 font-mono text-xs">
                  {hk[s.key]}
                </kbd>
              </dd>
            </div>
          ))}
          <div className="contents">
            <dt className="text-fg-muted">Move the panel</dt>
            <dd>
              <kbd className="rounded border border-border bg-white/5 px-1.5 py-0.5 font-mono text-xs">
                {hk.moveModifier}+Arrows
              </kbd>
            </dd>
          </div>
        </dl>
        <div>
          <Button size="sm" onClick={() => void ipc.windowOpen("settings")}>
            Change hotkeys in Settings
          </Button>
        </div>
      </Group>
    </Section>
  );
}

/** Checks that the panel is hidden from screen capture (ONB-001, OVL-010). */
export function CaptureTest() {
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<CaptureTestResult | null>(null);
  const [error, setError] = useState<string | null>(null);

  const run = async () => {
    setBusy(true);
    setError(null);
    setResult(null);
    try {
      setResult(await ipc.captureTest());
    } catch (e) {
      setError(asUserError(e).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <Section
      title="Capture test"
      description="Veilr takes a screenshot of your screen, the way screen sharing would, and checks whether the panel shows up in it. The screenshot is never saved."
    >
      <Group>
        <div>
          <Button variant="primary" onClick={() => void run()} disabled={busy}>
            {busy ? "Testing…" : result ? "Run the test again" : "Run capture test"}
          </Button>
        </div>
        {error && (
          <p role="alert" className="text-sm text-danger">
            The test couldn't run. {error}
          </p>
        )}
        {result && (
          <Card className="flex flex-col gap-2 p-3" role="status">
            {result.passed ? (
              <p className="flex items-center gap-2 text-sm">
                <Badge tone="success">Passed</Badge> The panel was hidden from the capture.
              </p>
            ) : (
              <p className="flex items-center gap-2 text-sm">
                <Badge tone="warning">Visible</Badge> The panel showed up in the capture. Hiding from screen
                sharing is best-effort; some apps and older Windows versions can still see it.
              </p>
            )}
            {result.thumbnailB64 && (
              <img
                alt="What screen sharing sees"
                className="max-h-48 self-start rounded-md border border-border"
                src={`data:image/jpeg;base64,${result.thumbnailB64}`}
              />
            )}
          </Card>
        )}
      </Group>
    </Section>
  );
}

/** Last step: what was skipped, and where to finish setting it up (ONB-002). */
export function Done({ skipped }: { skipped: string[] }) {
  return (
    <Section title="You're ready" description="Press Finish to open the panel and start your first session.">
      <Group>
        {skipped.length > 0 ? (
          <p className="text-sm text-fg-muted">
            You skipped: {skipped.join(", ")}. You can finish these any time in Settings, or run this setup
            again from Settings › About.
          </p>
        ) : (
          <p className="text-sm text-fg-muted">
            Everything is set up. You can change any of it later in Settings.
          </p>
        )}
      </Group>
    </Section>
  );
}
