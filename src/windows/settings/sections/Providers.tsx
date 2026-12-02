import { useCallback, useEffect, useId, useState } from "react";
import { Badge, Button, Input, Select, Toggle } from "@/components/ui";
import { asUserError, ipc } from "@/lib/ipc";
import type { ProviderInfo } from "@/lib/bindings/ProviderInfo";
import type { ProviderTestResult } from "@/lib/bindings/ProviderTestResult";
import type { UserError } from "@/lib/bindings/UserError";
import { ErrorText, Group, Row, Section } from "../fields";
import { useSettings } from "../store";
import { PRESETS, buildConfig, isHttpUrl, needsInsecureConfirm, type ProviderPreset } from "../providers";
import { GoUsagePanel } from "./GoUsage";

/** Shown in place of a stored key. The key itself never comes back to the UI (SET-002). */
const MASK = "••••••••••••";

/** Providers section: add a provider, store its key, test it (F-PR-01..03, F-PR-08, F-PR-09). */
export function Providers() {
  const { reload } = useSettings();
  const [providers, setProviders] = useState<ProviderInfo[] | null>(null);
  const [error, setError] = useState<UserError | null>(null);

  const refresh = useCallback(async () => {
    try {
      setProviders(await ipc.providersList());
    } catch (e) {
      setError(asUserError(e));
    }
  }, []);

  useEffect(() => {
    ipc.providersList().then(setProviders, (e) => setError(asUserError(e)));
  }, []);

  // A provider change also changes `settings.providers` (and maybe tiers) on the backend.
  const changed = async () => {
    await Promise.all([refresh(), reload()]);
  };

  const go = providers?.find((p) => p.config.kind === "opencode_go");

  return (
    <Section
      title="Providers"
      description="Bring your own API keys. Keys are stored in Windows Credential Manager and are never shown again after you save them."
    >
      {error && <ErrorText>{error.message}</ErrorText>}
      {providers?.length === 0 && <p className="text-sm text-fg-muted">No providers yet. Add one below.</p>}
      {providers?.map((p) => (
        <ProviderRow key={p.config.id} info={p} onChanged={changed} />
      ))}
      {go?.hasKey && <GoUsagePanel />}
      {providers && <AddProvider existing={providers.map((p) => p.config.id)} onAdded={changed} />}
    </Section>
  );
}

function TestResult({ result }: { result: ProviderTestResult }) {
  if (result.ok) {
    return (
      <p role="status" className="text-xs text-success">
        Connected{result.latencyMs !== null ? ` in ${result.latencyMs} ms` : ""}.
      </p>
    );
  }
  return <ErrorText>{result.error?.message ?? "The test failed."}</ErrorText>;
}

