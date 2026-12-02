import { spawnSync } from "node:child_process";
import { $, browser } from "@wdio/globals";

/**
 * Presses a global hotkey the way a user does: synthetic OS key input, which
 * `RegisterHotKey` sees whatever window has focus. `keys` is SendKeys syntax
 * (`^` Ctrl, `+` Shift, `%` Alt), for example `^{ENTER}` or `^+t`.
 */
export function pressHotkey(keys: string): void {
  const script = `Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.SendKeys]::SendWait('${keys}')`;
  const r = spawnSync("powershell", ["-NoProfile", "-Command", script], { stdio: "inherit" });
  if (r.status !== 0) throw new Error(`SendKeys ${keys} failed`);
}

/** Calls a Tauri command from the page, as the test (windows themselves use src/lib/ipc.ts). */
export async function invoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  const result = (await browser.execute(
    (c: string, a: Record<string, unknown>) => {
      const w = window as unknown as {
        __TAURI_INTERNALS__: { invoke: (c: string, a: unknown) => Promise<unknown> };
      };
      return w.__TAURI_INTERNALS__.invoke(c, a).then(
        (ok) => ({ ok }),
        (err) => ({ err }),
      );
    },
    cmd,
    args,
  )) as { ok?: T; err?: unknown };
  if ("err" in result) throw new Error(`${cmd} failed: ${JSON.stringify(result.err)}`);
  return result.ok as T;
}

/** Waits until the panel has rendered (the Response region exists). */
export async function waitForPanel(): Promise<void> {
  await $('[aria-label="Response"]').waitForExist({ timeout: 30_000 });
}

/** The newest finished exchange in the Response region. */
export function lastDoneAnswer() {
  return $('[aria-label="Response"] article[data-state="done"]:last-of-type');
}
