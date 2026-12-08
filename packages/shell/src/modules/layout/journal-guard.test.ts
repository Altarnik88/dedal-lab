import { describe, expect, it } from "vitest";
import { contrastOver, journalFindings, type JournalGuardInput } from "./journal-guard.ts";
import type { Facts, NodeFact } from "./guard.ts";
import type { LayoutRule } from "./model.ts";

const node = (over: Partial<NodeFact>): NodeFact => ({ node: "lr_hero", x: 0, y: 0, w: 1200, h: 514, shown: true, animated: false, texts: [], targets: [], media: [], ...over });
const input = (nodes: NodeFact[], rules: LayoutRule[] = [], width = 1440): JournalGuardInput => ({
  facts: { width, scroll: width, fold: 900, nodes } as Facts,
  rules,
  ctx: { template: "longread", category: "home", item: "a-1" },
  slots: { lr_hero: "hero", lr_lede: "run", "lr_lede.fig": "media" },
  scope: { level: "item", key: "a-1" },
  pageKb: 0,
  heroMedia: { lr_hero: "m-dawn" },
});

describe("journal guard", () => {
  it("blocks a hero whose picture brightness is unknown and offers to measure it", () => {
    const list = journalFindings(input([node({ legibility: { known: false, need: null, applied: 0.9, chosen: "auto", align: "end" } })]));
    const hit = list.find((item) => item.code === "legibility");
    expect(hit?.level).toBe("error");
    expect(hit?.fixes[0]).toMatchObject({ act: "measure", media: "m-dawn" });
  });

  it("passes when the applied scrim reaches the need, and notes a raised soft scrim", () => {
    const list = journalFindings(input([node({ legibility: { known: true, need: 0.8, applied: 0.8, chosen: "soft", align: "start" } })]));
    expect(list.filter((item) => item.level === "error")).toEqual([]);
    expect(list.find((item) => item.code === "legibility")?.level).toBe("note");
  });

  it("errors when the rendered scrim is below the need", () => {
    const list = journalFindings(input([node({ legibility: { known: true, need: 0.8, applied: 0.5, chosen: "auto", align: "start" } })]));
    expect(list.find((item) => item.code === "legibility")?.level).toBe("error");
  });

  it("flags a wrapped photo in a two-column run with both fixes", () => {
    const rules: LayoutRule[] = [
      { node: "lr_lede", scope: { level: "template", key: "longread" }, bp: "desktop", set: { prop: "columns", value: 2 } },
      { node: "lr_lede.fig", scope: { level: "template", key: "longread" }, bp: "desktop", set: { prop: "wrap", value: "end" } },
    ];
    const hit = journalFindings(input([], rules)).find((item) => item.code === "conflict");
    expect(hit?.fixes.map((fix) => fix.label)).toEqual(["one-column", "wrap-none"]);
    expect(journalFindings(input([], rules, 390)).find((item) => item.code === "conflict")).toBeUndefined();
  });

  it("white text over the scrim step reaches 4.5:1 for every brightness", () => {
    for (let luma = 0; luma <= 1; luma += 0.05) {
      const need = Math.min(0.9, Math.max(0, Math.ceil((1 - (1.05 / 4.5 - 0.05) / Math.max(luma, 1e-9)) * 10 - 1e-9) / 10));
      expect(contrastOver(luma, need)).toBeGreaterThanOrEqual(4.5 - 1e-9);
    }
  });
});

import { mergeWidths } from "./panels.ts";
describe("guard cards", () => {
  it("the same failure at 1440 and 390 is one card for both widths (m-5)", () => {
    const base = { level: "error" as const, code: "weight" as const, node: "pdp.gallery", fixes: [] };
    const merged = mergeWidths([{ ...base, width: 1440, detail: "787 KB" }, { ...base, width: 390, detail: "640 KB" }, { ...base, code: "primary" as const, width: 390, detail: "hidden" }]);
    expect(merged.map((item) => [item.code, item.width, item.detail])).toEqual([["weight", 0, "1440: 787 KB; 390: 640 KB"], ["primary", 390, "hidden"]]);
  });
});
