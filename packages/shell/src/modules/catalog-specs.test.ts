import { describe, expect, it } from "vitest";
import { specRows, type CatalogProduct } from "./article-catalog.ts";
import { isMonoSpec } from "./products.ts";
import { t } from "../i18n.ts";

const base: CatalogProduct = { sku: "03", name: "Acme Hand Blender 600 W", price: "39", category: "Kitchen" };

describe("generic product characteristics", () => {
  it("shows the site's specs list with units and no shop-specific fields", () => {
    const rows = specRows({ ...base, specs: [
      { label: "Power", value: "600", unit: "W" },
      { label: "Cable", value: "1.4 m", unit: "m" },
      { label: "Speeds", value: "2 + turbo" },
      { label: "", value: "dropped" },
      { label: "Empty", value: " " },
    ] });
    expect(rows).toEqual([[t("spec.category"), "Kitchen"], ["Power", "600 W"], ["Cable", "1.4 m"], ["Speeds", "2 + turbo"]]);
  });

  it("falls back to the generic legacy fields when an older adapter sends no specs", () => {
    const rows = specRows({ ...base, subtext: "600 W, 2 speeds", dimensions: "6 × 6 × 38 cm", weight_label: "0.9 kg", maker: "Acme Corp." });
    expect(rows.map(([label]) => label)).toEqual([t("spec.category"), t("spec.specs"), t("spec.dimensions"), t("spec.weight"), t("spec.maker")]);
  });

  it("ignores shop-specific flat fields it no longer knows", () => {
    const legacy = { ...base, volume_l: "40", pressure_bar: "150", gost: "949-73" } as CatalogProduct;
    expect(specRows(legacy)).toEqual([[t("spec.category"), "Kitchen"]]);
  });

  it("caps the list at twelve rows", () => {
    const specs = Array.from({ length: 30 }, (_, index) => ({ label: `L${index}`, value: String(index) }));
    expect(specRows({ ...base, specs })).toHaveLength(12);
  });

  it("sets numbers with a short unit in monospace, prose in the text face", () => {
    expect(isMonoSpec({ field: "power" }, "600 W")).toBe(true);
    expect(isMonoSpec({ field: "size" }, "22 × 16 × 24 cm")).toBe(true);
    expect(isMonoSpec({ field: "article" }, "AC-03")).toBe(true);
    expect(isMonoSpec({ field: "kit" }, "Beaker, whisk and bracket")).toBe(false);
    expect(isMonoSpec({ field: "x", numeric_for_drawing: true }, "about")).toBe(true);
  });
});
