import type { WordCorrection } from "@/lib/bindings/WordCorrection";

/** Most entries in `stt.corrections` (`veilr_contract::MAX_CORRECTIONS`). */
export const MAX_CORRECTIONS = 500;
/** Most "heard as" variants in one entry (`veilr_contract::MAX_HEARD_AS`). */
export const MAX_HEARD_AS = 50;
/** Longest spelling or variant, in characters (`veilr_contract::MAX_CORRECTION_CHARS`). */
export const MAX_CORRECTION_CHARS = 100;

/** Trims and collapses inner whitespace, as the Rust side compares variants. */
export function tidy(text: string): string {
  return text.trim().split(/\s+/).filter(Boolean).join(" ");
}

/** Splits "veiler, vailer" into variants: tidied, without blanks or case-insensitive duplicates. */
export function splitHeard(text: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const part of text.split(",")) {
    const v = tidy(part);
    const key = v.toLowerCase();
    if (v && !seen.has(key)) {
      seen.add(key);
      out.push(v);
    }
  }
  return out;
}

/**
 * Adds "`heardAs` should be `correct`", like `SttSettings::add_correction` in Rust: to the entry
 * with exactly that spelling, or a new one at the end; the variant is removed from other entries so
 * the newest choice wins. A blank `heardAs` only makes sure the entry exists. Returns the list
 * unchanged when `correct` is blank.
 */
export function addCorrection(list: WordCorrection[], correct: string, heardAs: string): WordCorrection[] {
  const c = correct.trim();
  const heard = tidy(heardAs);
  if (!c) return list;
  let next = list.map((e) =>
    heard && e.correct.trim() !== c ? { ...e, heardAs: e.heardAs.filter((h) => tidy(h) !== heard) } : e,
  );
  if (!next.some((e) => e.correct.trim() === c)) next = [...next, { correct: c, heardAs: [] }];
  if (!heard || heard === c) return next;
  return next.map((e) =>
    e.correct.trim() === c && !e.heardAs.some((h) => tidy(h) === heard)
      ? { ...e, heardAs: [...e.heardAs, heard] }
      : e,
  );
}
