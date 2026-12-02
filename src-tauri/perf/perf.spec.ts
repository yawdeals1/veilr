// A5-05: measures the PER targets in one run of the real app and writes the table to
// target/perf/report.md. Marks from the Core (src-tauri/src/perf.rs) arrive in
// target/perf/marks.jsonl; process memory and CPU come from WMI; paint timings come from
// observers this spec injects into the overlay page (the UI itself has no perf code).
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { cpus, totalmem } from "node:os";
import { resolve } from "node:path";
import { $, $$, browser } from "@wdio/globals";
import { invoke, pressHotkey, waitForPanel } from "../e2e/helpers";

const RESPONSE = '[aria-label="Response"]';
const DONE = `${RESPONSE} article[data-state="done"]`;
const out = process.env.VEILR_PERF_DIR ?? "target/perf";
const marksFile = process.env.VEILR_PERF_OUT ?? resolve(out, "marks.jsonl");

/** Samples per repeated measurement. */
const SAMPLES = 10;
/** Seconds of listening for the CPU average (PER-007). */
const LISTEN_SECONDS = 30;

interface Mark {
  metric: string;
  ms: number;
  pid: number;
  action?: string;
  epochMs?: number;
  count?: number;
  bytes?: number;
}

interface Row {
  id: string;
  what: string;
  target: string;
  measured: string;
  pass: boolean | null;
  notes: string;
}

const rows: Row[] = [];
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

function marks(): Mark[] {
  if (!existsSync(marksFile)) return [];
  return readFileSync(marksFile, "utf8")
    .split(/\r?\n/)
    .filter((l) => l.trim())
    .map((l) => JSON.parse(l) as Mark);
}

function pct(xs: number[], p: number): number {
  const s = [...xs].sort((a, b) => a - b);
  return s[Math.min(s.length - 1, Math.max(0, Math.ceil((p / 100) * s.length) - 1))] ?? NaN;
}

const fmt = (n: number, unit = "ms") => `${n.toFixed(n < 10 ? 1 : 0)} ${unit}`;

interface Usage {
  /** Private working set of the app and its WebView2 processes, bytes. */
  privateWs: number;
  /** CPU time used so far by the same processes, in 100 ns units. */
  cpu: number;
  processes: number;
}

/** Memory and CPU time of `pid` and every process under it (the WebView2 ones). */
function usage(pid: number): Usage {
  const script = `
$all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, CreationDate, KernelModeTime, UserModeTime
$born = @{}; foreach ($p in $all) { $born[[int]$p.ProcessId] = $p.CreationDate }
$ids = @{ ${pid} = $true }
do {
  $added = $false
  foreach ($p in $all) {
    $parent = [int]$p.ParentProcessId
    # A child is younger than its parent; this skips processes whose parent id was reused.
    if ($ids.ContainsKey($parent) -and -not $ids.ContainsKey([int]$p.ProcessId) -and $p.CreationDate -ge $born[$parent]) {
      $ids[[int]$p.ProcessId] = $true; $added = $true
    }
  }
} while ($added)
$cpu = ($all | Where-Object { $ids.ContainsKey([int]$_.ProcessId) } | ForEach-Object { [double]$_.KernelModeTime + [double]$_.UserModeTime } | Measure-Object -Sum).Sum
$ws = (Get-CimInstance Win32_PerfFormattedData_PerfProc_Process | Where-Object { $ids.ContainsKey([int]$_.IDProcess) } | Measure-Object -Property WorkingSetPrivate -Sum).Sum
@{ privateWs = [double]$ws; cpu = [double]$cpu; processes = $ids.Count } | ConvertTo-Json -Compress`;
  const env = { ...process.env };
  delete env.PSModulePath;
  const r = spawnSync("powershell", ["-NoProfile", "-Command", script], { encoding: "utf8", env });
  if (r.status !== 0) throw new Error(`process usage query failed: ${r.stderr}`);
  return JSON.parse(r.stdout) as Usage;
}

function machine(): string {
  const env = { ...process.env };
  delete env.PSModulePath;
  const r = spawnSync(
    "powershell",
    ["-NoProfile", "-Command", '$o = Get-CimInstance Win32_OperatingSystem; "$($o.Caption) $($o.Version)"'],
    { encoding: "utf8", env },
  );
  const os = r.stdout.trim();
  const cpu = cpus()[0]?.model.trim() ?? "unknown CPU";
  return `${cpu}, ${cpus().length} logical cores, ${(totalmem() / 2 ** 30).toFixed(0)} GB RAM, ${os}`;
}

