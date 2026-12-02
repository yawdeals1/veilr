import { useEffect, useId, useState } from "react";
import { Button, Card, Input, Select, Toggle } from "@/components/ui";
import { asUserError, ipc } from "@/lib/ipc";
import type { ModelInfo } from "@/lib/bindings/ModelInfo";
import type { ProviderInfo } from "@/lib/bindings/ProviderInfo";
import type { Settings } from "@/lib/bindings/Settings";
import type { Tier } from "@/lib/bindings/Tier";
import type { TierConfig } from "@/lib/bindings/TierConfig";
import { ErrorText, Group, NumberField, Row, Section } from "../fields";
import { useSettings } from "../store";

const TIER_LABEL: Record<Tier, string> = { fast: "Fast", smart: "Smart" };
const TIER_HINT: Record<Tier, string> = {
  fast: "Used by What should I say, Smart assist and Ask by default. Pick a quick model.",
  smart: "Used by Coding help and meeting notes. Pick your strongest model.",
};
const GO_TERMS_URL = "https://opencode.ai/docs/go";
const MANUAL = "__manual__";

/** Models section: the Fast and Smart tiers (LLM-006, F-PR-04, OCG-009..011). */
export function Models() {
  const { settings, save } = useSettings();
  const [providers, setProviders] = useState<ProviderInfo[]>([]);
  const [pendingGo, setPendingGo] = useState<{ tier: Tier; providerId: string } | null>(null);

  useEffect(() => {
    ipc.providersList().then(setProviders, () => setProviders([]));
  }, [settings.providers]);

  const isGo = (id: string | null) =>
    providers.some((p) => p.config.id === id && p.config.kind === "opencode_go");

  const setTier = (tier: Tier, patch: Partial<TierConfig>, extra?: (s: Settings) => Settings) =>
    save((s) => {
      const next = { ...s, tiers: { ...s.tiers, [tier]: { ...s.tiers[tier], ...patch } } };
      return extra ? extra(next) : next;
    });

  const applyProvider = (tier: Tier, providerId: string | null, acceptGoNotice = false) =>
    setTier(tier, { provider: providerId, model: "", vision: false }, (s) =>
      acceptGoNotice ? { ...s, opencodeGo: { ...s.opencodeGo, modeNoticeShown: true } } : s,
    );

  const pickProvider = (tier: Tier, providerId: string | null) => {
    // OCG-010 / PRD-6: Go for a tier that meeting modes use needs a one-time opt-in.
    if (providerId && isGo(providerId) && !settings.opencodeGo.modeNoticeShown) {
      setPendingGo({ tier, providerId });
      return;
    }
    void applyProvider(tier, providerId);
  };

  const anyGo = isGo(settings.tiers.fast.provider) || isGo(settings.tiers.smart.provider);

  return (
    <Section
      title="Models"
      description="Veilr uses two tiers: Fast for quick suggestions and Smart for harder work. Each tier is a provider and a model."
    >
      {pendingGo && (
        <GoNotice
          onAccept={() => {
            const p = pendingGo;
            setPendingGo(null);
            void applyProvider(p.tier, p.providerId, true);
          }}
          onCancel={() => setPendingGo(null)}
        />
      )}
      {(["fast", "smart"] as const).map((tier) => (
        <TierEditor
          key={tier}
          tier={tier}
          config={settings.tiers[tier]}
          providers={providers}
          isGo={isGo(settings.tiers[tier].provider)}
          onProvider={(id) => pickProvider(tier, id)}
          onChange={(patch, extra) => void setTier(tier, patch, extra)}
        />
      ))}
      {anyGo && (
        <Group title="OpenCode Go">
          <Row
            label="Fall back when Go hits a limit"
            hint="Retry once on the other tier's provider when Go says you've reached your allowance."
          >
            <Toggle
              label="Fall back when Go hits a limit"
              checked={settings.opencodeGo.fallbackOnLimits}
              onChange={(on) =>
                void save((s) => ({ ...s, opencodeGo: { ...s.opencodeGo, fallbackOnLimits: on } }))
              }
            />
          </Row>
        </Group>
      )}
      <CodingGroup />
    </Section>
  );
}

