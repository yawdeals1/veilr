import { useEffect, useId, useState } from "react";
import { Badge, Button, Input, Toggle } from "@/components/ui";
import { asUserError, ipc } from "@/lib/ipc";
import type { PersonalDoc } from "@/lib/bindings/PersonalDoc";
import type { PersonalDocKind } from "@/lib/bindings/PersonalDocKind";
import { ErrorText, Group, Row, Section } from "../fields";
import { useSettings } from "../store";

/** PCX-001. */
export const PROFILE_MAX = 4000;
/** PCX-003. */
export const MAX_REFERENCES = 10;
const RESUME_TYPES = ["pdf", "docx", "txt", "md"];
const REFERENCE_TYPES = ["pdf", "txt", "md"];

function extension(path: string): string {
  return /\.([a-z0-9]+)$/i.exec(path.trim())?.[1]?.toLowerCase() ?? "";
}

/** Personal context section: toggle, About me, résumé and reference documents (F-PC-01..04). */
export function Personal() {
  const { settings, save } = useSettings();
  const [docs, setDocs] = useState<PersonalDoc[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    ipc.personalList().then(setDocs, (e) => setError(asUserError(e).message));
  }, []);

  const run = async (f: () => Promise<PersonalDoc[]>) => {
    setError(null);
    try {
      setDocs(await f());
      return true;
    } catch (e) {
      // PCX-008: extraction problems come back as a plain-English error.
      setError(asUserError(e).message);
      return false;
    }
  };

  const profile = docs?.find((d) => d.kind === "profile");
  const resume = docs?.find((d) => d.kind === "resume");
  const references = docs?.filter((d) => d.kind === "reference") ?? [];

  return (
    <Section
      title="Personal context"
      description="Tell Veilr about yourself so suggestions sound like you. Only text is kept, on this computer, and only the most relevant parts are sent with a request."
    >
      <Group>
        <Row
          label="Use personal context"
          hint="Adds your profile and résumé to What should I say, Smart assist and Ask. You can also turn it off for one session from the panel."
        >
          <Toggle
            label="Use personal context"
            checked={settings.personal.enabled}
            onChange={(on) => void save((s) => ({ ...s, personal: { ...s.personal, enabled: on } }))}
          />
        </Row>
      </Group>
      {error && <ErrorText>{error}</ErrorText>}
      <ProfileEditor saved={profile} onSave={(text) => run(() => ipc.personalSetProfile(text))} />
      <Group title="Résumé">
        {resume ? (
          <DocRow doc={resume} onDelete={() => void run(() => ipc.personalDelete(resume.id))} />
        ) : (
          <p className="text-xs text-fg-muted">No résumé yet.</p>
        )}
        <AddDocument
          kind="resume"
          label={resume ? "Replace résumé" : "Add résumé"}
          types={RESUME_TYPES}
          limit="5 MB"
          onAdd={async (path) => {
            // One résumé at a time: the new file replaces the old one.
            if (resume) await ipc.personalDelete(resume.id);
            return run(() => ipc.personalUpload(path, "resume"));
          }}
        />
      </Group>
      <Group title="Reference documents">
        <p className="-mt-2 text-xs text-fg-muted">
          Up to {MAX_REFERENCES} documents, such as a job description or product notes.
        </p>
        {references.map((d) => (
          <DocRow key={d.id} doc={d} onDelete={() => void run(() => ipc.personalDelete(d.id))} />
        ))}
        {references.length < MAX_REFERENCES ? (
          <AddDocument
            kind="reference"
            label="Add document"
            types={REFERENCE_TYPES}
            limit="10 MB"
            onAdd={(path) => run(() => ipc.personalUpload(path, "reference"))}
          />
        ) : (
          <p className="text-xs text-fg-muted">
            You've reached {MAX_REFERENCES} documents. Remove one to add another.
          </p>
        )}
      </Group>
    </Section>
  );
}

