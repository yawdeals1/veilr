import { Toggle } from "@/components/ui";
import type { ContextSettings } from "@/lib/bindings/ContextSettings";
import type { TimeoutSettings } from "@/lib/bindings/TimeoutSettings";
import { Group, NumberField, Row, Section } from "../fields";
import { useSettings } from "../store";
import { Transfer } from "./Transfer";

/** Thread count shown when switching from automatic to a fixed number. */
const DEFAULT_THREADS = 4;

/** Advanced section: context windows, token budgets, timeouts, transcription threads and backup. */
export function Advanced() {
  const { settings, save } = useSettings();
  const c = settings.context;
  const t = settings.timeouts;
  const threads = settings.stt.threads;
  const setContext = (patch: Partial<ContextSettings>) =>
    void save((s) => ({ ...s, context: { ...s.context, ...patch } }));
  const setTimeouts = (patch: Partial<TimeoutSettings>) =>
    void save((s) => ({ ...s, timeouts: { ...s.timeouts, ...patch } }));
  const setThreads = (n: number | null) => void save((s) => ({ ...s, stt: { ...s.stt, threads: n } }));

  return (
    <Section
      title="Advanced"
      description="Fine-tune how much conversation is sent and how long Veilr waits. The defaults suit most people."
    >
      <Group title="Conversation sent with each request">
        <NumberField
          label="What should I say"
          unit="seconds"
          value={c.sayWindowSec}
          min={1}
          max={3600}
          onCommit={(n) => setContext({ sayWindowSec: n })}
        />
        <NumberField
          label="Smart assist"
          unit="seconds"
          value={c.assistWindowSec}
          min={1}
          max={3600}
          onCommit={(n) => setContext({ assistWindowSec: n })}
        />
        <NumberField
          label="Ask anything"
          unit="seconds"
          value={c.askWindowSec}
          min={1}
          max={3600}
          onCommit={(n) => setContext({ askWindowSec: n })}
        />
      </Group>
      <Group title="Token budgets">
        <NumberField
          label="Fast tier input budget"
          unit="tokens"
          value={c.fastBudgetTokens}
          min={1}
          max={2_000_000}
          onCommit={(n) => setContext({ fastBudgetTokens: n })}
        />
        <NumberField
          label="Smart tier input budget"
          unit="tokens"
          value={c.smartBudgetTokens}
          min={1}
          max={2_000_000}
          onCommit={(n) => setContext({ smartBudgetTokens: n })}
        />
      </Group>
      <Group title="Timeouts">
        <NumberField
          label="Connect"
          unit="seconds"
          value={t.connectSec}
          min={1}
          max={600}
          onCommit={(n) => setTimeouts({ connectSec: n })}
        />
        <NumberField
          label="First word, Fast tier"
          unit="seconds"
          value={t.firstTokenFastSec}
          min={1}
          max={600}
          onCommit={(n) => setTimeouts({ firstTokenFastSec: n })}
        />
        <NumberField
          label="First word, Smart tier"
          unit="seconds"
          value={t.firstTokenSmartSec}
          min={1}
          max={600}
          onCommit={(n) => setTimeouts({ firstTokenSmartSec: n })}
        />
        <NumberField
          label="Pause while streaming"
          unit="seconds"
          value={t.idleSec}
          min={1}
          max={600}
          onCommit={(n) => setTimeouts({ idleSec: n })}
        />
      </Group>
      <Group title="Local transcription">
        <Row label="Choose threads automatically" hint="Uses all CPU cores but one.">
          <Toggle
            label="Choose threads automatically"
            checked={threads === null}
            onChange={(on) => setThreads(on ? null : DEFAULT_THREADS)}
          />
        </Row>
        {threads !== null && (
          <NumberField
            label="Whisper threads"
            value={threads}
            min={1}
            max={64}
            onCommit={(n) => setThreads(n)}
          />
        )}
      </Group>
      <Transfer />
    </Section>
  );
}
