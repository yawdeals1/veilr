import { useEffect, useState } from "react";
import { events } from "@/lib/ipc";
import type { Channel } from "@/lib/bindings/Channel";
import type { SegmentId } from "@/lib/bindings/SegmentId";
import type { SessionId } from "@/lib/bindings/SessionId";
import type { TranscriptSegmentEvent } from "@/lib/bindings/TranscriptSegmentEvent";

/** Lines kept in the panel. The full transcript lives in the session library. */
export const MAX_LINES = 200;

/** One transcript line in the panel. */
export interface Line {
  id: SegmentId;
  channel: Channel;
  text: string;
  isFinal: boolean;
  isEcho: boolean;
}

/**
 * Applies a `transcript://segment` event: a partial or final with a known id replaces that
 * line in place (STT-008), so the row keeps its position and React node; a new id appends.
 */
export function applySegment(lines: Line[], ev: TranscriptSegmentEvent): Line[] {
  const line: Line = {
    id: ev.segmentId,
    channel: ev.channel,
    text: ev.text,
    isFinal: ev.isFinal,
    isEcho: ev.isFinal && ev.isEcho,
  };
  for (let i = lines.length - 1; i >= 0; i--) {
    const old = lines[i];
    if (old?.id === ev.segmentId) {
      // A late partial never overwrites the final.
      if (old.isFinal && !ev.isFinal) return lines;
      const next = lines.slice();
      next[i] = line;
      return next;
    }
  }
  const next = [...lines, line];
  return next.length > MAX_LINES ? next.slice(next.length - MAX_LINES) : next;
}

/**
 * Live transcript lines for the session with id `sessionId`. With `null` (no session known
 * yet) every line is shown. A different session starts with an empty transcript.
 */
export function useTranscript(sessionId: SessionId | null): Line[] {
  const [state, setState] = useState<{ session: SessionId | null; lines: Line[] }>({
    session: sessionId,
    lines: [],
  });
  if (state.session !== sessionId) setState({ session: sessionId, lines: [] });

  useEffect(() => {
    const off = events.onTranscriptSegment((ev) => {
      setState((s) =>
        s.session && ev.sessionId !== s.session ? s : { ...s, lines: applySegment(s.lines, ev) },
      );
    });
    return () => {
      void off.then((f) => f());
    };
  }, []);

  return state.lines;
}
