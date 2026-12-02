// Shared helpers for the perf specs (A5-05): Core marks, process usage, statistics.
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { cpus, totalmem } from "node:os";
import { resolve } from "node:path";

/** Where reports go (set by wdio.perf.conf.ts). */
export const out = process.env.VEILR_PERF_DIR ?? "target/perf";
export const marksFile = process.env.VEILR_PERF_OUT ?? resolve(out, "marks.jsonl");

/** One line of marks.jsonl (src-tauri/src/perf.rs). */
export interface Mark {
  metric: string;
  ms: number;
  pid: number;
  action?: string;
  epochMs?: number;
  count?: number;
  bytes?: number;
  channel?: string;
  engine?: string;
  chars?: number;
}

export const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** Every mark recorded so far. */
export function marks(): Mark[] {
  if (!existsSync(marksFile)) return [];
  return readFileSync(marksFile, "utf8")
    .split(/\r?\n/)
    .filter((l) => l.trim())
    .map((l) => JSON.parse(l) as Mark);
}

/** The \p\	h percentile of \xs\ (nearest rank). */
export function pct(xs: number[], p: number): number {
  const s = [...xs].sort((a, b) => a - b);
  return s[Math.min(s.length - 1, Math.max(0, Math.ceil((p / 100) * s.length) - 1))] ?? NaN;
}

export const fmt = (n: number, unit = "ms") => `${n.toFixed(n < 10 ? 1 : 0)} ${unit}`;

export interface Usage {
  /** Private working set of the app and its WebView2 processes, bytes. */
  privateWs: number;
  /** CPU time used so far by the same processes, in 100 ns units. */
  cpu: number;
  processes: number;
}

/** Memory and CPU time of `pid` and every process under it (the WebView2 ones). */
export function usage(pid: number): Usage {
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

export function machine(): string {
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
