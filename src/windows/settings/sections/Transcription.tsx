import { useEffect, useId, useState } from "react";
import { Badge, Button, Input, Select, Toggle } from "@/components/ui";
import { asUserError, events, ipc } from "@/lib/ipc";
import type { DownloadProgress } from "@/lib/bindings/DownloadProgress";
import type { ProviderInfo } from "@/lib/bindings/ProviderInfo";
import type { SttEngineId } from "@/lib/bindings/SttEngineId";
import type { SttModelInfo } from "@/lib/bindings/SttModelInfo";
import type { SttSettings } from "@/lib/bindings/SttSettings";
import { ErrorText, Group, Meter, Row, Section } from "../fields";
import { useSettings } from "../store";
import { WordCorrections } from "./WordCorrections";

/**
 * Engines (F-AU-04..06). `keyId` is the Credential Manager account the engine reads its key
 * from (`veilr_stt_cloud::key_id`); OpenAI, Groq and Gemini share the LLM provider's key.
 */
const ENGINES: ReadonlyArray<{
  value: SttEngineId;
  label: string;
  keyId: string | null;
  defaultModel: string | null;
}> = [
  { value: "whisper_local", label: "On this computer (Whisper)", keyId: null, defaultModel: null },
  { value: "deepgram", label: "Deepgram (cloud, streaming)", keyId: "deepgram", defaultModel: "nova-3" },
  { value: "openai", label: "OpenAI (cloud)", keyId: "openai", defaultModel: "gpt-transcribe" },
  {
    value: "groq",
    label: "Groq (cloud)",
    keyId: "openai_compat:groq",
    defaultModel: "whisper-large-v3-turbo",
  },
  { value: "gemini", label: "Google Gemini (cloud)", keyId: "gemini", defaultModel: "gemini-2.5-flash" },
];

/** Languages offered in the picker (STT-010). A code saved from elsewhere is kept and listed as-is. */
const LANGUAGES = [
  { value: "en", label: "English" },
  { value: "auto", label: "Detect automatically" },
  { value: "de", label: "German" },
  { value: "es", label: "Spanish" },
  { value: "fr", label: "French" },
  { value: "it", label: "Italian" },
  { value: "ja", label: "Japanese" },
  { value: "ko", label: "Korean" },
  { value: "nl", label: "Dutch" },
  { value: "pl", label: "Polish" },
  { value: "pt", label: "Portuguese" },
  { value: "ru", label: "Russian" },
  { value: "tr", label: "Turkish" },
  { value: "uk", label: "Ukrainian" },
  { value: "zh", label: "Chinese" },
  { value: "hi", label: "Hindi" },
];

/** A fresh copy of the model list, so a changed `downloaded` flag always re-renders. */
async function listModels(): Promise<SttModelInfo[]> {
  return (await ipc.sttModelsList()).map((m) => ({ ...m }));
}

function size(bytes: number): string {
  return bytes >= 1e9 ? `${(bytes / 1e9).toFixed(1)} GB` : `${Math.round(bytes / 1e6)} MB`;
}

/**
 * Transcription section: engine, word corrections, whisper models, language and pause length
 * (F-AU-04..06, F-AU-09, F-AU-10).
 */
