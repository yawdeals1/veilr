/**
 * Mock handlers for overlay, listening, AI, audio devices, local models and capture.
 * **Owner: Track A.**
 */
import type { ListeningState } from "../bindings/ListeningState";
import type { OverlayState } from "../bindings/OverlayState";
import type { ResponseEvent } from "../bindings/ResponseEvent";
import type { SttModelInfo } from "../bindings/SttModelInfo";
import { emit, type Handlers } from "./bus";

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
};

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

  listening_get: () => listening,
  listening_set: ({ mic, system }) => {
    // Like the Core: resume/pause an open channel; off and disconnected channels stay as they are.
    const next = (c: ListeningState["mic"], on: boolean) =>
      c === "off" || c === "disconnected" ? c : on ? "listening" : "paused";
    listening = { mic: next(listening.mic, mic), system: next(listening.system, system) };
    emit("state://listening", listening);
    return listening;
  },

  ai_run: ({ req, onEvent }) => {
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
    const words = LOREM.split(/(?<= )/);
    const start = performance.now();
    words.forEach((w, i) => timers.push(setTimeout(() => send({ type: "delta", text: w }), 300 + i * 25)));
    timers.push(
      setTimeout(
        () => {
          send({ type: "usage", inputTokens: 512, outputTokens: words.length });
          send({ type: "done", firstTokenMs: 300, totalMs: Math.round(performance.now() - start) });
          running.delete(requestId);
        },
        300 + words.length * 25,
      ),
    );
    return { requestId };
  },
  ai_cancel: ({ requestId }) => {
    running.get(requestId)?.();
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
