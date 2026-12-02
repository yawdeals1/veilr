import pkgJson from "../../../../package.json?raw";
import { useState } from "react";
import { Button } from "@/components/ui";
import { asUserError, ipc } from "@/lib/ipc";
import { ErrorText, Group, Row, Section } from "../fields";

const REPO = "https://github.com/yawdeals1/veilr";
const VERSION = (JSON.parse(pkgJson) as { version?: string }).version ?? "unknown";

function Link({ href, children }: { href: string; children: string }) {
  return (
    <a className="text-accent underline" href={href} target="_blank" rel="noreferrer">
      {children}
    </a>
  );
}

/** Reopens the onboarding wizard, so skipped steps can be done later (F-ON-02). */
function SetupGuide() {
  const [error, setError] = useState<string | null>(null);
  const open = async () => {
    setError(null);
    try {
      await ipc.windowOpen("onboarding");
    } catch (e) {
      setError(asUserError(e).message);
    }
  };
  return (
    <Group title="Setup guide">
      <Row
        label="Run setup again"
        hint="Walk through audio, transcription, AI provider, hotkeys and the capture test again."
      >
        <Button size="sm" onClick={() => void open()}>
          Open setup
        </Button>
      </Row>
      {error && <ErrorText>Couldn't open the setup guide. {error}</ErrorText>}
    </Group>
  );
}

/** About section: version, licenses and the responsible-use position (PRD §4). */
export function About() {
  return (
    <Section title="About">
      <Group>
        <p className="text-sm">
          Veilr <span className="font-mono">{VERSION}</span>
        </p>
        <p className="text-sm text-fg-muted">
          Free and open source under the <Link href={`${REPO}/blob/main/LICENSE`}>MIT License</Link>. No
          account, no server, no telemetry: your keys, transcripts and notes stay on this computer.
        </p>
      </Group>
      <SetupGuide />
      <Group title="Licenses">
        <ul className="list-disc pl-5 text-sm text-fg-muted">
          <li>
            Third-party software used by Veilr is listed with its licenses in the{" "}
            <Link href={`${REPO}/blob/main/Cargo.lock`}>Rust</Link> and{" "}
            <Link href={`${REPO}/blob/main/pnpm-lock.yaml`}>JavaScript</Link> dependency files, all under
            permissive licenses (MIT, Apache-2.0, BSD and similar).
          </li>
          <li>
            Whisper models are downloaded separately; each model's license is linked under Transcription.
          </li>
          <li>AI and transcription providers are used under your own account and their terms.</li>
        </ul>
      </Group>
      <Group title="Responsible use">
        <ul className="list-disc pl-5 text-sm text-fg-muted">
          <li>
            Veilr is a productivity and accessibility tool. Using a hidden assistant in proctored exams, job
            interviews, recorded meetings or anywhere it breaks rules, laws or consent requirements is your
            responsibility and may violate those rules.
          </li>
          <li>Recording or transcribing other people may need their consent, depending on where you are.</li>
          <li>Hiding Veilr from screen sharing is best-effort and not guaranteed.</li>
        </ul>
      </Group>
      <p className="text-xs text-fg-muted">
        <Link href={REPO}>Source code and issues</Link>
      </p>
    </Section>
  );
}