export function Transcription() {
  const { settings, save } = useSettings();
  const stt = settings.stt;
  const engineId = useId();
  const langId = useId();
  const cloudModelId = useId();
  const engine = ENGINES.find((e) => e.value === stt.engine) ?? ENGINES[0];
  const setStt = (patch: Partial<SttSettings>) => save((s) => ({ ...s, stt: { ...s.stt, ...patch } }));
  const [cloudModel, setCloudModel] = useState<string | null>(null);

  const commitCloudModel = () => {
    if (cloudModel === null) return;
    const v = cloudModel.trim() || null;
    setCloudModel(null);
    if (v !== stt.cloudModel) void setStt({ cloudModel: v });
  };

  const languages = LANGUAGES.some((l) => l.value === stt.language)
    ? LANGUAGES
    : [...LANGUAGES, { value: stt.language, label: stt.language }];

  return (
    <Section
      title="Transcription"
      description="Transcribe on this computer for privacy and no cost, or use a cloud service for speed and accuracy."
    >
      <Group>
        <Row label="Engine" htmlFor={engineId}>
          <Select
            id={engineId}
            value={stt.engine}
            onChange={(v) => void setStt({ engine: v, cloudModel: null })}
            options={ENGINES.map((e) => ({ value: e.value, label: e.label }))}
          />
        </Row>
        {engine?.keyId && <CloudKey engine={engine.label} keyId={engine.keyId} />}
        {engine?.defaultModel && (
          <Row label="Model" hint={`Leave empty to use ${engine.defaultModel}.`} htmlFor={cloudModelId}>
            <Input
              id={cloudModelId}
              className="w-56"
              placeholder={engine.defaultModel}
              value={cloudModel ?? stt.cloudModel ?? ""}
              onChange={(e) => setCloudModel(e.target.value)}
              onBlur={commitCloudModel}
              onKeyDown={(e) => {
                if (e.key === "Enter") commitCloudModel();
              }}
            />
          </Row>
        )}
        <Row label="Language" htmlFor={langId}>
          <Select
            id={langId}
            value={stt.language}
            onChange={(v) => void setStt({ language: v })}
            options={languages}
          />
        </Row>
      </Group>

      <WordCorrections />

      <LocalModels />

      <Group title="Detecting speech">
        <Row
          label="Skip silence"
          hint="Voice activity detection skips silence, which saves CPU and cloud costs."
        >
          <Toggle
            label="Skip silence"
            checked={stt.vadEnabled}
            onChange={(on) => void setStt({ vadEnabled: on })}
          />
        </Row>
        <PauseSlider value={stt.vadSilenceMs} onCommit={(ms) => void setStt({ vadSilenceMs: ms })} />
      </Group>
    </Section>
  );
}

/** Key status for a cloud engine. Deepgram has its own key; the others reuse a provider's key. */
function CloudKey({ engine, keyId }: { engine: string; keyId: string }) {
  const [providers, setProviders] = useState<ProviderInfo[] | null>(null);
  const [key, setKey] = useState("");
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const inputId = useId();

  useEffect(() => {
    ipc.providersList().then(setProviders, () => setProviders([]));
  }, []);

  if (keyId !== "deepgram") {
    const p = providers?.find((x) => x.config.id === keyId);
    if (!providers) return null;
    return p?.hasKey ? (
      <p className="text-xs text-fg-muted">Uses the {p.config.name} key from Providers.</p>
    ) : (
      <ErrorText>{engine} needs an API key. Add this provider and its key under Providers first.</ErrorText>
    );
  }

  const submit = async () => {
    const value = key.trim();
    if (!value) return;
    setKey("");
    setError(null);
    try {
      await ipc.secretSet(keyId, value);
      setSaved(true);
    } catch (e) {
      setError(asUserError(e).message);
    }
  };

  return (
    <form
      className="flex flex-wrap items-center justify-end gap-2"
      onSubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
    >
      <label htmlFor={inputId} className="mr-auto text-sm">
        Deepgram API key
      </label>
      {saved && <Badge tone="success">Key saved</Badge>}
      <Input
        id={inputId}
        type="password"
        autoComplete="off"
        spellCheck={false}
        className="w-64"
        value={key}
        onChange={(e) => setKey(e.target.value)}
        placeholder={saved ? "Paste a new key to replace it" : "Paste your key"}
      />
      <Button type="submit" size="sm" variant="primary" disabled={!key.trim()}>
        Save key
      </Button>
      {error && <ErrorText>{error}</ErrorText>}
    </form>
  );
}

/** Pause before a sentence ends, 300 to 2000 ms (VAD-002). Saves when the slider is released. */
function PauseSlider({ value, onCommit }: { value: number; onCommit: (ms: number) => void }) {
  const id = useId();
  const [draft, setDraft] = useState<number | null>(null);
  const commit = () => {
    if (draft !== null && draft !== value) onCommit(draft);
    setDraft(null);
  };
  const shown = draft ?? value;
  return (
    <Row
      label="Pause before a sentence ends"
      hint="Shorter feels faster; longer avoids cutting people off mid-sentence."
      htmlFor={id}
    >
      <input
        id={id}
        type="range"
        min={300}
        max={2000}
        step={50}
        value={shown}
        onChange={(e) => setDraft(Number(e.target.value))}
        onPointerUp={commit}
        onKeyUp={commit}
        onBlur={commit}
        className="w-48 accent-accent"
      />
      <span className="w-16 text-right text-xs tabular-nums text-fg-muted">{shown} ms</span>
    </Row>
  );
}

