// Journal guard (ux-spec §7, ARCH §6 and §8): the product guard's checks (overflow, contrast,
// targets, measure, motion, sticky + parallax) plus what only articles have: text over a picture
// must reach 4.5:1 at its brightest spot (scrim = max(chosen, needed)), and a wrapped photo cannot
// sit in a multi-column run. Pure: facts in, findings out.
import { findings, type Facts, type Finding, type Fix, type GuardInput } from "./guard.ts";
import { resolve, type Breakpoint, type LayoutOp, type LayoutValue } from "./model.ts";

export interface JournalGuardInput extends GuardInput {
  /** Media id of each hero node (to re-measure a picture without a brightness grid). */
  heroMedia: Record<string, string>;
}

function setOp(input: GuardInput, node: string, set: LayoutValue, bp: Breakpoint): LayoutOp {
  return { op: "set", rule: { node, scope: { ...input.scope }, bp, set } };
}

/** Contrast of white text over black scrim `a` on a picture whose brightest cell is `luma` (0..1). */
export const contrastOver = (luma: number, a: number): number => 1.05 / (luma * (1 - a) + 0.05);

export function journalFindings(input: JournalGuardInput): Finding[] {
  const facts: Facts = input.facts;
  const width = facts.width;
  const bp: Breakpoint = width <= 767 ? "phone" : "desktop";
  const out = findings(input);
  const push = (code: Finding["code"], level: Finding["level"], node: string, detail: string, fixes: Fix[] = []) => out.push({ code, level, node, width, detail, fixes });

  for (const fact of facts.nodes) {
    const leg = fact.legibility;
    if (!leg || !fact.shown) continue;
    if (!leg.known || leg.need === null) {
      const media = input.heroMedia[fact.node];
      push("legibility", "error", fact.node, "the brightness of the picture under the title is not measured, so the scrim cannot be proven", media ? [{ label: "measure", act: "measure", media }] : []);
      continue;
    }
    if (leg.applied + 0.005 < leg.need) {
      push("legibility", "error", fact.node, `scrim ${leg.applied.toFixed(2)} is below the ${leg.need.toFixed(2)} this picture needs for 4.5:1`, [{ label: "scrim-auto", ops: [setOp(input, fact.node, { prop: "scrim", value: "auto" }, "desktop")] }]);
      continue;
    }
    const chosen = leg.chosen === "strong" ? 0.72 : leg.chosen === "soft" ? 0.38 : null;
    if (chosen !== null && chosen + 0.005 < leg.need) {
      push("legibility", "note", fact.node, `${leg.chosen} (${chosen}) is too light for this picture; ${leg.applied.toFixed(2)} is applied so the title stays at 4.5:1`, [{ label: "scrim-auto", ops: [setOp(input, fact.node, { prop: "scrim", value: "auto" }, "desktop")] }]);
    }
  }

  // conflict: a wrapped photo inside a run with more than one column (desktop only; phone has neither)
  if (bp === "desktop") {
    for (const [node, kind] of Object.entries(input.slots)) {
      if (kind !== "media" || !node.includes(".")) continue;
      const run = node.slice(0, node.lastIndexOf("."));
      if (input.slots[run] !== "run") continue;
      const wrap = resolve(input.rules, input.ctx, node, "wrap", bp)?.value;
      const columns = resolve(input.rules, input.ctx, run, "columns", bp)?.value;
      if (wrap && wrap !== "none" && typeof columns === "number" && columns > 1) {
        push("conflict", "error", node, `text wrap inside a run with ${columns} columns`, [
          { label: "one-column", ops: [setOp(input, run, { prop: "columns", value: 1 }, bp)] },
          { label: "wrap-none", ops: [setOp(input, node, { prop: "wrap", value: "none" }, bp)] },
        ]);
      }
    }
  }
  return out;
}
