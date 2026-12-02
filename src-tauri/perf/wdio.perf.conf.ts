// Performance harness (A5-05, SRS §7.1 and §10.1): runs the real app on this machine and
// writes a table of PER-001, 002, 006, 007, 008 and 009 to target/perf/report.md.
//
//   pnpm perf                          release build with the `perf` feature, then run
//   VEILR_E2E_SKIP_BUILD=1 pnpm perf   reuse the last perf build
//
// Same needs as the E2E suite (src-tauri/e2e/wdio.conf.ts): tauri-driver installed, no
// other Veilr running, hands off the keyboard while it runs. Also: a microphone (PER-007
// listens for real) and the panel on a 1920x1080 display (PER-008). See
// docs/testing/performance.md.
import { spawnSync } from "node:child_process";
import { mkdirSync, rmSync } from "node:fs";
import { resolve } from "node:path";
import { config as e2e } from "../e2e/wdio.conf";

const here = import.meta.dirname;
const root = resolve(here, "../..");
const out = resolve(root, "target/perf");

// Inherited by tauri-driver and so by the app (src-tauri/src/perf.rs).
process.env.VEILR_PERF = "1";
process.env.VEILR_PERF_OUT = resolve(out, "marks.jsonl");
process.env.VEILR_PERF_DIR = out;

export const config: WebdriverIO.Config = {
  ...e2e,
  specs: ["./perf.spec.ts"],
  capabilities: [
    {
      // @ts-expect-error tauri-driver's own capability.
      "tauri:options": { application: resolve(root, "target/release/veilr.exe") },
    },
  ],
  mochaOpts: { ui: "bdd", timeout: 300_000 },

  onPrepare() {
    mkdirSync(out, { recursive: true });
    rmSync(process.env.VEILR_PERF_OUT!, { force: true });
    if (process.env.VEILR_E2E_SKIP_BUILD === "1") return;
    // Release profile so the numbers mean something; the feature adds the marks only.
    const r = spawnSync("pnpm tauri build --no-bundle --features perf", {
      cwd: root,
      shell: true,
      stdio: "inherit",
    });
    if (r.status !== 0) {
      console.error(`perf build failed with ${r.status}`);
      process.exit(1);
    }
  },
};