function ProviderRow({ info, onChanged }: { info: ProviderInfo; onChanged: () => Promise<void> }) {
  const { config, hasKey } = info;
  const { save } = useSettings();
  const keyId = useId();
  const [testing, setTesting] = useState(false);
  const [result, setResult] = useState<ProviderTestResult | null>(null);
  const [editingKey, setEditingKey] = useState(false);
  const [key, setKey] = useState("");
  const [error, setError] = useState<UserError | null>(null);
  const [confirmRemove, setConfirmRemove] = useState(false);

  const test = async () => {
    setTesting(true);
    setResult(null);
    try {
      setResult(await ipc.providerTest(config.id));
    } catch (e) {
      setResult({ ok: false, latencyMs: null, error: asUserError(e) });
    } finally {
      setTesting(false);
    }
  };

  const run = async (f: () => Promise<unknown>) => {
    setError(null);
    try {
      await f();
      await onChanged();
      return true;
    } catch (e) {
      setError(asUserError(e));
      return false;
    }
  };

  const saveKey = async () => {
    const value = key.trim();
    if (!value) return;
    // Clear the field before anything else so the key doesn't stay in the DOM.
    setKey("");
    if (await run(() => ipc.secretSet(config.id, value))) {
      setEditingKey(false);
      setResult(null);
    }
  };

  const remove = async () => {
    const err = await save((s) => {
      const clear = (t: typeof s.tiers.fast) =>
        t.provider === config.id ? { ...t, provider: null, model: "", vision: false } : t;
      return {
        ...s,
        providers: s.providers.filter((p) => p.id !== config.id),
        tiers: { fast: clear(s.tiers.fast), smart: clear(s.tiers.smart) },
      };
    });
    if (err) return setError(err);
    await run(() => (hasKey ? ipc.secretDelete(config.id) : Promise.resolve()));
  };

  return (
    <Group>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="min-w-0">
          <h3 className="text-sm font-semibold">{config.name}</h3>
          <p className="truncate text-xs text-fg-muted">{config.baseUrl ?? config.id}</p>
        </div>
        <div className="flex items-center gap-2">
          {config.requiresKey ? (
            hasKey ? (
              <Badge tone="success">Key saved</Badge>
            ) : (
              <Badge tone="warning">No key</Badge>
            )
          ) : (
            <Badge>No key needed</Badge>
          )}
          <Button size="sm" onClick={test} disabled={testing}>
            {testing ? "Testing…" : "Test connection"}
          </Button>
        </div>
      </div>

      {config.requiresKey && (
        <div className="flex flex-col gap-2">
          {editingKey || !hasKey ? (
            <form
              className="flex flex-wrap items-center gap-2"
              onSubmit={(e) => {
                e.preventDefault();
                void saveKey();
              }}
            >
              <label htmlFor={keyId} className="text-sm">
                API key for {config.name}
              </label>
              <Input
                id={keyId}
                type="password"
                autoComplete="off"
                spellCheck={false}
                className="w-72 flex-1"
                value={key}
                onChange={(e) => setKey(e.target.value)}
                placeholder="Paste your key"
              />
              <Button type="submit" variant="primary" size="sm" disabled={!key.trim()}>
                Save key
              </Button>
              {hasKey && (
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => {
                    setKey("");
                    setEditingKey(false);
                  }}
                >
                  Cancel
                </Button>
              )}
            </form>
          ) : (
            <div className="flex flex-wrap items-center gap-2 text-sm">
              <span className="text-fg-muted">API key</span>
              <span aria-label="Stored key, hidden" className="font-mono tracking-widest">
                {MASK}
              </span>
              <Button size="sm" variant="ghost" onClick={() => setEditingKey(true)}>
                Replace key
              </Button>
              <Button size="sm" variant="ghost" onClick={() => void run(() => ipc.secretDelete(config.id))}>
                Remove key
              </Button>
            </div>
          )}
        </div>
      )}

      {result && <TestResult result={result} />}
      {error && <ErrorText>{error.message}</ErrorText>}

      <div className="flex justify-end gap-2">
        {confirmRemove ? (
          <>
            <span className="text-xs text-fg-muted">Remove {config.name} and its key?</span>
            <Button size="sm" variant="danger" onClick={() => void remove()}>
              Remove
            </Button>
            <Button size="sm" variant="ghost" onClick={() => setConfirmRemove(false)}>
              Keep
            </Button>
          </>
        ) : (
          <Button size="sm" variant="ghost" onClick={() => setConfirmRemove(true)}>
            Remove provider
          </Button>
        )}
      </div>
    </Group>
  );
}