function ProfileEditor({
  saved,
  onSave,
}: {
  saved: PersonalDoc | undefined;
  onSave: (text: string) => Promise<boolean>;
}) {
  const id = useId();
  const [text, setText] = useState("");
  const [done, setDone] = useState(false);
  const over = text.length > PROFILE_MAX;
  return (
    <Group title="About me">
      <form
        className="flex flex-col gap-2"
        onSubmit={async (e) => {
          e.preventDefault();
          if (over || !text.trim()) return;
          if (await onSave(text)) {
            setText("");
            setDone(true);
          }
        }}
      >
        <label htmlFor={id} className="text-xs text-fg-muted">
          {saved
            ? `Your profile is saved (${saved.charCount.toLocaleString()} characters). Writing here replaces it.`
            : "Your role, experience, how you like to speak. Up to 4,000 characters."}
        </label>
        <textarea
          id={id}
          rows={6}
          value={text}
          aria-invalid={over || undefined}
          onChange={(e) => {
            setText(e.target.value);
            setDone(false);
          }}
          className="w-full rounded-md border border-border bg-surface-raised p-3 text-sm text-fg focus:outline-none focus:ring-2 focus:ring-accent"
        />
        <div className="flex items-center justify-between">
          <span className={over ? "text-xs text-danger" : "text-xs text-fg-muted"}>
            {text.length.toLocaleString()} / {PROFILE_MAX.toLocaleString()}
          </span>
          <div className="flex items-center gap-2">
            {done && (
              <span role="status" className="text-xs text-success">
                Profile saved.
              </span>
            )}
            <Button type="submit" variant="primary" size="sm" disabled={over || !text.trim()}>
              Save profile
            </Button>
          </div>
        </div>
        {over && <ErrorText>Shorten your profile to 4,000 characters or fewer.</ErrorText>}
      </form>
    </Group>
  );
}

function DocRow({ doc, onDelete }: { doc: PersonalDoc; onDelete: () => void }) {
  return (
    <div className="flex items-center justify-between gap-2" aria-label={doc.name} role="group">
      <div className="min-w-0">
        <span className="truncate text-sm">{doc.name}</span>{" "}
        <Badge>{doc.charCount.toLocaleString()} characters</Badge>
      </div>
      <Button size="sm" variant="ghost" aria-label={`Remove ${doc.name}`} onClick={onDelete}>
        Remove
      </Button>
    </div>
  );
}

/**
 * Adds a document by path; the Core reads the file, keeps only its text and never stores
 * the original (PCX-002).
 */
function AddDocument({
  kind,
  label,
  types,
  limit,
  onAdd,
}: {
  kind: PersonalDocKind;
  label: string;
  types: string[];
  limit: string;
  onAdd: (path: string) => Promise<boolean>;
}) {
  const id = useId();
  const [path, setPath] = useState("");
  const [error, setError] = useState<string | null>(null);
  const list = types.map((t) => t.toUpperCase()).join(", ");
  return (
    <form
      className="flex flex-col gap-1"
      onSubmit={async (e) => {
        e.preventDefault();
        if (!types.includes(extension(path))) {
          return setError(`Pick a ${list} file.`);
        }
        setError(null);
        if (await onAdd(path.trim())) setPath("");
      }}
    >
      <div className="flex items-center gap-2">
        <label htmlFor={id} className="sr-only">
          {kind === "resume" ? "Résumé file path" : "Document file path"}
        </label>
        <Input
          id={id}
          value={path}
          onChange={(e) => setPath(e.target.value)}
          placeholder={`C:\\Users\\you\\Documents\\file.${types[0]}`}
        />
        <Button type="submit" size="sm" disabled={!path.trim()}>
          {label}
        </Button>
      </div>
      <p className="text-xs text-fg-muted">
        {list}, up to {limit}. Scanned PDFs without text can't be read.
      </p>
      {error && <ErrorText>{error}</ErrorText>}
    </form>
  );
}
