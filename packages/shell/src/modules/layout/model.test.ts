import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { applyOps, compile, resolve, ruleKey, validateRule, PROP_NAMES, BREAKPOINTS, type LayoutRule, type Slots } from "./model.ts";

const golden = JSON.parse(readFileSync(new URL("../../../../../fixtures/layout/golden.json", import.meta.url), "utf8")) as {
  context: { template: string; category: string; items: string[] };
  rules: LayoutRule[];
  css: string;
  resolved: { item: string; node: string; prop: string; bp: string; value: unknown; level: string; from: string }[];
};
const SLOTS: Slots = { "pdp.hero": "row", "pdp.gallery": "media", "pdp.info": "stack", "pdp.title": "text", "pdp.desc": "text", "pdp.price": "text", "pdp.buy": "action", "pdp.specs": "block" };
const I = { level: "item", key: "03" } as const;
const T = { level: "template", key: "goods" } as const;
const C = { level: "category", key: "kitchen" } as const;
const r = (node: string, scope: LayoutRule["scope"], bp: LayoutRule["bp"], set: LayoutRule["set"]): LayoutRule => ({ node, scope, bp, set });
const BASE: LayoutRule[] = [r("pdp.hero", T, "desktop", { prop: "split", value: 5 }), r("pdp.title", T, "desktop", { prop: "type", value: 4 })];
const ctx = (item: string) => ({ template: "goods", category: "kitchen", item });

describe("layout model, same as the server", () => {
  it("compiles the golden rules to the bytes cargo produced", () => {
    for (const rule of golden.rules) expect(validateRule(rule, SLOTS)).toBeNull();
    expect(compile(golden.rules)).toBe(golden.css);
    expect(compile([...golden.rules].reverse())).toBe(golden.css);
  });

  it("resolve_matches_server_resolved", () => {
    const mine: unknown[] = [];
    for (const item of golden.context.items) {
      for (const node of Object.keys(SLOTS).sort()) {
        for (const prop of PROP_NAMES) {
          for (const bp of BREAKPOINTS) {
            const hit = resolve(golden.rules, ctx(item), node, prop, bp);
            if (hit) mine.push({ item, node, prop, bp, value: hit.value, level: hit.level, from: hit.from });
          }
        }
      }
    }
    const canon = (v: unknown): unknown => (v && typeof v === "object" && !Array.isArray(v) ? Object.fromEntries(Object.entries(v).sort(([a], [b]) => (a < b ? -1 : 1)).map(([k, x]) => [k, canon(x)])) : v);
    const order = (list: unknown[]) => list.map((entry) => JSON.stringify(canon(entry))).sort();
    expect(order(mine)).toEqual(order(golden.resolved));
  });

  it("example 1: photo column 5 to 8 on this product, desktop; phone keeps the stack, other products keep the template", () => {
    const rules = applyOps(BASE, [{ op: "set", rule: r("pdp.hero", I, "desktop", { prop: "split", value: 8 }) }]);
    expect(resolve(rules, ctx("03"), "pdp.hero", "split", "desktop")).toEqual({ value: 8, level: "item", from: "desktop" });
    expect(resolve(rules, ctx("03"), "pdp.hero", "split", "phone")).toBeNull();
    expect(resolve(rules, ctx("09"), "pdp.hero", "split", "desktop")?.value).toBe(5);
    expect(compile(rules)).toMatch(/@layer ua-item\{\n@container ua-page \(min-width:768px\)\{\n\[data-ua-item="03"\] \[data-ua-node="pdp.hero"\]\{--ua-l-a:8;--ua-l-b:4\}/);
  });

  it("example 3: gap and type steps compile to tokens only", () => {
    const rules = applyOps(BASE, [
      { op: "set", rule: r("pdp.hero", C, "desktop", { prop: "gap", value: "2xl" }) },
      { op: "set", rule: r("pdp.title", I, "desktop", { prop: "type", value: 5 }) },
    ]);
    const css = compile(rules);
    expect(css).toContain("--ua-l-gap:var(--ua-space-14,48px)");
    expect(css).toContain("--ua-l-fs:var(--ua-type-5,clamp(28px,calc(22px + 1.8cqi),38px))");
    expect(css).not.toContain("!important");
  });

  it("rejects everything outside the grammar with the server's codes", () => {
    const evil: [unknown, string][] = [
      [r("pdp.hero", I, "desktop", { prop: "gap", value: "1px;}body{display:none" as never }), "value"],
      [r("pdp.hero", { level: "item", key: '03"] *{x:y} [a="' }, "desktop", { prop: "gap", value: "m" }), "scope"],
      [r('pdp"]{}*{', I, "desktop", { prop: "gap", value: "m" }), "node"],
      [r("pdp.hero", I, "desktop", { prop: "background" as never, value: "url(x)" as never }), "prop"],
      [r("pdp.title", I, "desktop", { prop: "typePx", value: 40 }), "value"],
      [r("pdp.title", I, "desktop", { prop: "split", value: 7 }), "kind"],
      [r("pdp.hero", I, "desktop", { prop: "split", value: 11 }), "value"],
      [r("pdp.hero", I, "tablet" as never, { prop: "gap", value: "m" }), "bp"],
      [{ ...r("pdp.hero", I, "desktop", { prop: "gap", value: "m" }), selector: "body" }, "shape"],
      [r("constructor", I, "desktop", { prop: "gap", value: "m" }), "node"],
    ];
    for (const [rule, code] of evil) expect(validateRule(rule, SLOTS)?.code, JSON.stringify(rule)).toBe(code);
    expect(ruleKey(r("pdp.hero", I, "desktop", { prop: "split", value: 8 }))).toBe("pdp.hero|split|item:03|desktop");
  });
});
