import { useState } from "react";
import { Button, Card } from "@/components/ui";

/** Phase 0 placeholder onboarding. The real wizard arrives in B6-08. */
export function App() {
  const [acknowledged, setAcknowledged] = useState(false);

  return (
    <main className="mx-auto flex max-w-xl flex-col gap-4 p-8">
      <h1 className="text-2xl font-semibold">Welcome to Veilr</h1>
      <Card className="flex flex-col gap-3 p-4 text-sm">
        <p>
          Veilr is a productivity and accessibility copilot. Use it where you're allowed to, and tell others
          when it's appropriate. Hiding the panel from screen sharing is best-effort and may not work in every
          app.
        </p>
        <label className="flex items-center gap-2">
          <input type="checkbox" checked={acknowledged} onChange={(e) => setAcknowledged(e.target.checked)} />
          I understand and will use Veilr responsibly.
        </label>
        <Button variant="primary" disabled={!acknowledged} className="self-start">
          Continue
        </Button>
      </Card>
    </main>
  );
}
