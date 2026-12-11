import { beforeEach, describe, expect, it } from "vitest";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ipc } from "@/lib/ipc";
import { emit } from "@/lib/ipc-mock";
import { resetMockData } from "@/lib/ipc-mock/data";
import { App } from "../App";

function open(section: string) {
  history.replaceState(null, "", `#${section}`);
  return render(<App />);
}

beforeEach(() => resetMockData());

describe("Transcription section", () => {
  it("shows download progress from model://download events, then the model as downloaded (F-AU-10)", async () => {
    const user = userEvent.setup();
    open("transcription");
    const row = await screen.findByRole("listitem", { name: "Base (English, q5)" });
    expect(within(row).getByRole("link", { name: "License" })).toHaveAttribute(
      "href",
      "https://github.com/openai/whisper/blob/main/LICENSE",
    );
    expect(within(row).getByText(/isn't downloaded yet/)).toBeInTheDocument();

    await user.click(within(row).getByRole("button", { name: "Download Base (English, q5)" }));
    act(() =>
      emit("model://download", {
        modelId: "base.en-q5",
        bytesDone: 15_500_000,
        bytesTotal: 31_000_000,
        status: "downloading",
      }),
    );
    const meter = await within(row).findByRole("meter", { name: "Downloading Base (English, q5)" });
    expect(meter).toHaveAttribute("aria-valuenow", "50");
    expect(within(row).getByText("50%")).toBeInTheDocument();

    // The mock finishes its own download a moment later.
    expect(
      await within(row).findByRole("button", { name: "Delete Base (English, q5)" }, { timeout: 3000 }),
    ).toBeInTheDocument();
    expect(within(row).queryByRole("meter")).not.toBeInTheDocument();
  });

  it("switches the model in use and deletes a model", async () => {
    const user = userEvent.setup();
    open("transcription");
    const tiny = await screen.findByRole("listitem", { name: "Tiny (English)" });
    await user.click(within(tiny).getByRole("button", { name: "Use" }));
    await waitFor(async () => expect((await ipc.settingsGet()).stt.localModel).toBe("tiny.en"));
    expect(within(tiny).getByText("In use")).toBeInTheDocument();

    await user.click(within(tiny).getByRole("button", { name: "Delete Tiny (English)" }));
    expect(await within(tiny).findByRole("button", { name: "Download Tiny (English)" })).toBeInTheDocument();
  });

  it("saves engine, language, silence skipping and the pause length", async () => {
    const user = userEvent.setup();
    open("transcription");
    await user.selectOptions(await screen.findByLabelText("Engine"), "deepgram");
    expect(await screen.findByLabelText("Deepgram API key")).toHaveAttribute("type", "password");
    await user.selectOptions(screen.getByLabelText("Language"), "de");
    expect(await screen.findByText(/only understands English/)).toBeInTheDocument();
    await user.click(screen.getByRole("switch", { name: "Skip silence" }));

    const slider = screen.getByLabelText("Pause before a sentence ends");
    fireEvent.change(slider, { target: { value: "1200" } });
    expect(screen.getByText("1200 ms")).toBeInTheDocument();
    fireEvent.pointerUp(slider);

    await waitFor(async () =>
      expect((await ipc.settingsGet()).stt).toMatchObject({
        engine: "deepgram",
        language: "de",
        vadEnabled: false,
        vadSilenceMs: 1200,
      }),
    );
  });

  it("points cloud engines that share a provider key to Providers", async () => {
    const user = userEvent.setup();
    open("transcription");
    await user.selectOptions(await screen.findByLabelText("Engine"), "openai");
    expect(await screen.findByText(/needs an API key/)).toBeInTheDocument();
  });
});

describe("Audio devices section (F-AU-07)", () => {
  it("lists devices, saves choices and renders live levels from audio://levels", async () => {
    const user = userEvent.setup();
    open("audio");
    const mic = await screen.findByLabelText("Microphone");
    await within(mic).findByRole("option", { name: "Microphone Array (Realtek)" });
    expect(
      within(mic).getByRole("option", { name: "Windows default (Microphone (USB Headset))" }),
    ).toBeInTheDocument();
    await user.selectOptions(mic, "mic-2");
    await user.selectOptions(screen.getByLabelText("Output device"), "out-1");

    act(() => emit("audio://levels", { micRms: 0.42, systemRms: 0.8 }));
    expect(screen.getByRole("meter", { name: "Microphone level" })).toHaveAttribute("aria-valuenow", "42");
    expect(screen.getByRole("meter", { name: "Computer sound level" })).toHaveAttribute(
      "aria-valuenow",
      "80",
    );

    await user.click(screen.getByRole("switch", { name: "Listen to computer sound" }));
    expect(screen.getByRole("meter", { name: "Computer sound level" })).toHaveAttribute("aria-valuenow", "0");
    await waitFor(async () =>
      expect((await ipc.settingsGet()).audio).toEqual({
        micDeviceId: "mic-2",
        outputDeviceId: "out-1",
        micEnabled: true,
        systemEnabled: false,
      }),
    );
  });
});

describe("Word corrections", () => {
  it("adds, edits and removes corrections", async () => {
    const user = userEvent.setup();
    open("transcription");
    await user.type(await screen.findByLabelText("Correct spelling"), "Veilr");
    await user.type(screen.getByLabelText(/Heard as/), "veiler, vailer");
    await user.click(screen.getByRole("button", { name: "Add" }));
    await waitFor(async () =>
      expect((await ipc.settingsGet()).stt.corrections).toEqual([
        { correct: "Veilr", heardAs: ["veiler", "vailer"] },
      ]),
    );
    expect(screen.getByLabelText("Correct spelling")).toHaveValue("");

    // Adding the same spelling again merges into the existing row.
    await user.type(screen.getByLabelText("Correct spelling"), "Veilr");
    await user.type(screen.getByLabelText(/Heard as \(optional/), "veil r");
    await user.click(screen.getByRole("button", { name: "Add" }));
    const heard = await screen.findByLabelText("Heard as for Veilr");
    await waitFor(() => expect(heard).toHaveValue("veiler, vailer, veil r"));

    await user.clear(heard);
    await user.type(heard, "veyler{Enter}");
    await waitFor(async () =>
      expect((await ipc.settingsGet()).stt.corrections).toEqual([{ correct: "Veilr", heardAs: ["veyler"] }]),
    );

    // A blank spelling is not saved.
    const spelling = screen.getByLabelText("Correct spelling for Veilr");
    await user.clear(spelling);
    await user.tab();
    expect(spelling).toHaveValue("Veilr");

    await user.click(screen.getByRole("button", { name: "Remove Veilr" }));
    await waitFor(async () => expect((await ipc.settingsGet()).stt.corrections).toEqual([]));
    expect(screen.queryByRole("list", { name: "Word corrections" })).not.toBeInTheDocument();
  });
});
