import { useId, useState } from "react";
import { Select, Toggle } from "@/components/ui";
import type { OverlaySettings } from "@/lib/bindings/OverlaySettings";
import { Group, NumberField, Row, Section } from "../fields";
import { useSettings } from "../store";

/** Appearance section: panel opacity, layout, font size, theme, capture and startup (OVL-003, OVL-009, USA-003). */
export function Appearance() {
  const { settings, save } = useSettings();
  const o = settings.overlay;
  const layoutId = useId();
  const themeId = useId();
  const setOverlay = (patch: Partial<OverlaySettings>) =>
    void save((s) => ({ ...s, overlay: { ...s.overlay, ...patch } }));

  return (
    <Section title="Appearance" description="How the panel looks. Changes show on the panel right away.">
      <Group title="Panel">
        <OpacitySlider value={o.opacity} onCommit={(v) => setOverlay({ opacity: v })} />
        <Row label="Layout" htmlFor={layoutId}>
          <Select
            id={layoutId}
            value={o.layout}
            onChange={(v) => setOverlay({ layout: v })}
            options={[
              { value: "expanded", label: "Expanded" },
              { value: "compact", label: "Compact" },
            ]}
          />
        </Row>
        <NumberField
          label="Text size"
          unit="px"
          value={o.fontSizePx}
          min={12}
          max={20}
          onCommit={(n) => setOverlay({ fontSizePx: n })}
        />
        <Row label="Theme" htmlFor={themeId}>
          <Select
            id={themeId}
            value={o.theme}
            onChange={(v) => setOverlay({ theme: v })}
            options={[
              { value: "dark", label: "Dark" },
              { value: "light", label: "Light" },
              { value: "system", label: "Match Windows" },
            ]}
          />
        </Row>
      </Group>
      <Group title="Windows">
        <Row
          label="Hide Settings and Library from screen sharing"
          hint="The panel is always hidden from capture. This is best-effort: some capture tools may still show Veilr windows."
        >
          <Toggle
            label="Hide Settings and Library from screen sharing"
            checked={o.excludeSettingsFromCapture}
            onChange={(on) => setOverlay({ excludeSettingsFromCapture: on })}
          />
        </Row>
        <Row label="Start Veilr when Windows starts">
          <Toggle
            label="Start Veilr when Windows starts"
            checked={settings.launchAtStartup}
            onChange={(on) => void save((s) => ({ ...s, launchAtStartup: on }))}
          />
        </Row>
      </Group>
    </Section>
  );
}

/** Opacity from 40% to 100% (OVL-009). Saves when the slider is released. */
function OpacitySlider({ value, onCommit }: { value: number; onCommit: (v: number) => void }) {
  const id = useId();
  const [draft, setDraft] = useState<number | null>(null);
  const pct = draft ?? Math.round(value * 100);
  const commit = () => {
    if (draft !== null && draft / 100 !== value) onCommit(draft / 100);
    setDraft(null);
  };
  return (
    <Row label="Opacity" htmlFor={id}>
      <input
        id={id}
        type="range"
        min={40}
        max={100}
        step={5}
        value={pct}
        onChange={(e) => setDraft(Number(e.target.value))}
        onPointerUp={commit}
        onKeyUp={commit}
        onBlur={commit}
        className="w-48 accent-accent"
      />
      <span className="w-12 text-right text-xs tabular-nums text-fg-muted">{pct}%</span>
    </Row>
  );
}
