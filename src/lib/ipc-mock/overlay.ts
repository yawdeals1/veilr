/**
 * Mock handlers for overlay, listening, AI, audio devices, local models and capture.
 * **Owner: Track A.**
 */
import type { AiRunRequest } from "../bindings/AiRunRequest";
import type { Channel } from "../bindings/Channel";
import type { ListeningState } from "../bindings/ListeningState";
import type { OverlayState } from "../bindings/OverlayState";
import type { ResponseEvent } from "../bindings/ResponseEvent";
import type { SttModelInfo } from "../bindings/SttModelInfo";
import { emit, subscribe, type Handlers } from "./bus";

const LOREM =
  "**Suggested reply:** That's a great question. Lorem ipsum dolor sit amet, consectetur adipiscing elit.\n\n" +
  "- Ut enim ad minim veniam.\n- Duis aute irure dolor.\n\n```python\ndef answer():\n    return 42\n```\n";

let overlay: OverlayState = {
  visible: true,
  clickThrough: false,
  opacity: 0.92,
  layout: "expanded",
  tier: "fast",
  captureExclusion: "excluded",
  fontSizePx: 14,
  theme: "dark",
};

/** Test and dev hook: change overlay state as the Core would (settings, hotkeys). */
export function setMockOverlay(patch: Partial<OverlayState>): void {
  overlay = { ...overlay, ...patch };
  emit("state://overlay", overlay);
}

/** The panel's channel for hotkey-started requests (`ai_attach`). */
let attached: ((e: ResponseEvent) => void) | null = null;

// As in a running session, so the header indicator and Pause button can be tried in the browser.
let listening: ListeningState = { mic: "listening", system: "listening" };
const running = new Map<string, () => void>();

const models: SttModelInfo[] = [
  {
    id: "base.en-q5",
    name: "Base (English, q5)",
    sizeBytes: 31_000_000,
    multilingual: false,
    licenseUrl: "https://github.com/openai/whisper/blob/main/LICENSE",
    downloaded: false,
  },
  {
    id: "tiny.en",
    name: "Tiny (English)",
    sizeBytes: 75_000_000,
    multilingual: false,
    licenseUrl: "https://github.com/openai/whisper/blob/main/LICENSE",
    downloaded: true,
  },
];

function uuid(): string {
  return crypto.randomUUID();
}

/** 2,000 tokens of mixed Markdown: prose, a list, a table and a code block. */
function longAnswer(): string[] {
  const t: string[] = ["## Plan\n\n", "**Short answer:** "];
  for (let i = 0; i < 900; i++) t.push(i % 40 === 39 ? "word.\n\n" : `word${i} `);
  for (let i = 0; i < 60; i++) t.push(`- point ${i}\n`);
  t.push("\n| key | value |\n|---|---|\n");
  for (let i = 0; i < 20; i++) t.push(`| k${i} | v${i} |\n`);
  t.push("\n```python\n");
  while (t.length < 1999) t.push(`total += item_${t.length}  # step\n`);
  t.push("```\n");
  return t;
}

let failNext: string | null = null;

/** Test hook: the next `ai_run` starts, then fails with `message` (exercises Retry). */
export function failNextAiRun(message: string): void {
  failNext = message;
}

/**
 * Test and dev hook: what the Core does when an AI hotkey fires (HKY-003). Streams a
 * response into the panel's attached channel. Returns its request id, or null when no panel
 * is attached.
 */
export function startHotkeyRequest(mode: AiRunRequest["mode"]): string | null {
  const sink = attached;
  if (!sink) return null;
  return streamMock({ mode }, sink);
}

/** Streams a mock response for `req` into `onEvent`, like the Core's mock assistant. */
function streamMock(req: AiRunRequest, onEvent: (e: ResponseEvent) => void): string {
  const requestId = uuid();
  const tier = req.tier ?? (req.mode === "code" || req.mode === "notes" ? "smart" : "fast");
  let cancelled = false;
  const timers: ReturnType<typeof setTimeout>[] = [];
  const send = (e: ResponseEvent) => !cancelled && onEvent(e);
  running.set(requestId, () => {
    cancelled = true;
    timers.forEach(clearTimeout);
    onEvent({ type: "cancelled" });
    running.delete(requestId);
  });

  send({
    type: "started",
    requestId,
    threadId: req.threadId ?? uuid(),
    mode: req.mode,
    tier,
    model: `mock-${tier}`,
  });
  if (failNext) {
    const message = failNext;
    failNext = null;
    timers.push(
      setTimeout(() => {
        send({ type: "error", code: "network", message });
        running.delete(requestId);
      }, 50),
    );
    return requestId;
  }
  // Browser dev: `?longStream` streams a 2,000-token answer every 5 ms, for the PER-009 check.
  const long = typeof location !== "undefined" && new URLSearchParams(location.search).has("longStream");
  const words = long ? longAnswer() : LOREM.split(/(?<= )/);
  const step = long ? 5 : 25;
  const start = performance.now();
  words.forEach((w, i) => timers.push(setTimeout(() => send({ type: "delta", text: w }), 300 + i * step)));
  timers.push(
    setTimeout(
      () => {
        send({ type: "usage", inputTokens: 512, outputTokens: words.length });
        send({ type: "done", firstTokenMs: 300, totalMs: Math.round(performance.now() - start) });
        running.delete(requestId);
      },
      300 + words.length * step,
    ),
  );
  return requestId;
}

