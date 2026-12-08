import { describe, expect, it } from "vitest";
import { activePreset, createSender, presetOps, ruleFor, type LayoutBody, type LayoutHost } from "./inspector.ts";
import { applyOps, ruleKey, type LayoutRule } from "./model.ts";

function host(scope: LayoutHost["scope"], rules: LayoutRule[] = []): LayoutHost {
  return { kind: "photo", ctx: { template: "goods", item: "03" }, scope, bp: "desktop", rules: () => rules, edit: () => undefined };
}

describe("layout inspector", () => {
  it("a slider drag of 30 input events goes out as one coalesced group", async () => {
    const sent: LayoutBody[] = [];
    let rev = 0;
    const sender = createSender(async (body) => {
      sent.push(body);
      await new Promise((done) => setTimeout(done, 5));
      rev += 1;
    }, () => rev, 10);
    const h = host("item");
    for (let i = 0; i < 30; i++) {
      const value = 3 + (i % 7);
      const rule = ruleFor(h, "pdp.hero", { prop: "split", value }, "desktop");
      sender.send(ruleKey(rule), "split", [{ op: "set", rule }]);
    }
    const last = ruleFor(h, "pdp.hero", { prop: "split", value: 8 }, "desktop");
    sender.send(ruleKey(last), "split", [{ op: "set", rule: last }]);
    await sender.idle();
    expect(sent.length).toBe(1);
    expect(new Set(sent.map((body) => body.group))).toEqual(new Set(["pdp.hero|split|item:03|desktop"]));
    expect(sent[0]?.ops).toEqual([{ op: "set", rule: last }]);
    expect(sent[0]?.rev).toBe(0);
  });

  it("edits that arrive while a request is in flight follow with the fresh revision", async () => {
    const sent: LayoutBody[] = [];
    let rev = 0;
    const sender = createSender(async (body) => {
      sent.push(body);
      await new Promise((done) => setTimeout(done, 20));
      rev += 1;
    }, () => rev, 1);
    const h = host("item");
    const a = ruleFor(h, "pdp.hero", { prop: "split", value: 7 }, "desktop");
    sender.send(ruleKey(a), "split", [{ op: "set", rule: a }]);
    await new Promise((done) => setTimeout(done, 5));
    const b = ruleFor(h, "pdp.gallery", { prop: "aspect", value: "1:1" });
    sender.send(ruleKey(b), "aspect", [{ op: "set", rule: b }]);
    await sender.idle();
    expect(sent.map((body) => [body.group, body.rev])).toEqual([[ruleKey(a), 0], [ruleKey(b), 1]]);
  });

  it("the scope toggle writes the item or the template", () => {
    expect(ruleFor(host("item"), "pdp.hero", { prop: "split", value: 8 }).scope).toEqual({ level: "item", key: "03" });
    expect(ruleFor(host("template"), "pdp.hero", { prop: "split", value: 8 }).scope).toEqual({ level: "template", key: "goods" });
  });

  it("the three section presets are real rule edits and read back as pressed", () => {
    for (const preset of ["photo-left", "price-top", "wide-photo"] as const) {
      const rules = applyOps([], presetOps(host("item"), preset));
      expect(activePreset(host("item", rules))).toBe(preset);
    }
    const wide = presetOps(host("template"), "wide-photo");
    expect(wide[0]).toEqual({ op: "set", rule: { node: "pdp.hero", scope: { level: "template", key: "goods" }, bp: "desktop", set: { prop: "split", value: 8 } } });
  });
});
