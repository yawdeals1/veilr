import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ipc } from "@/lib/ipc";
import type { RecoveryChoice } from "@/lib/bindings/RecoveryChoice";
import { MOCK_SESSION_IDS, resetMockData, seedInterruptedSession } from "@/lib/ipc-mock/data";
import { App } from "../App";
import { RecoveryPrompt } from "./RecoveryPrompt";

beforeEach(() => resetMockData());
afterEach(() => vi.restoreAllMocks());

describe("Crash recovery prompt (SES-003)", () => {
  it.each<[string, RecoveryChoice, string]>([
    ["Resume", "resume", "active"],
    ["End and generate notes", "end_and_generate_notes", "ended"],
    ["Keep as is", "keep_as_is", "recovered"],
  ])("%s calls session_resolve_recovery with %s", async (label, choice, status) => {
    const user = userEvent.setup();
    const spy = vi.spyOn(ipc, "sessionResolveRecovery");
    const onResolved = vi.fn();
    const session = seedInterruptedSession();
    render(<RecoveryPrompt session={session} onResolved={onResolved} />);

    expect(
      screen.getByRole("alertdialog", { name: "Your last session was interrupted" }),
    ).toBeInTheDocument();
    expect(screen.getByText(/“Session 1 Dec 2026 16:10” was still running/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: label }));

    expect(spy).toHaveBeenCalledExactlyOnceWith(MOCK_SESSION_IDS.interrupted, choice);
    expect(onResolved).toHaveBeenCalledWith(choice);
    expect((await ipc.sessionGet(MOCK_SESSION_IDS.interrupted)).summary.status).toBe(status);
    expect(await ipc.sessionPendingRecovery()).toEqual([]);
  });

  it("keeps the prompt open and shows the error when resolving fails", async () => {
    const user = userEvent.setup();
    vi.spyOn(ipc, "sessionResolveRecovery").mockRejectedValueOnce({
      code: "internal",
      message: "A session is already running. End it first to resume another one.",
      action: null,
    });
    const onResolved = vi.fn();
    render(<RecoveryPrompt session={seedInterruptedSession()} onResolved={onResolved} />);
    await user.click(screen.getByRole("button", { name: "Resume" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("A session is already running.");
    expect(onResolved).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Keep as is" })).toBeEnabled();
  });

  it("the onboarding window asks about an interrupted session before the wizard", async () => {
    const user = userEvent.setup();
    seedInterruptedSession();
    render(<App />);
    expect(
      await screen.findByRole("alertdialog", { name: "Your last session was interrupted" }),
    ).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Welcome to Veilr" })).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "End and generate notes" }));
    expect(await screen.findByRole("heading", { name: "Welcome to Veilr" })).toBeInTheDocument();
  });

  it("goes straight to the wizard when nothing was interrupted", async () => {
    render(<App />);
    expect(await screen.findByRole("heading", { name: "Welcome to Veilr" })).toBeInTheDocument();
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  });
});