const DEMO_LINES: [Channel, string][] = [
  ["them", "Thanks for joining. Could you walk me through how you'd design a rate limiter?"],
  ["you", "Sure. I'd start with the requirements: per user or per key, and how strict."],
  ["them", "Per API key, and it should handle bursts without letting abuse through."],
  ["you", "Then a token bucket per key, stored in Redis, fits well."],
];

let demoStarted = false;
let demoSession = "mock-session";

/**
 * Browser dev only: a looping two-channel conversation with partials, so the transcript
 * view can be tried without audio. Never runs under Vitest.
 */
function startDemoTranscript(): void {
  if (demoStarted || !import.meta.env.DEV || import.meta.env.MODE === "test") return;
  demoStarted = true;
  subscribe("state://session", (s) => {
    if (s) demoSession = s.id;
  });
  let n = 0;
  const next = () => {
    const [channel, text] = DEMO_LINES[n % DEMO_LINES.length] ?? ["them", ""];
    const id = uuid();
    const words = text.split(" ");
    const t0 = n * 4000;
    words.forEach((_, i) =>
      setTimeout(() => {
        const isFinal = i === words.length - 1;
        if (listening[channel === "you" ? "mic" : "system"] !== "listening") return;
        emit("transcript://segment", {
          sessionId: demoSession,
          segmentId: id,
          channel,
          text: words.slice(0, i + 1).join(" "),
          isFinal,
          tStartMs: t0,
          tEndMs: isFinal ? t0 + 3000 : null,
          isEcho: isFinal && n % 7 === 3,
        });
      }, i * 180),
    );
    n += 1;
    setTimeout(next, words.length * 180 + 1500);
  };
  setTimeout(next, 800);
}

export const overlayHandlers: Handlers = {
  overlay_get: () => overlay,
  overlay_set: ({ patch }) => {
    overlay = {
      ...overlay,
      clickThrough: patch.clickThrough ?? overlay.clickThrough,
      opacity: patch.opacity ?? overlay.opacity,
      layout: patch.layout ?? overlay.layout,
    };
    emit("state://overlay", overlay);
    return overlay;
  },
  window_open: ({ window }) => {
    console.info(`[mock] window_open(${window})`);
    return null;
  },

  listening_get: () => {
    startDemoTranscript();
    return listening;
  },
  listening_set: ({ mic, system }) => {
    // Like the Core: resume/pause an open channel; off and disconnected channels stay as they are.
    const next = (c: ListeningState["mic"], on: boolean) =>
      c === "off" || c === "disconnected" ? c : on ? "listening" : "paused";
    listening = { mic: next(listening.mic, mic), system: next(listening.system, system) };
    emit("state://listening", listening);
    return listening;
  },

  ai_run: ({ req, onEvent }) => ({ requestId: streamMock(req, onEvent) }),
  ai_cancel: ({ requestId }) => {
    running.get(requestId)?.();
    return null;
  },
  ai_attach: ({ onEvent }) => {
    attached = onEvent;
    return null;
  },

  devices_list: () => ({
    inputs: [
      { id: "mic-1", name: "Microphone (USB Headset)", isDefault: true },
      { id: "mic-2", name: "Microphone Array (Realtek)", isDefault: false },
    ],
    outputs: [{ id: "out-1", name: "Headphones (USB Headset)", isDefault: true }],
  }),

  stt_models_list: () => models,
  stt_model_download: ({ modelId }) => {
    const m = models.find((x) => x.id === modelId);
    const total = m?.sizeBytes ?? 1;
    [0.25, 0.5, 0.75, 1].forEach((f, i) =>
      setTimeout(() => {
        emit("model://download", {
          modelId,
          bytesDone: Math.round(total * f),
          bytesTotal: total,
          status: f < 1 ? "downloading" : "done",
        });
        if (f === 1 && m) m.downloaded = true;
      }, i * 300),
    );
    return null;
  },
  stt_model_delete: ({ modelId }) => {
    const m = models.find((x) => x.id === modelId);
    if (m) m.downloaded = false;
    return null;
  },

  capture_test: () => ({ passed: true, thumbnailB64: "" }),
};