/** One-time notice before Go is used for meeting modes (OCG-010). */
function GoNotice({ onAccept, onCancel }: { onAccept: () => void; onCancel: () => void }) {
  const titleId = useId();
  return (
    <Card role="alertdialog" aria-labelledby={titleId} className="flex flex-col gap-3 border-warning/60 p-4">
      <h3 id={titleId} className="text-sm font-semibold">
        Using OpenCode Go for meetings
      </h3>
      <p className="text-sm text-fg-muted">
        OpenCode Go is designed for coding-agent traffic. You can use it for What should I say, Smart assist,
        Ask, Recap and meeting notes, but OpenCode's terms apply to that use.{" "}
        <a className="text-accent underline" href={GO_TERMS_URL} target="_blank" rel="noreferrer">
          Read the Go terms
        </a>
        .
      </p>
      <div className="flex justify-end gap-2">
        <Button variant="ghost" onClick={onCancel}>
          Cancel
        </Button>
        <Button variant="primary" onClick={onAccept}>
          I understand, use Go
        </Button>
      </div>
    </Card>
  );
}

function TierEditor({
  tier,
  config,
  providers,
  isGo,
  onProvider,
  onChange,
}: {
  tier: Tier;
  config: TierConfig;
  providers: ProviderInfo[];
  isGo: boolean;
  onProvider: (id: string | null) => void;
  onChange: (patch: Partial<TierConfig>, extra?: (s: Settings) => Settings) => void;
}) {
  const label = TIER_LABEL[tier];
  const providerId = useId();
  const known = providers.some((p) => p.config.id === config.provider);
  const options = [
    { value: "", label: providers.length ? "Not set" : "Add a provider first" },
    ...providers.map((p) => ({ value: p.config.id, label: p.config.name })),
    ...(config.provider && !known ? [{ value: config.provider, label: config.provider }] : []),
  ];

  // For Go, the vision mark is stored per model so the model list shows it too (OCG-009).
  const setVision = (on: boolean) =>
    onChange({ vision: on }, (s) => {
      if (!isGo || !config.model) return s;
      const rest = s.opencodeGo.visionModels.filter((m) => m !== config.model);
      return { ...s, opencodeGo: { ...s.opencodeGo, visionModels: on ? [...rest, config.model] : rest } };
    });

  return (
    <Group title={`${label} tier`}>
      <p className="-mt-2 text-xs text-fg-muted">{TIER_HINT[tier]}</p>
      <Row label="Provider" htmlFor={providerId}>
        <Select
          id={providerId}
          value={config.provider ?? ""}
          onChange={(v) => onProvider(v || null)}
          options={options}
          disabled={!providers.length && !config.provider}
        />
      </Row>
      {config.provider && (
        <ModelPicker
          key={config.provider}
          tierLabel={label}
          providerId={config.provider}
          hideFree={isGo}
          value={config.model}
          onPick={(m) => onChange({ model: m.id, vision: m.vision })}
        />
      )}
      <NumberField
        label="Maximum answer length"
        unit="tokens"
        value={config.maxOutputTokens}
        min={1}
        max={200000}
        onCommit={(n) => onChange({ maxOutputTokens: n })}
      />
      <NumberField
        label="Temperature"
        hint="Lower is more focused, higher is more varied. 0 to 2."
        value={config.temperature}
        min={0}
        max={2}
        step={0.1}
        integer={false}
        onCommit={(n) => onChange({ temperature: n })}
      />
      <Row
        label="Model accepts images"
        hint={
          isGo
            ? "Go doesn't say which models read images. Turn this on only if this model does."
            : "Needed to send screenshots with Coding help."
        }
      >
        <Toggle
          label={`${label} tier model accepts images`}
          checked={config.vision}
          onChange={setVision}
          disabled={!config.model}
        />
      </Row>
    </Group>
  );
}