function AddProvider({ existing, onAdded }: { existing: string[]; onAdded: () => Promise<void> }) {
  const available = PRESETS.filter((p) => p.id === null || !existing.includes(p.id));
  const first = available[0];
  const [presetKey, setPresetKey] = useState(first?.key ?? "custom");
  const preset: ProviderPreset = available.find((p) => p.key === presetKey) ?? (first as ProviderPreset);
  const [name, setName] = useState("");
  const [baseUrl, setBaseUrl] = useState(preset.baseUrl.mode === "default" ? preset.baseUrl.value : "");
  const [key, setKey] = useState("");
  const [requiresKey, setRequiresKey] = useState(true);
  const [allowInsecure, setAllowInsecure] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const ids = { preset: useId(), name: useId(), url: useId(), key: useId(), insecure: useId() };

  const choose = (k: string) => {
    const p = PRESETS.find((x) => x.key === k);
    setPresetKey(k);
    setBaseUrl(p?.baseUrl.mode === "default" ? p.baseUrl.value : "");
    setAllowInsecure(false);
    setError(null);
  };

  const custom = preset.id === null;
  const keyNeeded = custom ? requiresKey : preset.requiresKey;
  const showUrl = preset.baseUrl.mode !== "fixed";
  const insecure = showUrl && needsInsecureConfirm(baseUrl);

  const submit = async () => {
    setError(null);
    if (custom && !name.trim()) return setError("Give this provider a name.");
    if (preset.baseUrl.mode === "required" && !baseUrl.trim()) return setError("Enter the base URL.");
    if (showUrl && baseUrl.trim() && !isHttpUrl(baseUrl)) {
      return setError("The base URL must start with https:// (or http:// for this computer).");
    }
    if (insecure && !allowInsecure) {
      return setError("Confirm that you trust this network to use plain HTTP, or use https://.");
    }
    const config = buildConfig(preset, { name, baseUrl, allowInsecureHttp: allowInsecure, requiresKey });
    if (custom && existing.includes(config.id)) return setError("A provider with this name already exists.");
    const value = key.trim();
    setKey("");
    setBusy(true);
    try {
      await ipc.providerSave(config);
      if (keyNeeded && value) await ipc.secretSet(config.id, value);
      setName("");
      await onAdded();
      // Move the picker off the preset that was just added.
      const next = available.find((p) => p.id !== null && p.id !== config.id) ?? available.find((p) => !p.id);
      if (next) choose(next.key);
    } catch (e) {
      setError(asUserError(e).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <Group title="Add a provider">
      <form
        className="flex flex-col gap-3"
        aria-label="Add a provider"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        <Row label="Provider" htmlFor={ids.preset}>
          <Select
            id={ids.preset}
            value={preset.key}
            onChange={choose}
            options={available.map((p) => ({ value: p.key, label: p.name }))}
          />
        </Row>
        {custom && (
          <Row label="Name" htmlFor={ids.name}>
            <Input
              id={ids.name}
              className="w-72"
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="My endpoint"
            />
          </Row>
        )}
        {showUrl && (
          <Row label="Base URL" htmlFor={ids.url}>
            <Input
              id={ids.url}
              className="w-72"
              value={baseUrl}
              onChange={(e) => setBaseUrl(e.target.value)}
              placeholder={preset.baseUrl.mode === "required" ? preset.baseUrl.placeholder : undefined}
            />
          </Row>
        )}
        {insecure && (
          <Row
            label="Allow plain HTTP to this host"
            hint="Data, including your transcript, is sent unencrypted. Only turn this on for a network you trust."
          >
            <Toggle
              label="Allow plain HTTP to this host"
              checked={allowInsecure}
              onChange={setAllowInsecure}
            />
          </Row>
        )}
        {custom && (
          <Row label="Needs an API key">
            <Toggle label="Needs an API key" checked={requiresKey} onChange={setRequiresKey} />
          </Row>
        )}
        {keyNeeded && (
          <Row label="API key" hint={preset.keyHint} htmlFor={ids.key}>
            <Input
              id={ids.key}
              type="password"
              autoComplete="off"
              spellCheck={false}
              className="w-72"
              value={key}
              onChange={(e) => setKey(e.target.value)}
              placeholder="Paste your key"
            />
          </Row>
        )}
        {error && <ErrorText>{error}</ErrorText>}
        <div className="flex justify-end">
          <Button type="submit" variant="primary" disabled={busy}>
            {busy ? "Adding…" : "Add provider"}
          </Button>
        </div>
      </form>
    </Group>
  );
}
