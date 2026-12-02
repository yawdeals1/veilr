import { beforeEach, describe, expect, it } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ipc } from "@/lib/ipc";
import { emit } from "@/lib/ipc-mock";
import { resetMockData } from "@/lib/ipc-mock/data";
import { App } from "../App";
import { buildConfig, needsInsecureConfirm, PRESETS } from "../providers";

const FAKE_KEY = "sk-test-000";

function open(section: string) {
  history.replaceState(null, "", `#${section}`);
  return render(<App />);
}

const addForm = () => screen.getByRole("form", { name: "Add a provider" });

beforeEach(() => resetMockData());

describe("Providers section", () => {
  it("adds a provider with a key, then shows the key only masked", async () => {
    const user = userEvent.setup();
    open("providers");
    await screen.findByRole("heading", { name: "OpenCode Go" });
    const form = addForm();
    await user.selectOptions(within(form).getByLabelText("Provider"), "OpenAI");
    await user.type(within(form).getByLabelText("API key"), FAKE_KEY);
    await user.click(within(form).getByRole("button", { name: "Add provider" }));

    expect(await screen.findByRole("heading", { name: "OpenAI" })).toBeInTheDocument();
    expect(await screen.findAllByText("Key saved")).toHaveLength(1);
    expect(screen.getByLabelText("Stored key, hidden")).toHaveTextContent("•");
    // The key is nowhere in the page after saving (SET-002).
    expect(document.body.innerHTML).not.toContain(FAKE_KEY);
    const list = await ipc.providersList();
    expect(list.find((p) => p.config.id === "openai")?.hasKey).toBe(true);
    expect((await ipc.settingsGet()).providers.map((p) => p.id)).toContain("openai");
  });

  it("stores a key for an existing provider and clears the field", async () => {
    const user = userEvent.setup();
    open("providers");
    const input = await screen.findByLabelText("API key for OpenCode Go");
    await user.type(input, FAKE_KEY);
    await user.click(screen.getByRole("button", { name: "Save key" }));
    expect(await screen.findByText("Key saved")).toBeInTheDocument();
    expect(screen.queryByLabelText("API key for OpenCode Go")).not.toBeInTheDocument();
    expect(document.body.innerHTML).not.toContain(FAKE_KEY);
  });

  it("reports a failed and then a passing connection test", async () => {
    const user = userEvent.setup();
    open("providers");
    await user.click(await screen.findByRole("button", { name: "Test connection" }));
    expect(await screen.findByText(/rejected the API key/)).toBeInTheDocument();

    await user.type(screen.getByLabelText("API key for OpenCode Go"), FAKE_KEY);
    await user.click(screen.getByRole("button", { name: "Save key" }));
    await screen.findByText("Key saved");
    await user.click(screen.getByRole("button", { name: "Test connection" }));
    expect(await screen.findByText("Connected in 180 ms.")).toBeInTheDocument();
  });

  it("requires a base URL and confirmation for plain HTTP to another host (SEC-007)", async () => {
    const user = userEvent.setup();
    open("providers");
    await screen.findByRole("heading", { name: "OpenCode Go" });
    const form = addForm();
    await user.selectOptions(within(form).getByLabelText("Provider"), "Other OpenAI-compatible endpoint");
    await user.type(within(form).getByLabelText("Name"), "Home server");
    await user.click(within(form).getByRole("button", { name: "Add provider" }));
    expect(within(form).getByRole("alert")).toHaveTextContent("Enter the base URL.");

    await user.type(within(form).getByLabelText("Base URL"), "http://192.168.1.20:8080/v1");
    await user.click(within(form).getByRole("button", { name: "Add provider" }));
    expect(within(form).getByRole("alert")).toHaveTextContent(/plain HTTP/);

    await user.click(within(form).getByRole("switch", { name: "Allow plain HTTP to this host" }));
    await user.click(within(form).getByRole("button", { name: "Add provider" }));
    expect(await screen.findByRole("heading", { name: "Home server" })).toBeInTheDocument();
    const saved = (await ipc.settingsGet()).providers.find((p) => p.id === "openai_compat:home-server");
    expect(saved).toMatchObject({ baseUrl: "http://192.168.1.20:8080/v1", allowInsecureHttp: true });
  });

  it("removes a provider and clears tiers that used it", async () => {
    const user = userEvent.setup();
    const s = await ipc.settingsGet();
    await ipc.settingsSet({
      ...s,
      tiers: { ...s.tiers, fast: { ...s.tiers.fast, provider: "opencode_go", model: "glm-4.6" } },
    });
    open("providers");
    await user.click(await screen.findByRole("button", { name: "Remove provider" }));
    await user.click(screen.getByRole("button", { name: "Remove" }));
    await waitFor(() =>
      expect(screen.queryByRole("heading", { name: "OpenCode Go" })).not.toBeInTheDocument(),
    );
    const after = await ipc.settingsGet();
    expect(after.providers).toHaveLength(0);
    expect(after.tiers.fast).toMatchObject({ provider: null, model: "" });
  });

  it("shows Go usage meters and a warning near the limit (F-PR-09)", async () => {
    await ipc.secretSet("opencode_go", FAKE_KEY);
    open("providers");
    expect(await screen.findByRole("meter", { name: "5-hour Go usage" })).toHaveAttribute(
      "aria-valuenow",
      "12",
    );
    expect(screen.queryByText("Close to a Go limit")).not.toBeInTheDocument();
    emit("opencode_go://usage", {
      warning: true,
      fiveHour: { used: 95, limit: 100, resetsAt: null },
      weekly: { used: 40, limit: 100, resetsAt: null },
      monthly: { used: 10, limit: 100, resetsAt: null },
    });
    expect(await screen.findByText("Close to a Go limit")).toBeInTheDocument();
    expect(screen.getByRole("meter", { name: "5-hour Go usage" })).toHaveAttribute("aria-valuenow", "95");
  });
});

describe("provider helpers", () => {
  it("allows plain HTTP only for this computer without confirmation", () => {
    expect(needsInsecureConfirm("http://localhost:11434/v1")).toBe(false);
    expect(needsInsecureConfirm("http://127.0.0.1:1234/v1")).toBe(false);
    expect(needsInsecureConfirm("http://[::1]:1234/v1")).toBe(false);
    expect(needsInsecureConfirm("https://example.com/v1")).toBe(false);
    expect(needsInsecureConfirm("http://example.com/v1")).toBe(true);
  });

  it("builds configs from presets", () => {
    const groq = PRESETS.find((p) => p.key === "groq");
    const custom = PRESETS.find((p) => p.key === "custom");
    if (!groq || !custom) throw new Error("missing preset");
    const form = { name: "", baseUrl: "", allowInsecureHttp: false, requiresKey: true };
    expect(buildConfig(groq, form)).toMatchObject({
      id: "openai_compat:groq",
      baseUrl: null,
      requiresKey: true,
    });
    expect(
      buildConfig(custom, { ...form, name: "My Box!", baseUrl: "https://box.lan/v1", requiresKey: false }),
    ).toMatchObject({
      id: "openai_compat:my-box",
      name: "My Box!",
      baseUrl: "https://box.lan/v1",
      requiresKey: false,
    });
  });
});
