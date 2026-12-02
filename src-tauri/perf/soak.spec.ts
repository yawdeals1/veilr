// A3 exit run: a long two-channel session with local whisper (`base.en-q5`), checking that
// the transcript keeps flowing on both channels, PER-005 (end of utterance to final
// segment, p50 ≤ 4 s) and the local half of PER-007 (CPU ≤ 40 % during speech), and that
// memory stays flat. Writes target/perf/soak.md.
//
// Speech comes from the speakers: tests/fixtures/jfk.wav plays on a loop, so system audio
// ("Them") hears it through loopback and the microphone ("You") hears it from the room.
import { spawn, type ChildProcess } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, writeFileSync } from "node:fs";
import { cpus } from "node:os";
import { resolve } from "node:path";
import { $, browser, expect } from "@wdio/globals";
import { invoke, waitForPanel } from "../e2e/helpers";
import { fmt, machine, marks, out, pct, sleep, usage } from "./lib";

const root = resolve(import.meta.dirname, "../..");
const MINUTES = Number(process.env.VEILR_SOAK_MINUTES ?? "30");
const MODEL_FILE = "ggml-base.en-q5_1.bin";
const SPEECH = resolve(root, "crates/veilr-stt-local/tests/fixtures/jfk.wav");

/** Puts `base.en-q5` where the app looks, from the fixture tests' download. */
function ensureModel(): void {
  const appData = process.env.APPDATA;
  if (!appData) throw new Error("APPDATA is not set");
  const dir = resolve(appData, "com.veilr.app", "models");
  if (existsSync(resolve(dir, MODEL_FILE))) return;
  const cached = resolve(root, "target/whisper-models", MODEL_FILE);
  if (!existsSync(cached)) {
    throw new Error(
      `${MODEL_FILE} not found. Run the whisper fixture tests once to download it ` +
        "(cargo test -p veilr-stt-local --features whisper-fixture-tests --release).",
    );
  }
  mkdirSync(dir, { recursive: true });
  copyFileSync(cached, resolve(dir, MODEL_FILE));
}

/** Plays the speech fixture on a loop until killed. */
function playSpeech(): ChildProcess {
  const script = `$p = New-Object System.Media.SoundPlayer '${SPEECH}'; $p.PlayLooping(); Start-Sleep -Seconds ${MINUTES * 60 + 600}`;
  return spawn("powershell", ["-NoProfile", "-Command", script], { stdio: "ignore" });
}

interface Minute {
  minute: number;
  you: number;
  them: number;
  memMb: number;
  cpuPct: number;
}

describe(`soak: ${MINUTES} min two-channel local transcription (A3 exit)`, () => {
  let player: ChildProcess | undefined;

  before(async () => {
    ensureModel();
    await waitForPanel();
    await browser.waitUntil(() => marks().some((m) => m.metric === "PER-001"), {
      timeout: 30_000,
      timeoutMsg: "no PER-001 mark: is this a `perf` build started with VEILR_PERF=1?",
    });
  });

  after(() => {
    player?.kill();
  });

  it("keeps transcribing both channels", async () => {
    const pid = marks().find((m) => m.metric === "PER-001")!.pid;
    const finals = (ch: string) => marks().filter((m) => m.metric === "PER-005" && m.channel === ch);

    player = playSpeech();
    const session = await invoke<{ id: string }>("session_start", { title: "soak" });
    const minutes: Minute[] = [];
    let mem0 = 0;
    try {
      let prev = usage(pid);
      mem0 = prev.privateWs;
      let t = Date.now();
      for (let m = 1; m <= MINUTES; m++) {
        const [you0, them0] = [finals("You").length, finals("Them").length];
        await sleep(60_000);
        const now = usage(pid);
        const wall100ns = (Date.now() - t) * 10_000;
        minutes.push({
          minute: m,
          you: finals("You").length - you0,
          them: finals("Them").length - them0,
          memMb: now.privateWs / 2 ** 20,
          cpuPct: ((now.cpu - prev.cpu) / (wall100ns * cpus().length)) * 100,
        });
        [prev, t] = [now, Date.now()];
        console.log(`soak minute ${m}: ${JSON.stringify(minutes[minutes.length - 1])}`);
      }
      // The overlay shows the live transcript with both labels.
      const shown = await $('[aria-label="Transcript"]').getText();
      expect(shown).toContain("Them:");
    } finally {
      await invoke("session_end", { id: session.id });
      player?.kill();
    }

    const lag = (ch: string) => finals(ch).map((m) => m.ms);
    const [you, them] = [lag("You"), lag("Them")];
    const cpu = minutes.map((x) => x.cpuPct);
    const cpuAvg = cpu.reduce((a, b) => a + b, 0) / cpu.length;
    const memEnd = minutes[minutes.length - 1]!.memMb;
    const quietMinutes = minutes.filter((x) => x.them === 0).length;
    const checks = [
      ["Them finals every minute", quietMinutes === 0, `${quietMinutes} silent minutes`],
      ["You finals during the run", you.length > 0, `${you.length} finals`],
      [
        "PER-005 p50 ≤ 4000 ms (Them)",
        pct(them, 50) <= 4000,
        `p50 ${fmt(pct(them, 50))}, p95 ${fmt(pct(them, 95))}`,
      ],
      [
        "PER-007 local, CPU ≤ 40 % average",
        cpuAvg <= 40,
        `${cpuAvg.toFixed(1)} %, worst minute ${Math.max(...cpu).toFixed(1)} %`,
      ],
    ] as const;

    const report = [
      `# Veilr soak run, ${new Date().toISOString()}`,
      "",
      `Machine: ${machine()}`,
      "",
      `${MINUTES} min, local whisper \`base.en-q5\`, jfk.wav looping through the speakers.`,
      "",
      "| Check | Result | Measured |",
      "|---|---|---|",
      ...checks.map(([what, ok, m]) => `| ${what} | ${ok ? "pass" : "**fail**"} | ${m} |`),
      `| Memory | info | ${fmt(mem0 / 2 ** 20, "MB")} at start, ${fmt(memEnd, "MB")} at the end |`,
      `| PER-005 (You, mic) | info | ${you.length ? `p50 ${fmt(pct(you, 50))}, p95 ${fmt(pct(you, 95))}` : "no finals"} |`,
      "",
      "| Minute | You finals | Them finals | Memory | CPU |",
      "|---|---|---|---|---|",
      ...minutes.map(
        (x) => `| ${x.minute} | ${x.you} | ${x.them} | ${fmt(x.memMb, "MB")} | ${x.cpuPct.toFixed(1)} % |`,
      ),
      "",
    ].join("\n");
    writeFileSync(resolve(out, "soak.md"), report);
    console.log(`\n${report}`);

    for (const [what, ok, m] of checks) expect(`${what}: ${ok ? "ok" : m}`).toBe(`${what}: ok`);
  });
});
