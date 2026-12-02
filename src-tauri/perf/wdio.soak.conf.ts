// A3 exit soak run: `pnpm perf:soak` (30 minutes; VEILR_SOAK_MINUTES to change). Same
// perf build and setup as `pnpm perf`, but the app keeps local whisper. Plays speech
// through the speakers the whole time. See docs/testing/performance.md.
import { config as perf } from "./wdio.perf.conf";

process.env.VEILR_PERF_STT = "local";
const minutes = Number(process.env.VEILR_SOAK_MINUTES ?? "30");

export const config: WebdriverIO.Config = {
  ...perf,
  specs: ["./soak.spec.ts"],
  mochaOpts: { ui: "bdd", timeout: (minutes + 10) * 60_000 },
};
