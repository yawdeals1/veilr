import { useState, type FormEvent, type Ref } from "react";
import { Button, cn, Input } from "@/components/ui";
import type { AiRunRequest } from "@/lib/bindings/AiRunRequest";
import type { Mode } from "@/lib/bindings/Mode";

/** One-click modes in the action bar, with their default hotkeys (PRD §7.2). */
const ACTIONS: { mode: Mode; label: string; hotkey: string; hint: string }[] = [
  { mode: "say", label: "Say", hotkey: "Ctrl+Enter", hint: "What should I say?" },
  { mode: "assist", label: "Assist", hotkey: "Ctrl+Shift+Enter", hint: "Help with what's on screen" },
  { mode: "recap", label: "Recap", hotkey: "Ctrl+Shift+R", hint: "Recap the conversation" },
  { mode: "code", label: "Code", hotkey: "Ctrl+Shift+C", hint: "Coding help from a screenshot" },
];

/** A small labelled on/off pill for the Ask options. */
function OptionPill({
  label,
  checked,
  onChange,
}: {
  label: string;
  checked: boolean;
  onChange: (v: boolean) => void;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      onClick={() => onChange(!checked)}
      className={cn(
        "h-7 shrink-0 rounded-md border px-2 text-[11px] font-medium transition",
        "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent",
        checked ? "border-accent/50 bg-accent/15 text-accent" : "border-border text-fg-muted hover:text-fg",
      )}
    >
      {label}
    </button>
  );
}

/** Props for {@link AskForm}. */
export interface AskFormProps {
  /** Ref to the text input, so the Ask hotkey can focus it (MOD-003). */
  inputRef: Ref<HTMLInputElement>;
  onSubmit: (req: AiRunRequest) => void;
  /** Escape in the input. */
  onEscape: () => void;
}

/**
 * Ask anything (MOD-003): a question with the transcript (on by default) and a
 * screenshot (off by default).
 */
export function AskForm({ inputRef, onSubmit, onEscape }: AskFormProps) {
  const [question, setQuestion] = useState("");
  const [withTranscript, setWithTranscript] = useState(true);
  const [withScreen, setWithScreen] = useState(false);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const text = question.trim();
    if (!text) return;
    setQuestion("");
    onSubmit({ mode: "ask", text, includeTranscript: withTranscript, includeScreen: withScreen });
  };

  return (
    // At least 16rem wide: in a narrow panel the Ask row wraps under the mode buttons
    // instead of squeezing the input and pushing the toggles out of view.
    <form onSubmit={submit} className="flex min-w-64 flex-1 items-center gap-1.5">
      <Input
        ref={inputRef}
        aria-label="Ask anything"
        placeholder="Ask anything…"
        value={question}
        onChange={(e) => setQuestion(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            onEscape();
          }
        }}
        className="h-7 min-w-24 flex-1 text-xs"
      />
      <OptionPill label="Transcript" checked={withTranscript} onChange={setWithTranscript} />
      <OptionPill label="Screen" checked={withScreen} onChange={setWithScreen} />
    </form>
  );
}

/** Props for {@link ActionBar}. */
export interface ActionBarProps extends AskFormProps {
  onRun: (mode: Mode) => void;
}

/** The bottom bar (PRD §7.1): one-click modes, then the Ask input. */
export function ActionBar({ onRun, ...ask }: ActionBarProps) {
  return (
    <footer className="flex flex-wrap items-center gap-1.5 border-t border-border pt-2">
      {ACTIONS.map((a) => (
        <Button
          key={a.mode}
          size="sm"
          variant={a.mode === "say" ? "primary" : "secondary"}
          title={`${a.hint} (${a.hotkey})`}
          onClick={() => onRun(a.mode)}
        >
          {a.label}
        </Button>
      ))}
      <AskForm {...ask} />
    </footer>
  );
}

/** Follow-up input under a finished response; continues the same thread (MOD-006). */
export function FollowUpForm({ onSubmit }: { onSubmit: (text: string) => void }) {
  const [text, setText] = useState("");
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        const t = text.trim();
        if (!t) return;
        setText("");
        onSubmit(t);
      }}
    >
      <Input
        aria-label="Follow-up"
        placeholder="Ask a follow-up…"
        value={text}
        onChange={(e) => setText(e.target.value)}
        className="h-7 text-xs"
      />
    </form>
  );
}
