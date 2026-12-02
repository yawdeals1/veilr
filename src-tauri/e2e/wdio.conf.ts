// End-to-end suite (A5-04, SRS §10.1): WebdriverIO drives the real app through
// tauri-driver and msedgedriver. Track B services are the contract mocks, seeded by
// VEILR_E2E=1 so AI hotkeys stream the mock answer (src-tauri/src/app_state.rs).
//
//   pnpm e2e              build a debug app with the frontend embedded, then run
//   VEILR_E2E_SKIP_BUILD=1 pnpm e2e   reuse the last build
//
// Needs `cargo install tauri-driver --locked`. msedgedriver is fetched to match the
// installed WebView2 (fetch-msedgedriver.ps1). Close any running Veilr first: the app is
// single-instance. The suite presses real global hotkeys, so don't type while it runs.
import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { writeFileSync } from "node:fs";
import { resolve } from "node:path";

const here = import.meta.dirname;
const root = resolve(here, "../..");
const app = resolve(root, "target/debug/veilr.exe");

let driver: ChildProcess | undefined;

/** Runs a command from the repo root; returns its stdout when `capture` is set. */
function run(cmd: string, args: string[], capture = false): string {
  // One command string (args quoted) through the shell, so `pnpm.cmd` resolves on Windows.
  const line = [cmd, ...args.map((a) => (/\s/.test(a) ? `"${a}"` : a))].join(" ");
  const env = { ...process.env };
  // PowerShell 7 (GitHub's `run` shell) exports a PSModulePath that makes Windows
  // PowerShell 5.1 load incompatible modules; let 5.1 use its own default.
  delete env.PSModulePath;
  const r = spawnSync(line, {
    cwd: root,
    env,
    encoding: "utf8",
    shell: true,
    stdio: ["ignore", capture ? "pipe" : "inherit", "inherit"],
  });
  if (r.status !== 0) throw new Error(`${cmd} ${args.join(" ")} failed with ${r.status}`);
  return r.stdout ?? "";
}

function msedgedriver(): string {
  const out = run(
    "powershell",
    [
      "-NoProfile",
      "-ExecutionPolicy",
      "Bypass",
      "-File",
      resolve(here, "fetch-msedgedriver.ps1"),
      "-OutDir",
      resolve(root, "target/e2e"),
    ],
    true,
  );
  const lines = out.trim().split(/\r?\n/);
  const exe = lines[lines.length - 1].trim();
  // tauri-driver can't pass extra flags to the native driver, so wrap it to get a
  // verbose log (target/e2e/msedgedriver.log) for diagnosing session failures.
  const dir = resolve(root, "target/e2e");
  const wrapper = resolve(dir, "msedgedriver-verbose.cmd");
  writeFileSync(wrapper, `@"${exe}" --verbose --log-path="${resolve(dir, "msedgedriver.log")}" %*\r\n`);
  return wrapper;
}

export const config: WebdriverIO.Config = {
  runner: "local",
  hostname: "127.0.0.1",
  port: 4444,
  specs: ["./specs/**/*.e2e.ts"],
  maxInstances: 1,
  capabilities: [
    {
      // @ts-expect-error tauri-driver's own capability.
      "tauri:options": { application: app },
    },
  ],
  logLevel: "warn",
  waitforTimeout: 15_000,
  reporters: ["spec"],
  framework: "mocha",
  mochaOpts: { ui: "bdd", timeout: 90_000 },

  onPrepare() {
    if (process.env.VEILR_E2E_SKIP_BUILD !== "1") {
      // Debug build so VEILR_E2E is honoured; no bundle, frontend embedded.
      try {
        run("pnpm", ["tauri", "build", "--debug", "--no-bundle"]);
      } catch (e) {
        // wdio logs hook errors and carries on, which would test a stale binary.
        console.error(e);
        process.exit(1);
      }
    }
  },

  beforeSession() {
    driver = spawn("tauri-driver", ["--native-driver", msedgedriver()], {
      stdio: ["ignore", "inherit", "inherit"],
      env: { ...process.env, VEILR_E2E: "1" },
    });
  },

  afterSession() {
    driver?.kill();
  },
};
