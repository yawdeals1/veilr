import { describe, expect, it } from "vitest";
import { addCorrection, splitHeard, tidy } from "./corrections";

describe("word correction helpers", () => {
  it("tidies and splits variants", () => {
    expect(tidy("  veil   r ")).toBe("veil r");
    expect(splitHeard(" veiler, , Vailer ,veiler, VEILER")).toEqual(["veiler", "Vailer"]);
    expect(splitHeard("")).toEqual([]);
  });

  it("adds like SttSettings::add_correction: merges, moves variants, ignores blanks", () => {
    let l = addCorrection([], "  ", "x");
    expect(l).toEqual([]);
    l = addCorrection(l, " Veilr ", " veiler ");
    l = addCorrection(l, "Veilr", "veil  r");
    l = addCorrection(l, "Veilr", "veiler");
    l = addCorrection(l, "Valor", "");
    expect(l).toEqual([
      { correct: "Veilr", heardAs: ["veiler", "veil r"] },
      { correct: "Valor", heardAs: [] },
    ]);
    l = addCorrection(l, "Valor", "veiler");
    expect(l).toEqual([
      { correct: "Veilr", heardAs: ["veil r"] },
      { correct: "Valor", heardAs: ["veiler"] },
    ]);
  });
});
