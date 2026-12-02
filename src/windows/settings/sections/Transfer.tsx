import { useId, useRef, useState } from "react";
import { Button, Card } from "@/components/ui";
import type { Settings } from "@/lib/bindings/Settings";
import { ErrorText, Group } from "../fields";
import { useSettings } from "../store";
import { exportSettings, importSettings } from "../transfer";

/** Export and import settings as JSON, without API keys (SET-005, F-PR-07). */
export function Transfer() {
  const { settings, save } = useSettings();
  const fileId = useId();
  const fileRef = useRef<HTMLInputElement>(null);
  const [pending, setPending] = useState<{ name: string; settings: Settings } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);

  const download = () => {
    setError(null);
    const blob = new Blob([exportSettings(settings)], { type: "application/json" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `veilr-settings-${new Date().toISOString().slice(0, 10)}.json`;
    document.body.append(a);
    a.click();
    a.remove();
    URL.revokeObjectURL(url);
    setMessage("Settings exported. API keys are not included.");
  };

  const pick = async (file: File | undefined) => {
    setError(null);
    setMessage(null);
    if (!file) return;
    const r = importSettings(await file.text(), settings);
    if (fileRef.current) fileRef.current.value = "";
    if (!r.ok) return setError(r.error);
    setPending({ name: file.name, settings: r.settings });
  };

  const apply = async () => {
    if (!pending) return;
    const next = pending.settings;
    setPending(null);
    const err = await save(() => next);
    if (err) return setError(`Couldn't import these settings. ${err.message}`);
    setMessage("Settings imported. Add your API keys again under Providers if this is a new computer.");
  };

  return (
    <Group title="Back up settings">
      <p className="-mt-2 text-xs text-fg-muted">
        Save your settings to a file or load them from one. API keys are never exported; add them again after
        importing on another computer.
      </p>
      <div className="flex flex-wrap justify-end gap-2">
        <Button onClick={download}>Export settings</Button>
        <Button onClick={() => fileRef.current?.click()}>Import settings…</Button>
        <label htmlFor={fileId} className="sr-only">
          Settings file to import
        </label>
        <input
          ref={fileRef}
          id={fileId}
          type="file"
          accept=".json,application/json"
          className="hidden"
          onChange={(e) => void pick(e.target.files?.[0])}
        />
      </div>
      {pending && (
        <Card role="alertdialog" aria-label="Import settings?" className="flex flex-col gap-3 p-3">
          <p className="text-sm">
            Replace all current settings with the ones in <span className="font-mono">{pending.name}</span>?
            Your sessions, documents and stored keys are not changed.
          </p>
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => setPending(null)}>
              Cancel
            </Button>
            <Button variant="primary" onClick={() => void apply()}>
              Replace settings
            </Button>
          </div>
        </Card>
      )}
      {message && (
        <p role="status" className="text-xs text-success">
          {message}
        </p>
      )}
      {error && <ErrorText>{error}</ErrorText>}
    </Group>
  );
}
