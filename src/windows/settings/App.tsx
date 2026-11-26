import { useEffect, useState } from "react";
import { Card, Tabs } from "@/components/ui";
import { asUserError, ipc } from "@/lib/ipc";
import type { Settings } from "@/lib/bindings/Settings";

type Section = "hotkeys" | "about";

/** Phase 0 placeholder settings window. The real sections arrive in B6. */
export function App() {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [section, setSection] = useState<Section>("hotkeys");

  useEffect(() => {
    ipc.settingsGet().then(setSettings, (e) => setError(asUserError(e).message));
  }, []);

  return (
    <main className="mx-auto max-w-3xl p-6">
      <h1 className="mb-4 text-xl font-semibold">Settings</h1>
      {error && <p role="alert">{error}</p>}
      <Tabs
        label="Settings sections"
        orientation="vertical"
        value={section}
        onChange={setSection}
        items={[
          {
            value: "hotkeys",
            label: "Hotkeys",
            content: (
              <Card className="p-4">
                <dl className="grid grid-cols-2 gap-y-1 text-sm">
                  {settings &&
                    Object.entries(settings.hotkeys).map(([k, v]) => (
                      <div key={k} className="contents">
                        <dt className="text-fg-muted">{k}</dt>
                        <dd className="font-mono">{v}</dd>
                      </div>
                    ))}
                </dl>
              </Card>
            ),
          },
          {
            value: "about",
            label: "About",
            content: <Card className="p-4 text-sm">Veilr is free, MIT-licensed software.</Card>,
          },
        ]}
      />
    </main>
  );
}
