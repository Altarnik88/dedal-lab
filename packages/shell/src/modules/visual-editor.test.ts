import { describe, expect, it } from "vitest";
import { gaugeZones } from "../gauge.ts";
import { backgroundPicture, draftAddress, pushStep, snapGrid, textContrast } from "./visual-editor.ts";
import { t } from "../i18n.ts";

describe("ED-1 editor", () => {
  it("snaps handles to the 8 px grid", () => {
    expect(snapGrid(361)).toBe(360);
    expect(snapGrid(10)).toBe(48);
    expect(snapGrid(900)).toBe(800);
  });

  it("keeps sixty undo steps", () => {
    let past: number[] = [];
    for (let step = 0; step < 80; step += 1) past = pushStep(past, step);
    expect(past).toHaveLength(60);
    expect(past[0]).toBe(20);
    expect(past[59]).toBe(79);
  });

  it("draws the gauge as one arc with shared zone edges", () => {
    const zones = gaugeZones(350, 700, 1000);
    expect(zones).toHaveLength(3);
    expect(zones[0]?.to).toBe(zones[1]?.from);
    expect(zones[1]?.to).toBe(zones[2]?.from);
    expect(zones[0]?.from).toBe(180);
    expect(zones[2]?.to).toBe(0);
  });

  it("rejects brass as text on white and keeps ink", () => {
    expect(textContrast("#C89B3C", "#FFFFFF")).toBe(t("ed.unreadable-2"));
    expect(textContrast("#141413", "#FFFFFF")).toBe("AAA");
    expect(textContrast("#FFFFFF", "#141413")).toBe("AAA");
  });

  it("saves a section edit for all cards of a template under the template key it is read with", () => {
    const card = { sku: "03", template: "goods" };
    // regression: save used "products", read used the template id, so the rule hit every template and vanished after reload
    expect(draftAddress("section", "template", card)).toEqual({ scope: "template", scope_key: "goods" });
    expect(draftAddress("button", "template", card)).toEqual({ scope: "template", scope_key: "products" });
    expect(draftAddress("section", "product", card)).toEqual({ scope: "product", scope_key: "03" });
  });

  it("omits an avif source when the background has none", () => {
    const fresh = backgroundPicture("bg-1", ["webp-1440", "webp-390", "png-1440", "png-390"]);
    expect(fresh).not.toContain("image/avif");
    expect(fresh).not.toContain('srcset=""');
    expect(fresh).not.toContain('src=""');
    expect(fresh).toContain('type="image/webp"');
    expect(fresh).toContain("/api/editor/resources/bg-1/file?role=png-1440");
    const kept = backgroundPicture("bg-1", ["webp-1440", "webp-390", "avif-1440", "avif-390"]);
    expect(kept).toContain('<source type="image/avif" srcset="/api/editor/resources/bg-1/file?role=avif-1440 1440w, /api/editor/resources/bg-1/file?role=avif-390 390w">');
    expect(backgroundPicture("bg-1", [])).toBe("");
  });
});