/** Whisper models: download with progress, delete, choose, license links (F-AU-10, LIC-003). */
function LocalModels() {
  const { settings, save } = useSettings();
  const [models, setModels] = useState<SttModelInfo[] | null>(null);
  const [progress, setProgress] = useState<Record<string, DownloadProgress>>({});
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    const load = () =>
      listModels().then(
        (m) => alive && setModels(m),
        (e) => alive && setError(asUserError(e).message),
      );
    void load();
    const off = events.onModelDownload((p) => {
      if (!alive) return;
      setProgress((prev) => ({ ...prev, [p.modelId]: p }));
      if (p.status === "done") void load();
      if (p.status === "failed") setError("The download failed. Check your connection and try again.");
    });
    return () => {
      alive = false;
      void off.then((f) => f());
    };
  }, []);

  const reload = async () => setModels(await listModels());

  const act = async (f: () => Promise<unknown>) => {
    setError(null);
    try {
      await f();
    } catch (e) {
      setError(asUserError(e).message);
    }
  };

  const current = settings.stt.localModel;
  const english = settings.stt.language === "en";

  return (
    <Group title="Whisper models">
      <p className="-mt-2 text-xs text-fg-muted">
        Models are downloaded when you need them and stay on this computer. Bigger models are more accurate
        but slower.
      </p>
      {error && <ErrorText>{error}</ErrorText>}
      {!models && !error && <p className="text-xs text-fg-muted">Loading models…</p>}
      <ul className="flex flex-col divide-y divide-border">
        {models?.map((m) => {
          const p = progress[m.id];
          const downloading = p && (p.status === "downloading" || p.status === "verifying");
          const inUse = m.id === current;
          return (
            <li key={m.id} className="flex flex-col gap-2 py-2" aria-label={m.name}>
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="min-w-0">
                  <span className="text-sm">{m.name}</span>{" "}
                  <span className="text-xs text-fg-muted">
                    {size(m.sizeBytes)} · {m.multilingual ? "many languages" : "English only"} ·{" "}
                    <a className="text-accent underline" href={m.licenseUrl} target="_blank" rel="noreferrer">
                      License
                    </a>
                  </span>
                </div>
                <div className="flex items-center gap-2">
                  {inUse && <Badge tone="accent">In use</Badge>}
                  {m.downloaded ? (
                    <>
                      {!inUse && (
                        <Button
                          size="sm"
                          onClick={() => void save((s) => ({ ...s, stt: { ...s.stt, localModel: m.id } }))}
                        >
                          Use
                        </Button>
                      )}
                      <Button
                        size="sm"
                        variant="ghost"
                        aria-label={`Delete ${m.name}`}
                        onClick={() => void act(async () => (await ipc.sttModelDelete(m.id), reload()))}
                      >
                        Delete
                      </Button>
                    </>
                  ) : (
                    <Button
                      size="sm"
                      variant="primary"
                      aria-label={`Download ${m.name}`}
                      disabled={downloading}
                      onClick={() => void act(() => ipc.sttModelDownload(m.id))}
                    >
                      {downloading ? "Downloading…" : "Download"}
                    </Button>
                  )}
                </div>
              </div>
              {downloading && p && (
                <div className="flex items-center gap-2">
                  <Meter
                    label={`Downloading ${m.name}`}
                    value={p.bytesTotal ? p.bytesDone / p.bytesTotal : 0}
                  />
                  <span className="w-24 text-right text-xs tabular-nums text-fg-muted">
                    {p.status === "verifying"
                      ? "Checking…"
                      : `${Math.round((p.bytesDone / Math.max(1, p.bytesTotal)) * 100)}%`}
                  </span>
                </div>
              )}
              {inUse && !m.downloaded && (
                <p className="text-xs text-warning">
                  This model isn't downloaded yet. Download it to transcribe locally.
                </p>
              )}
              {inUse && !m.multilingual && !english && (
                <p className="text-xs text-warning">
                  This model only understands English. Pick a multilingual model for other languages.
                </p>
              )}
            </li>
          );
        })}
      </ul>
    </Group>
  );
}
