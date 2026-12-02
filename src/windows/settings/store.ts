import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { asUserError, ipc } from "@/lib/ipc";
import type { Settings } from "@/lib/bindings/Settings";
import type { UserError } from "@/lib/bindings/UserError";

/** What a settings section gets from {@link useSettings}. */
export interface SettingsApi {
  /** The settings as last saved (or as being saved, optimistically). */
  settings: Settings;
  /**
   * Applies `update` to the latest settings and saves the result through `settings_set`.
   * Saves run one after another. On failure the settings go back to the last saved copy
   * and the error is returned (and shown in the window's status line).
   */
  save: (update: (s: Settings) => Settings) => Promise<UserError | null>;
  /** Reads the settings again, for changes made by other commands (for example `provider_save`). */
  reload: () => Promise<void>;
}

/** Context the Settings window provides to its sections. */
export const SettingsContext = createContext<SettingsApi | null>(null);

/** Status of the most recent save, for the window's status line. */
export type SaveStatus =
  { kind: "idle" } | { kind: "saving" } | { kind: "saved" } | { kind: "error"; error: UserError };

/** Loads settings and provides {@link SettingsApi} to the sections. */
export function useSettingsStore(): {
  api: SettingsApi | null;
  status: SaveStatus;
  loadError: UserError | null;
} {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [status, setStatus] = useState<SaveStatus>({ kind: "idle" });
  const [loadError, setLoadError] = useState<UserError | null>(null);
  // `confirmed` is the last copy the backend accepted; `latest` includes queued changes.
  const confirmed = useRef<Settings | null>(null);
  const latest = useRef<Settings | null>(null);
  const queue = useRef<Promise<unknown>>(Promise.resolve());

  const reload = useCallback(async () => {
    try {
      const s = await ipc.settingsGet();
      confirmed.current = s;
      latest.current = s;
      setSettings(s);
    } catch (e) {
      setLoadError(asUserError(e));
    }
  }, []);

  useEffect(() => {
    ipc.settingsGet().then(
      (s) => {
        confirmed.current = s;
        latest.current = s;
        setSettings(s);
      },
      (e) => setLoadError(asUserError(e)),
    );
  }, []);

  const save = useCallback((update: (s: Settings) => Settings): Promise<UserError | null> => {
    const run = async (): Promise<UserError | null> => {
      const base = latest.current;
      if (!base) return null;
      const next = update(structuredClone(base));
      latest.current = next;
      setSettings(next);
      setStatus({ kind: "saving" });
      try {
        const saved = await ipc.settingsSet(next);
        confirmed.current = saved;
        latest.current = saved;
        setSettings(saved);
        setStatus({ kind: "saved" });
        return null;
      } catch (e) {
        const error = asUserError(e);
        latest.current = confirmed.current;
        setSettings(confirmed.current);
        setStatus({ kind: "error", error });
        return error;
      }
    };
    const p = queue.current.then(run, run);
    queue.current = p;
    return p;
  }, []);

  const api = useMemo(() => (settings ? { settings, save, reload } : null), [settings, save, reload]);
  return { api, status, loadError };
}

/** The settings and a `save` function. Only valid inside the Settings window. */
export function useSettings(): SettingsApi {
  const api = useContext(SettingsContext);
  if (!api) throw new Error("useSettings must be used inside SettingsContext");
  return api;
}