/** Model list from the provider with refresh, plus manual entry (F-PR-04). */
function ModelPicker({
  tierLabel,
  providerId,
  hideFree,
  value,
  onPick,
}: {
  tierLabel: string;
  providerId: string;
  hideFree: boolean;
  value: string;
  onPick: (m: { id: string; vision: boolean }) => void;
}) {
  const selectId = useId();
  const manualId = useId();
  const [models, setModels] = useState<ModelInfo[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [manual, setManual] = useState(false);
  const [draft, setDraft] = useState("");

  const load = async (refresh: boolean) => {
    setLoading(true);
    setError(null);
    try {
      setModels(await ipc.providerModels(providerId, refresh));
    } catch (e) {
      setModels([]);
      setError(asUserError(e).message);
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    let alive = true;
    ipc.providerModels(providerId, false).then(
      (m) => {
        if (!alive) return;
        setModels(m);
        setLoading(false);
      },
      (e) => {
        if (!alive) return;
        setModels([]);
        setError(asUserError(e).message);
        setLoading(false);
      },
    );
    return () => {
      alive = false;
    };
  }, [providerId]);

  // OCG-011: Go's free models only work inside OpenCode, so they are hidden.
  const list = (models ?? []).filter((m) => !(hideFree && m.free));
  const inList = list.some((m) => m.id === value);
  const options = [
    { value: "", label: loading ? "Loading models…" : "Choose a model" },
    ...list.map((m) => ({ value: m.id, label: m.name && m.name !== m.id ? `${m.name} (${m.id})` : m.id })),
    ...(value && !inList ? [{ value, label: `${value} (entered)` }] : []),
    { value: MANUAL, label: "Enter a model id…" },
  ];

  const commitManual = () => {
    const id = draft.trim();
    if (!id) return;
    setManual(false);
    setDraft("");
    onPick({ id, vision: list.find((m) => m.id === id)?.vision ?? false });
  };

  return (
    <div className="flex flex-col gap-2">
      <Row label="Model" htmlFor={selectId}>
        <Select
          id={selectId}
          aria-label={`${tierLabel} tier model`}
          value={manual ? MANUAL : value}
          onChange={(v) => {
            if (v === MANUAL) return setManual(true);
            setManual(false);
            const m = list.find((x) => x.id === v);
            if (v) onPick({ id: v, vision: m?.vision ?? false });
          }}
          options={options}
        />
        <Button size="sm" variant="ghost" onClick={() => void load(true)} disabled={loading}>
          Refresh
        </Button>
      </Row>
      {error && (
        <ErrorText>Couldn't load the model list. {error} You can type the model id instead.</ErrorText>
      )}
      {(manual || (error && !value)) && (
        <form
          className="flex items-center justify-end gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            commitManual();
          }}
        >
          <label htmlFor={manualId} className="text-sm">
            Model id
          </label>
          <Input
            id={manualId}
            className="w-64"
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            placeholder="for example gpt-4.1-mini"
          />
          <Button type="submit" size="sm" disabled={!draft.trim()}>
            Use model
          </Button>
        </form>
      )}
    </div>
  );
}

/** Coding help options (MOD-005): which tier answers and the preferred language. */
function CodingGroup() {
  const { settings, save } = useSettings();
  const tierId = useId();
  const langId = useId();
  const [lang, setLang] = useState<string | null>(null);
  const commit = () => {
    if (lang === null) return;
    const v = lang.trim();
    setLang(null);
    if (v && v !== settings.coding.language)
      void save((s) => ({ ...s, coding: { ...s.coding, language: v } }));
  };
  return (
    <Group title="Coding help">
      <Row label="Tier for Coding help" htmlFor={tierId}>
        <Select
          id={tierId}
          value={settings.coding.tier}
          onChange={(t) => void save((s) => ({ ...s, coding: { ...s.coding, tier: t } }))}
          options={[
            { value: "smart", label: "Smart" },
            { value: "fast", label: "Fast" },
          ]}
        />
      </Row>
      <Row label="Preferred programming language" htmlFor={langId}>
        <Input
          id={langId}
          className="w-40"
          value={lang ?? settings.coding.language}
          onChange={(e) => setLang(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => {
            if (e.key === "Enter") commit();
          }}
        />
      </Row>
    </Group>
  );
}
