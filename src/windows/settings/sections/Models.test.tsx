import { beforeEach, describe, expect, it } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ipc } from "@/lib/ipc";
import { resetMockData } from "@/lib/ipc-mock/data";
import { App } from "../App";

function open() {
  history.replaceState(null, "", "#models");
  return render(<App />);
}

const tier = (label: "Fast" | "Smart") =>
  screen.getByRole("heading", { name: `${label} tier` }).parentElement as HTMLElement;

beforeEach(async () => {
  resetMockData();
  await ipc.providerSave({
    id: "openai",
    kind: "openai",
    name: "OpenAI",
    baseUrl: null,
    requiresKey: true,
    allowInsecureHttp: false,
  });
});

describe("Models section (LLM-006)", () => {
  it("asks once before using OpenCode Go for meeting modes, and Cancel keeps the tier unset (OCG-010)", async () => {
    const user = userEvent.setup();
    open();
    await screen.findByRole("heading", { name: "Fast tier" });
    await within(tier("Fast")).findByRole("option", { name: "OpenCode Go" });
    await user.selectOptions(within(tier("Fast")).getByLabelText("Provider"), "OpenCode Go");

    const notice = await screen.findByRole("alertdialog", { name: "Using OpenCode Go for meetings" });
    expect(notice).toHaveTextContent(/designed for coding-agent traffic/);
    await user.click(within(notice).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    expect((await ipc.settingsGet()).tiers.fast.provider).toBeNull();

    await user.selectOptions(within(tier("Fast")).getByLabelText("Provider"), "OpenCode Go");
    await user.click(await screen.findByRole("button", { name: "I understand, use Go" }));
    await waitFor(async () => {
      const s = await ipc.settingsGet();
      expect(s.tiers.fast.provider).toBe("opencode_go");
      expect(s.opencodeGo.modeNoticeShown).toBe(true);
    });

    // Accepted once: the Smart tier switches without asking again.
    await user.selectOptions(within(tier("Smart")).getByLabelText("Provider"), "OpenCode Go");
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    await waitFor(async () => expect((await ipc.settingsGet()).tiers.smart.provider).toBe("opencode_go"));
  });

  it("hides Go's free models and stores a vision mark per Go model (OCG-009, OCG-011)", async () => {
    const user = userEvent.setup();
    const s = await ipc.settingsGet();
    await ipc.settingsSet({
      ...s,
      opencodeGo: { ...s.opencodeGo, modeNoticeShown: true },
      tiers: { ...s.tiers, fast: { ...s.tiers.fast, provider: "opencode_go" } },
    });
    open();
    const model = await screen.findByLabelText("Fast tier model");
    await within(model).findByRole("option", { name: "GLM 4.6 (glm-4.6)" });
    expect(within(model).queryByRole("option", { name: /Big Pickle/ })).not.toBeInTheDocument();

    await user.selectOptions(model, "glm-4.6");
    await waitFor(async () => expect((await ipc.settingsGet()).tiers.fast.model).toBe("glm-4.6"));
    await user.click(screen.getByRole("switch", { name: "Fast tier model accepts images" }));
    await waitFor(async () => {
      const after = await ipc.settingsGet();
      expect(after.tiers.fast.vision).toBe(true);
      expect(after.opencodeGo.visionModels).toEqual(["glm-4.6"]);
    });
    expect(screen.getByRole("switch", { name: "Fall back when Go hits a limit" })).toBeChecked();
  });

  it("refreshes the live model list and accepts a manually entered id (F-PR-04)", async () => {
    const user = userEvent.setup();
    open();
    await screen.findByRole("heading", { name: "Smart tier" });
    await within(tier("Smart")).findByRole("option", { name: "OpenAI" });
    await user.selectOptions(within(tier("Smart")).getByLabelText("Provider"), "OpenAI");
    const model = await screen.findByLabelText("Smart tier model");
    await within(model).findByRole("option", { name: "Mock Smart (mock-smart)" });

    await user.selectOptions(model, "mock-smart");
    await waitFor(async () =>
      expect((await ipc.settingsGet()).tiers.smart).toMatchObject({ model: "mock-smart", vision: true }),
    );

    await user.click(within(tier("Smart")).getByRole("button", { name: "Refresh" }));
    expect(
      await within(model).findByRole("option", { name: "Mock Latest (mock-latest)" }),
    ).toBeInTheDocument();

    await user.selectOptions(model, "Enter a model id…");
    await user.type(screen.getByLabelText("Model id"), "gpt-custom-1");
    await user.click(screen.getByRole("button", { name: "Use model" }));
    await waitFor(async () => expect((await ipc.settingsGet()).tiers.smart.model).toBe("gpt-custom-1"));
    expect(within(model).getByRole("option", { name: "gpt-custom-1 (entered)" })).toBeInTheDocument();
  });

  it("validates and saves output length and temperature", async () => {
    const user = userEvent.setup();
    open();
    const t = await screen
      .findByRole("heading", { name: "Fast tier" })
      .then((h) => h.parentElement as HTMLElement);
    const temp = within(t).getByLabelText("Temperature");
    await user.clear(temp);
    await user.type(temp, "3{Enter}");
    expect(within(t).getByRole("alert")).toHaveTextContent("between 0 and 2");
    await user.clear(temp);
    await user.type(temp, "0.7{Enter}");
    await waitFor(async () => expect((await ipc.settingsGet()).tiers.fast.temperature).toBe(0.7));

    const max = within(t).getByLabelText("Maximum answer length");
    await user.clear(max);
    await user.type(max, "900");
    await user.tab();
    await waitFor(async () => expect((await ipc.settingsGet()).tiers.fast.maxOutputTokens).toBe(900));
  });
});
