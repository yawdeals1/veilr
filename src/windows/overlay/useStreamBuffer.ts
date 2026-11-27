import { useCallback, useEffect, useRef, useState } from "react";

/** What {@link useStreamBuffer} returns. */
export interface StreamBuffer {
  /** Text as of the last flush. Changes at most once per animation frame. */
  text: string;
  /** Appends a delta; the visible text catches up on the next animation frame. */
  append: (delta: string) => void;
  /** Flushes any pending text right away and returns the full buffer. */
  flushNow: () => string;
  /** Drops the buffer and any pending flush. */
  reset: () => void;
}

/**
 * Buffers streamed deltas in a ref and flushes them to React state once per
 * `requestAnimationFrame` (SRS A.4, PER-009), so a fast stream costs one render per frame
 * however many deltas arrive in between.
 */
export function useStreamBuffer(): StreamBuffer {
  const buffer = useRef("");
  const frame = useRef<number | null>(null);
  const [text, setText] = useState("");

  const cancelFrame = useCallback(() => {
    if (frame.current !== null) {
      cancelAnimationFrame(frame.current);
      frame.current = null;
    }
  }, []);

  const append = useCallback((delta: string) => {
    buffer.current += delta;
    if (frame.current === null) {
      frame.current = requestAnimationFrame(() => {
        frame.current = null;
        setText(buffer.current);
      });
    }
  }, []);

  const flushNow = useCallback(() => {
    cancelFrame();
    setText(buffer.current);
    return buffer.current;
  }, [cancelFrame]);

  const reset = useCallback(() => {
    cancelFrame();
    buffer.current = "";
    setText("");
  }, [cancelFrame]);

  useEffect(() => cancelFrame, [cancelFrame]);

  return { text, append, flushNow, reset };
}
