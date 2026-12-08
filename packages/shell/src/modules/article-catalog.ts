import { siteAsset } from "./site-assets.ts";
import { t } from "../i18n.ts";
import { formatMoney } from "../store.ts";

/** One characteristic of a product, as the site wants it shown. `unit` is appended when the value has none. */
export interface ProductSpec {
  label: string;
  value: string;
  unit?: string;
}

/**
 * One item of the site's public `/api/catalog/products` list (docs/adapters.md §4).
 * Characteristics come in `specs`. The flat fields below are the generic legacy ones, still read when
 * `specs` is absent, so older adapters keep working.
 */
export interface CatalogProduct {
  sku: string;
  name: string;
  price: string;
  old_price?: string;
  photos?: string[];
  category?: string;
  slug?: string;
  bg_hex?: string;
  specs?: ProductSpec[];
  /** Legacy flat characteristics (before `specs`). */
  subtext?: string;
  dimensions?: string;
  weight_label?: string;
  color?: string;
  warranty?: string;
  maker?: string;
}

type OverrideFile = { sku_overrides?: Record<string, { fields?: Record<string, string> }> };

let pending: Promise<CatalogProduct[]> | null = null;

export function loadCatalog(): Promise<CatalogProduct[]> {
  pending ??= fetchCatalog();
  return pending;
}

async function fetchCatalog(): Promise<CatalogProduct[]> {
  const [productsResponse, overridesResponse] = await Promise.all([
    fetch("/api/catalog/products"),
    fetch("/api/catalog/overrides"),
  ]);
  if (!productsResponse.ok || !overridesResponse.ok) throw new Error("catalog");
  const products = (await productsResponse.json()) as { items?: CatalogProduct[] };
  const overrides = (await overridesResponse.json()) as OverrideFile;
  return (products.items ?? []).map((item) => {
    const fields = overrides.sku_overrides?.[item.sku]?.fields ?? {};
    return { ...item, ...fields };
  });
}

export function findProduct(items: CatalogProduct[], sku: string): CatalogProduct | undefined {
  return items.find((item) => item.sku === sku);
}

export function money(value: unknown): string {
  const raw = String(value ?? "").replace(/\s/g, "").replace(",", ".");
  const number = Number(raw);
  if (!Number.isFinite(number)) return "";
  return formatMoney(number);
}

export function photoUrl(product: CatalogProduct): string {
  return siteAsset(product.photos?.[0]);
}

function shown(value: unknown): string {
  if (value === undefined || value === null) return "";
  return String(value).trim();
}

function withUnit(value: string, unit: string | undefined): string {
  if (!value || !unit) return value;
  if (/[a-zA-Z\u0430-\u044f\u0410-\u042f³%°"]/.test(value)) return value;
  return `${value} ${unit}`;
}

const MAX_SPEC_ROWS = 12;

/** Rows for the passport and compare blocks: the site's `specs` list, or the generic legacy fields. */
export function specRows(product: CatalogProduct): [string, string][] {
  const rows: [string, string][] = [];
  const add = (label: string, value: string): void => {
    if (label && value && rows.length < MAX_SPEC_ROWS) rows.push([label, value]);
  };
  add(t("spec.category"), shown(product.category));
  if (Array.isArray(product.specs)) {
    for (const spec of product.specs) {
      if (!spec || typeof spec !== "object") continue;
      add(shown(spec.label), withUnit(shown(spec.value), typeof spec.unit === "string" ? spec.unit.trim() : undefined));
    }
    return rows;
  }
  add(t("spec.specs"), shown(product.subtext));
  add(t("spec.dimensions"), shown(product.dimensions));
  add(t("spec.weight"), shown(product.weight_label));
  add(t("spec.color"), shown(product.color));
  add(t("spec.warranty"), shown(product.warranty));
  add(t("spec.maker"), shown(product.maker));
  return rows;
}
