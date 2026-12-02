import { useState, type ReactNode } from "react";
import { Tabs } from "@/components/ui";
import type { SettingsSection } from "@/lib/bindings/SettingsSection";
import { Section } from "./fields";
import { Audio } from "./sections/Audio";
import { Hotkeys } from "./sections/Hotkeys";
import { Models } from "./sections/Models";
import { Providers } from "./sections/Providers";
import { Transcription } from "./sections/Transcription";
import { SettingsContext, useSettingsStore, type SaveStatus } from "./store";

/** Sidebar entries, in the order SET-004 lists them. */
const SECTIONS: ReadonlyArray<{ value: SettingsSection; label: string; render: () => ReactNode }> = [
  { value: "providers", label: "Providers", render: () => <Providers /> },
  { value: "models", label: "Models", render: () => <Models /> },
  { value: "transcription", label: "Transcription", render: () => <Transcription /> },
  { value: "audio", label: "Audio devices", render: () => <Audio /> },
  { value: "hotkeys", label: "Hotkeys", render: () => <Hotkeys /> },
  { value: "personal", label: "Personal context", render: () => <Pending title="Personal context" /> },
  { value: "privacy", label: "Sessions and privacy", render: () => <Pending title="Sessions and privacy" /> },
  { value: "appearance", label: "Appearance", render: () => <Pending title="Appearance" /> },
  { value: "advanced", label: "Advanced", render: () => <Pending title="Advanced" /> },
  { value: "about", label: "About", render: () => <Pending title="About" /> },
];

function Pending({ title }: { title: string }) {
  return <Section title={title} description="This section is coming soon." />;
}

/** The section named in the URL hash (`settings/index.html#hotkeys`), so links can open a section. */
function initialSection(): SettingsSection {
  const hash = typeof location === "undefined" ? "" : location.hash.slice(1);
  return SECTIONS.find((s) => s.value === hash)?.value ?? "providers";
}

function StatusLine({ status }: { status: SaveStatus }) {
  if (status.kind === "error") {
    return (
      <p role="alert" className="text-sm text-danger">
        Not saved. {status.error.message}
      </p>
    );
  }
  return (
    <p role="status" aria-live="polite" className="text-sm text-fg-muted">
      {status.kind === "saving" ? "Saving…" : status.kind === "saved" ? "Saved" : ""}
    </p>
  );
}

/** Settings window (SET-004). Every change is saved right away through `settings_set`. */
export function App() {
  const { api, status, loadError } = useSettingsStore();
  const [section, setSection] = useState<SettingsSection>(initialSection);

  const select = (s: SettingsSection) => {
    setSection(s);
    history.replaceState(null, "", `#${s}`);
  };

  return (
    <main className="mx-auto flex max-w-5xl flex-col gap-4 p-6">
      <div className="flex items-baseline justify-between gap-4">
        <h1 className="text-xl font-semibold">Settings</h1>
        <StatusLine status={status} />
      </div>
      {loadError && (
        <p role="alert" className="text-sm text-danger">
          Couldn't load settings. {loadError.message}
        </p>
      )}
      {api ? (
        <SettingsContext.Provider value={api}>
          <Tabs
            label="Settings sections"
            orientation="vertical"
            value={section}
            onChange={select}
            items={SECTIONS.map((s) => ({ value: s.value, label: s.label, content: s.render() }))}
          />
        </SettingsContext.Provider>
      ) : (
        !loadError && <p className="text-sm text-fg-muted">Loading…</p>
      )}
    </main>
  );
}
