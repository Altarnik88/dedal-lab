import { describe, expect, it } from "vitest";
import { blocking, findings, pageWeight, ratio, stepPx, type Facts, type GuardInput, type NodeFact } from "./guard.ts";
import type { LayoutRule, Slots } from "./model.ts";

const SLOTS: Slots = { "pdp.hero": "row", "pdp.gallery": "media", "pdp.info": "stack", "pdp.title": "text", "pdp.price": "text", "pdp.desc": "text", "pdp.buy": "action", "pdp.specs": "section", "pdp.related": "row" };
const ctx = { template: "goods", category: "Kitchen", item: "03" };

function node(name: string, extra: Partial<NodeFact> = {}): NodeFact {
  return { node: name, x: 0, y: 100, w: 500, h: 200, shown: true, animated: false, texts: [], targets: [], media: [], ...extra };
}

function facts(width: number, nodes: NodeFact[], scroll = width): Facts {
  return { width, scroll, fold: 900, nodes };
}

function input(f: Facts, rules: LayoutRule[] = [], pageKb = 0): GuardInput {
  return { facts: f, rules, ctx, slots: SLOTS, scope: { level: "item", key: "03" }, pageKb };
}

const text = (over: Partial<NodeFact["texts"][number]> = {}) => ({ tag: "p", text: "x", size: 16, weight: 400, color: "rgb(20, 20, 19)", bg: "rgb(255, 255, 255)", word: "x", longest: 10, width: 300, chars: 0, ...over });

