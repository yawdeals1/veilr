import { useState } from "react";
import { Button, Card, Select, Toggle } from "@/components/ui";
import { asUserError, ipc } from "@/lib/ipc";
import { ErrorText, Group, NumberField, Row, Section } from "../fields";
import { useSettings } from "../store";

/** Days offered when switching from "Keep forever" to automatic deletion. */
const DEFAULT_RETENTION_DAYS = 30;

/** Sessions and privacy: retention, screenshots, delete all data (SES-008, SES-009, SCR-004). */
export function Privacy() {
  const { settings, save } = useSettings();
  const days = settings.privacy.retentionDays;
  const setPrivacy = (patch: Partial<typeof settings.privacy>) =>
    void save((s) => ({ ...s, privacy: { ...s.privacy, ...patch } }));

  return (
    <Section
      title="Sessions and privacy"
      description="Everything stays on this computer. Veilr has no account, no server and no telemetry."
    >
      <Group title="Keeping sessions">
        <Row label="Keep sessions" hint="Old sessions are deleted when Veilr starts.">
          <Select
            aria-label="Keep sessions"
            value={days === null ? "forever" : "days"}
            onChange={(v) => setPrivacy({ retentionDays: v === "forever" ? null : DEFAULT_RETENTION_DAYS })}
            options={[
              { value: "forever", label: "Forever" },
              { value: "days", label: "For a number of days" },
            ]}
          />
        </Row>
        {days !== null && (
          <NumberField
            label="Delete sessions older than"
            unit="days"
            value={days}
            min={1}
            max={3650}
            onCommit={(n) => setPrivacy({ retentionDays: n })}
          />
        )}
        <Row
          label="Keep screenshots with sessions"
          hint="Off by default: screenshots are sent to your AI provider and then dropped from memory."
        >
          <Toggle
            label="Keep screenshots with sessions"
            checked={settings.privacy.attachScreenshotsToSession}
            onChange={(on) => setPrivacy({ attachScreenshotsToSession: on })}
          />
        </Row>
      </Group>
      <DeleteAllData />
    </Section>
  );
}

/** "Delete all data" with a confirmation step (SES-009). */
function DeleteAllData() {
  const { reload } = useSettings();
  const [confirming, setConfirming] = useState(false);
  const [includeModels, setIncludeModels] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState(false);

  const wipe = async () => {
    setBusy(true);
    setError(null);
    try {
      await ipc.dataWipe(includeModels);
      await reload();
      setDone(true);
      setConfirming(false);
    } catch (e) {
      setError(asUserError(e).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <Group title="Delete all data">
      <p className="-mt-2 text-xs text-fg-muted">
        Removes every session, transcript, note, personal document, setting and log, and all Veilr API keys
        from Windows Credential Manager.
      </p>
      {done && (
        <p role="status" className="text-sm text-success">
          All Veilr data was deleted.
        </p>
      )}
      {confirming ? (
        <Card
          role="alertdialog"
          aria-label="Delete all data?"
          className="flex flex-col gap-3 border-danger/60 p-3"
        >
          <p className="text-sm">This can't be undone. Delete all Veilr data?</p>
          <Row label="Also delete downloaded Whisper models">
            <Toggle
              label="Also delete downloaded Whisper models"
              checked={includeModels}
              onChange={setIncludeModels}
            />
          </Row>
          {error && <ErrorText>{error}</ErrorText>}
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => setConfirming(false)} disabled={busy}>
              Cancel
            </Button>
            <Button variant="danger" onClick={() => void wipe()} disabled={busy}>
              {busy ? "Deleting…" : "Delete everything"}
            </Button>
          </div>
        </Card>
      ) : (
        <div className="flex justify-end">
          <Button
            variant="danger"
            onClick={() => {
              setDone(false);
              setConfirming(true);
            }}
          >
            Delete all data…
          </Button>
        </div>
      )}
    </Group>
  );
}