/** Waits until no answer is streaming. */
async function idle(): Promise<void> {
  await browser.waitUntil(async () => (await $(RESPONSE).getAttribute("aria-busy")) !== "true", {
    timeout: 60_000,
    timeoutMsg: "an answer kept streaming",
  });
}

/** Stops any running answer and waits for the panel to settle. */
async function cancelAndSettle(): Promise<void> {
  pressHotkey("^+x");
  await idle();
  await sleep(300);
}

describe("performance (A5-05)", () => {
  let pid = 0;

  before(async () => {
    await waitForPanel();
    // Wait for the cold-start mark; it names the app's pid for the process queries.
    await browser.waitUntil(() => marks().some((m) => m.metric === "PER-001"), {
      timeout: 30_000,
      timeoutMsg: "no PER-001 mark: is this a `perf` build started with VEILR_PERF=1?",
    });
  });

  it("PER-001 cold start to overlay ready", () => {
    const m = marks().find((x) => x.metric === "PER-001")!;
    pid = m.pid;
    rows.push({
      id: "PER-001",
      what: "Cold start to overlay ready",
      target: "≤ 2000 ms",
      measured: fmt(m.ms),
      pass: m.ms <= 2000,
      notes: "1 sample per run: process created → overlay mounted, under WebDriver",
    });
  });

  it("PER-006 idle memory", async () => {
    // Let start-up work (shiki, fonts) settle first.
    await sleep(10_000);
    const u = usage(pid);
    const mb = u.privateWs / 2 ** 20;
    rows.push({
      id: "PER-006",
      what: "Idle memory, overlay shown, cloud STT",
      target: "≤ 200 MB",
      measured: fmt(mb, "MB"),
      pass: mb <= 200,
      notes: `private working set across ${u.processes} processes (Core + WebView2)`,
    });
  });

  it("PER-002 hotkey to visible panel reaction", async () => {
    await browser.execute((sel: string) => {
      const w = window as unknown as { __perf: { armed: boolean; seen: number[] } };
      w.__perf = { armed: false, seen: [] };
      const target = document.querySelector(sel);
      if (!target) throw new Error("no Response region");
      new MutationObserver(() => {
        if (!w.__perf.armed) return;
        w.__perf.armed = false;
        // The DOM changed; the second frame callback runs after that change was painted.
        requestAnimationFrame(() => requestAnimationFrame(() => w.__perf.seen.push(Date.now())));
      }).observe(target, { subtree: true, childList: true, attributes: true, characterData: true });
    }, RESPONSE);

    for (let i = 0; i < SAMPLES; i++) {
      await cancelAndSettle();
      await browser.execute(() => {
        (window as unknown as { __perf: { armed: boolean } }).__perf.armed = true;
      });
      pressHotkey("^{ENTER}");
      await browser.waitUntil(
        async () =>
          (await browser.execute(
            () => (window as unknown as { __perf: { seen: number[] } }).__perf.seen.length,
          )) > i,
        { timeout: 10_000, timeoutMsg: "the panel never reacted to the Say hotkey" },
      );
    }
    await cancelAndSettle();

    const seen = await browser.execute(
      () => (window as unknown as { __perf: { seen: number[] } }).__perf.seen,
    );
    const says = marks().filter((m) => m.metric === "hotkey" && m.action === "Say");
    const lat = seen.map((t) => {
      const press = says.filter((s) => (s.epochMs ?? 0) <= t).pop();
      return press ? t - (press.epochMs ?? 0) : NaN;
    });
    const ok = lat.filter((x) => Number.isFinite(x));
    rows.push({
      id: "PER-002",
      what: "Hotkey to visible panel reaction",
      target: "≤ 100 ms",
      measured: `p50 ${fmt(pct(ok, 50))}, p95 ${fmt(pct(ok, 95))}, max ${fmt(Math.max(...ok))}`,
      pass: ok.length > 0 && pct(ok, 95) <= 100,
      notes: `${ok.length} Say presses; Core receipt → second animation frame after the DOM changed`,
    });
  });

  it("PER-009 streamed tokens render at 60 fps", async () => {
    await cancelAndSettle();
    const before = (await $$(DONE).length) as number;
    await browser.execute(() => {
      const w = window as unknown as { __frames: number[]; __stop: boolean };
      w.__frames = [];
      w.__stop = false;
      const loop = (t: number) => {
        if (w.__stop) return;
        w.__frames.push(t);
        requestAnimationFrame(loop);
      };
      requestAnimationFrame(loop);
    });
    pressHotkey("^{ENTER}");
    await browser.waitUntil(async () => ((await $$(DONE).length) as number) > before, {
      timeout: 120_000,
      timeoutMsg: "the long answer never finished",
    });
    const frames = await browser.execute(() => {
      const w = window as unknown as { __frames: number[]; __stop: boolean };
      w.__stop = true;
      return w.__frames;
    });
    const chars = (await $(`${DONE}:last-of-type`).getText()).length;
    const gaps = frames.slice(1).map((t, i) => t - frames[i]!);
    const typical = pct(gaps, 50);
    // A frame was dropped when a gap is over 1.5 refresh intervals (works at 60 or 120 Hz).
    const dropped = gaps.filter((g) => g > typical * 1.5).length;
    const secs = (frames[frames.length - 1]! - frames[0]!) / 1000;
    const fps = gaps.length / secs;
    rows.push({
      id: "PER-009",
      what: "Streaming render, 2000-token answer",
      target: "60 fps, no dropped frames",
      measured: `${fps.toFixed(1)} fps, ${dropped} dropped of ${gaps.length}, worst gap ${fmt(Math.max(...gaps))}`,
      pass: fps >= 59 && dropped === 0,
      notes: `refresh interval ${fmt(typical)}; ${chars} characters rendered`,
    });
  });

  it("PER-008 screenshot capture and encode", async () => {
    const screen = await browser.execute(() => ({
      w: Math.round(window.screen.width * window.devicePixelRatio),
      h: Math.round(window.screen.height * window.devicePixelRatio),
    }));
    const before = marks().filter((m) => m.metric === "PER-008").length;
    for (let i = 0; i < SAMPLES; i++) {
      await cancelAndSettle();
      pressHotkey("^+{ENTER}");
      await browser.waitUntil(() => marks().filter((m) => m.metric === "PER-008").length > before + i, {
        timeout: 10_000,
        timeoutMsg: "Assist took no screenshot",
      });
    }
    await cancelAndSettle();
    const ms = marks()
      .filter((m) => m.metric === "PER-008")
      .slice(before)
      .map((m) => m.ms);
    rows.push({
      id: "PER-008",
      what: "Screenshot capture + encode",
      target: "≤ 300 ms at 1920×1080",
      measured: `p50 ${fmt(pct(ms, 50))}, p95 ${fmt(pct(ms, 95))}, max ${fmt(Math.max(...ms))}`,
      pass: pct(ms, 95) <= 300,
      notes: `${ms.length} Assist screenshots (JPEG, default options) on a ${screen.w}×${screen.h} display`,
    });
  });

  it("PER-007 CPU while listening (cloud STT)", async () => {
    const session = await invoke<{ id: string }>("session_start", { title: "perf harness" });
    try {
      await sleep(5_000);
      const a = usage(pid);
      const t0 = Date.now();
      await sleep(LISTEN_SECONDS * 1000);
      const b = usage(pid);
      const wall100ns = (Date.now() - t0) * 10_000;
      const cpuPct = ((b.cpu - a.cpu) / (wall100ns * cpus().length)) * 100;
      rows.push({
        id: "PER-007",
        what: "CPU while listening, cloud STT",
        target: "≤ 5 % average",
        measured: `${cpuPct.toFixed(2)} %`,
        pass: cpuPct <= 5,
        notes: `${LISTEN_SECONDS} s with a session running (mic + system audio, mock cloud STT); % of all cores`,
      });
    } finally {
      await invoke("session_end", { id: session.id });
    }
  });

  after(() => {
    const status = (p: boolean | null) => (p === null ? "n/a" : p ? "pass" : "**fail**");
    const lines = [
      `# Veilr perf run, ${new Date().toISOString()}`,
      "",
      `Machine: ${machine()}`,
      "",
      "| Req | What | Target | Measured | Result | Notes |",
      "|---|---|---|---|---|---|",
      ...rows
        .sort((a, b) => a.id.localeCompare(b.id))
        .map((r) => `| ${r.id} | ${r.what} | ${r.target} | ${r.measured} | ${status(r.pass)} | ${r.notes} |`),
      "",
      "Not measured here: PER-003, PER-004 and PER-005 need live providers or a whisper model, and the local-STT half of PER-007 needs a model (see docs/testing/performance.md).",
      "",
    ];
    const report = lines.join("\n");
    writeFileSync(resolve(out, "report.md"), report);
    console.log(`\n${report}`);
  });
});