describe("layout guard", () => {
  it("hidden buy button is an error with a show fix that unsets the hiding rule", () => {
    const rules: LayoutRule[] = [{ node: "pdp.buy", scope: { level: "category", key: "Kitchen" }, bp: "phone", set: { prop: "visible", value: false } }];
    const out = findings(input(facts(390, [node("pdp.buy", { shown: false })]), rules));
    const primary = out.find((item) => item.code === "primary");
    expect(primary?.level).toBe("error");
    expect(primary?.fixes[0]?.ops).toEqual([{ op: "unset", key: "pdp.buy|visible|category:Kitchen|phone" }]);
    expect(findings(input(facts(1440, [node("pdp.buy")]), rules)).some((item) => item.code === "primary")).toBe(false);
  });

  it("title wider than its column at 390 is an overflow error; the fix is the largest step that fits", () => {
    const title = node("pdp.title", { texts: [text({ tag: "h1", size: 32, word: "Ultrasonicdehumidifier", longest: 420, width: 356 })] });
    const out = findings(input(facts(390, [node("pdp.hero", { w: 356 }), title])));
    const overflow = out.find((item) => item.code === "overflow");
    expect(overflow?.level).toBe("error");
    const set = overflow?.fixes[0]?.ops?.[0];
    expect(set && set.op === "set" ? set.rule.set : null).toEqual({ prop: "type", value: 4 });
    expect(420 / 32 * stepPx(4, 356)).toBeLessThanOrEqual(356);
    expect(420 / 32 * stepPx(5, 356)).toBeGreaterThan(356);
  });

  it("an overflow with no step that fits still gets a fix: the smallest title step (R3-W8)", () => {
    const title = node("pdp.title", { texts: [text({ tag: "h1", size: 32, word: "Ultrasonicdehumidifierpro", longest: 1400, width: 356 })] });
    const overflow = findings(input(facts(390, [node("pdp.hero", { w: 356 }), title]))).find((item) => item.code === "overflow");
    const set = overflow?.fixes[0]?.ops?.[0];
    expect(set && set.op === "set" ? set.rule.set : null).toEqual({ prop: "type", value: -1 });
  });

  it("sideways page scroll is an overflow error", () => {
    expect(findings(input(facts(390, [], 412))).map((item) => item.code)).toEqual(["overflow"]);
  });

  it("a page wider than 390 names the widest slot and offers its way back (R4-W1)", () => {
    const rules: LayoutRule[] = [
      { node: "pdp.hero", scope: { level: "item", key: "03" }, bp: "phone", set: { prop: "split", value: 3 } },
      { node: "pdp.info", scope: { level: "item", key: "03" }, bp: "phone", set: { prop: "gap", value: "l" } },
    ];
    const wide = findings(input(facts(390, [node("pdp.hero", { w: 356 }), node("pdp.info", { x: 280, w: 164 })], 444), rules)).find((item) => item.code === "overflow");
    expect(wide?.node).toBe("pdp.info");
    expect(wide?.fixes.map((fix) => fix.label)).toEqual(["stack", "reset-slot"]);
    const stack = wide?.fixes[0]?.ops?.[0];
    expect(stack && stack.op === "set" ? stack.rule.set : null).toEqual({ prop: "split", value: "stack" });
    expect(wide?.fixes[1]?.ops).toEqual([{ op: "unset", key: "pdp.info|gap|item:03|phone" }]);
  });

  it("contrast below AA is an error with the ink fix; large bold text needs 3:1", () => {
    expect(ratio("rgb(255, 255, 255)", "rgb(0, 0, 0)")).toBeCloseTo(21, 0);
    const pale = node("pdp.desc", { texts: [text({ color: "rgb(170, 170, 170)" })] });
    const out = findings(input(facts(1440, [pale])));
    expect(out[0]?.code).toBe("contrast");
    expect(out[0]?.fixes[0]?.ink).toBe("pdp.desc");
    const big = node("pdp.title", { texts: [text({ size: 32, weight: 800, color: "rgb(140, 140, 140)" })] });
    expect(findings(input(facts(1440, [big]))).some((item) => item.code === "contrast")).toBe(false);
  });

  it("targets need 44 px on phone and 24 px on desktop", () => {
    const buy = node("pdp.buy", { targets: [{ tag: "button", w: 320, h: 40, text: "Buy" }] });
    expect(findings(input(facts(390, [buy]))).find((item) => item.code === "target")?.fixes[0]?.label).toBe("type 0");
    expect(findings(input(facts(1440, [buy]))).some((item) => item.code === "target")).toBe(false);
  });

  it("measure outside 35-90 characters is a warning that never blocks", () => {
    const rules: LayoutRule[] = [{ node: "pdp.hero", scope: { level: "item", key: "03" }, bp: "desktop", set: { prop: "split", value: 9 } }];
    const lede = node("pdp.desc", { texts: [text({ chars: 28, text: "long" })] });
    const out = findings(input(facts(1440, [lede]), rules));
    expect(out[0]).toMatchObject({ code: "measure", level: "warning" });
    expect(blocking(out)).toEqual([]);
    const fix = out[0]?.fixes[0]?.ops?.[0];
    expect(fix && fix.op === "set" ? fix.rule.set : null).toEqual({ prop: "split", value: 8 });
  });

  it("a wider photo pushes the page over 700 KB; a flatter aspect fits; the owner may confirm", () => {
    const rules: LayoutRule[] = [{ node: "pdp.hero", scope: { level: "item", key: "03" }, bp: "desktop", set: { prop: "split", value: 8 } }];
    const gallery = node("pdp.gallery", { media: [{ w: 760, h: 760, nw: 1200, nh: 1200 }] });
    const run = input(facts(1440, [gallery]), rules, 649);
    expect(pageWeight(run, gallery, "desktop")).toBeGreaterThan(700);
    const out = findings(run);
    const weight = out.find((item) => item.code === "weight");
    expect(weight?.level).toBe("error");
    const fix = weight?.fixes[0]?.ops?.[0];
    expect(fix && fix.op === "set" ? fix.rule.set : null).toEqual({ prop: "aspect", value: "3:2" });
    expect(pageWeight(run, gallery, "desktop", "3:2")).toBeLessThanOrEqual(700);
    expect(blocking(out, true)).toEqual([]);
  });

  it("sticky with parallax-lite is a conflict with a fix for either side", () => {
    const rules: LayoutRule[] = [
      { node: "pdp.gallery", scope: { level: "item", key: "03" }, bp: "desktop", set: { prop: "sticky", value: true } },
      { node: "pdp.gallery", scope: { level: "item", key: "03" }, bp: "desktop", set: { prop: "motion", value: { preset: "parallax-lite", speed: "normal", delay: 0, trigger: "enter" } } },
    ];
    const out = findings(input(facts(1440, []), rules));
    expect(out.find((item) => item.code === "conflict")?.fixes.map((fix) => fix.label)).toEqual(["sticky-off", "motion-none"]);
  });
});
