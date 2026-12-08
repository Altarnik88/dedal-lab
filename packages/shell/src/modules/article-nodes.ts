import { t } from "../i18n.ts";
import { $getState, $setState, ElementNode, createState, type LexicalNode, type NodeKey } from "lexical";
import { editKeyedNode } from "./lexical-document.ts";
import { findProduct, loadCatalog, photoUrl, money, specRows, type CatalogProduct } from "./article-catalog.ts";

const stringState = (value: unknown): string => (typeof value === "string" ? value : "");
const skuState = createState("sku", { parse: stringState });
const skusState = createState("skus", { parse: stringState });
const gifState = createState("gifId", { parse: stringState });
const posterState = createState("posterId", { parse: stringState });
const gifAltState = createState("gifAlt", { parse: stringState });
const gifWidthState = createState("gifWidth", { parse: (value: unknown) => (typeof value === "number" ? value : 0) });
const gifHeightState = createState("gifHeight", { parse: (value: unknown) => (typeof value === "number" ? value : 0) });
const itemsState = createState("items", { parse: stringState });
const rowsState = createState("rows", { parse: stringState });
const labelState = createState("label", { parse: stringState });
const hrefState = createState("href", { parse: stringState });

export const CTA_LABELS = [t("ed.place-an-order"), t("ed.go-to-the-catalog"), t("ed.view-product")] as const;

function removeButton(key: NodeKey): HTMLButtonElement {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "quiet";
  button.textContent = t("staff.remove");
  button.addEventListener("click", () => editKeyedNode(key, (node) => node.remove()));
  return button;
}

export class PassportNode extends ElementNode {
  $config() {
    return this.config("ua-passport", { extends: ElementNode, stateConfigs: [{ flat: true, stateConfig: skuState }] });
  }
  createDOM(): HTMLElement {
    const root = document.createElement("div");
    root.className = "uad-pass";
    root.contentEditable = "false";
    paintPassport(root, this);
    return root;
  }
  updateDOM(_prev: this, dom: HTMLElement): boolean {
    paintPassport(dom, this);
    return false;
  }
  isInline(): boolean { return false; }
  canBeEmpty(): boolean { return true; }
}

export class CompareNode extends ElementNode {
  $config() {
    return this.config("ua-compare", { extends: ElementNode, stateConfigs: [{ flat: true, stateConfig: skusState }] });
  }
  createDOM(): HTMLElement {
    const root = document.createElement("div");
    root.className = "uad-compare";
    root.contentEditable = "false";
    paintCompare(root, this);
    return root;
  }
  updateDOM(prev: this, dom: HTMLElement): boolean {
    if ($getState(prev, skusState) !== $getState(this, skusState)) paintCompare(dom, this);
    return false;
  }
  isInline(): boolean { return false; }
  canBeEmpty(): boolean { return true; }
}

export class GifNode extends ElementNode {
  $config() {
    return this.config("ua-gif", {
      extends: ElementNode,
      stateConfigs: [
        { flat: true, stateConfig: gifState },
        { flat: true, stateConfig: posterState },
        { flat: true, stateConfig: gifAltState },
        { flat: true, stateConfig: gifWidthState },
        { flat: true, stateConfig: gifHeightState },
      ],
    });
  }
  createDOM(): HTMLElement {
    const figure = document.createElement("figure");
    figure.className = "uad-gif";
    figure.contentEditable = "false";
    paintGif(figure, this);
    return figure;
  }
  updateDOM(prev: this, dom: HTMLElement): boolean {
    if ($getState(prev, gifState) !== $getState(this, gifState) || $getState(prev, posterState) !== $getState(this, posterState)) paintGif(dom, this);
    return false;
  }
  isInline(): boolean { return false; }
  canBeEmpty(): boolean { return true; }
}

export class GalleryNode extends ElementNode {
  $config() {
    return this.config("ua-gallery", { extends: ElementNode, stateConfigs: [{ flat: true, stateConfig: itemsState }] });
  }
  createDOM(): HTMLElement {
    const root = document.createElement("div");
    root.className = "uad-gal";
    root.contentEditable = "false";
    paintGallery(root, this);
    return root;
  }
  updateDOM(prev: this, dom: HTMLElement): boolean {
    if ($getState(prev, itemsState) !== $getState(this, itemsState)) paintGallery(dom, this);
    return false;
  }
  isInline(): boolean { return false; }
  canBeEmpty(): boolean { return true; }
}

export class TableNode extends ElementNode {
  $config() {
    return this.config("ua-table", { extends: ElementNode, stateConfigs: [{ flat: true, stateConfig: rowsState }] });
  }
  createDOM(): HTMLElement {
    const root = document.createElement("div");
    root.className = "uad-table";
    root.contentEditable = "false";
    paintTable(root, this);
    return root;
  }
  updateDOM(_prev: this, dom: HTMLElement): boolean {
    const rows = tableRows(this);
    const domRows = dom.querySelectorAll("tr").length;
    const domCols = dom.querySelectorAll("tr:first-child td").length;
    if (domRows !== rows.length || domCols !== (rows[0]?.length ?? 0)) paintTable(dom, this);
    return false;
  }
  isInline(): boolean { return false; }
  canBeEmpty(): boolean { return true; }
}

export class CtaNode extends ElementNode {
  $config() {
    return this.config("ua-cta", {
      extends: ElementNode,
      stateConfigs: [
        { flat: true, stateConfig: labelState },
        { flat: true, stateConfig: hrefState },
      ],
    });
  }
  createDOM(): HTMLElement {
    const root = document.createElement("div");
    root.className = "uad-cta";
    root.contentEditable = "false";
    paintCta(root, this);
    return root;
  }
  updateDOM(_prev: this, dom: HTMLElement): boolean {
    paintCta(dom, this);
    return false;
  }
  isInline(): boolean { return false; }
  canBeEmpty(): boolean { return true; }
}

export class PhotoTextNode extends ElementNode {
  $config() {
    return this.config("ua-photo-text", { extends: ElementNode });
  }
  createDOM(): HTMLElement {
    const root = document.createElement("div");
    root.className = "uad-comp uad-comp-photo";
    root.dataset.block = "photo-text";
    return root;
  }
  updateDOM(): boolean { return false; }
  isInline(): boolean { return false; }
  canBeEmpty(): boolean { return false; }
}

export class SpreadNode extends ElementNode {
  $config() {
    return this.config("ua-spread", { extends: ElementNode });
  }
  createDOM(): HTMLElement {
    const root = document.createElement("div");
    root.className = "uad-spread";
    root.dataset.block = "spread";
    root.dataset.surface = "night";
    return root;
  }
  updateDOM(): boolean { return false; }
  isInline(): boolean { return false; }
  canBeEmpty(): boolean { return false; }
}

export function passportSku(node: LexicalNode): string {
  return $getState(node, skuState);
}
export function compareSkus(node: LexicalNode): string {
  return $getState(node, skusState);
}
let queuedSku = "";
const catalogCache: { items: CatalogProduct[] | null; pending: Promise<void> | null } = { items: null, pending: null };

function ensureCatalog(key: NodeKey, sku: string): void {
  if (catalogCache.items || catalogCache.pending) return;
  catalogCache.pending = loadCatalog().then((items) => {
    catalogCache.items = items;
    catalogCache.pending = null;
    editKeyedNode(key, (latest) => {
      if (latest.getType() === "ua-passport") setPassportSku(latest as PassportNode, sku);
      if (latest.getType() === "ua-compare") setCompareSkus(latest as CompareNode, $getState(latest, skusState));
    });
  }).catch(() => {
    catalogCache.pending = null;
    catalogCache.items = [];
  });
}

export function setPassportSku(node: PassportNode, sku: string): PassportNode {
  queuedSku = sku;
  return $setState(node, skuState, sku);
}
export function setCompareSkus(node: CompareNode, skus: string): void {
  $setState(node, skusState, skus);
}
export function setGif(node: GifNode, fields: { mediaId: string; posterId: string; alt: string; width: number; height: number }): void {
  $setState(node, gifState, fields.mediaId);
  $setState(node, posterState, fields.posterId);
  $setState(node, gifAltState, fields.alt);
  $setState(node, gifWidthState, fields.width);
  $setState(node, gifHeightState, fields.height);
}
export function gifFields(node: LexicalNode): { mediaId: string; posterId: string; alt: string; width: number; height: number } {
  return {
    mediaId: $getState(node, gifState),
    posterId: $getState(node, posterState),
    alt: $getState(node, gifAltState),
    width: $getState(node, gifWidthState),
    height: $getState(node, gifHeightState),
  };
}
export function setGalleryItems(node: GalleryNode, items: { media_id: string; alt: string }[]): void {
  $setState(node, itemsState, JSON.stringify(items));
}
export function galleryItems(node: LexicalNode): { media_id: string; alt: string }[] {
  try {
    const parsed = JSON.parse($getState(node, itemsState) || "[]") as { media_id?: string; alt?: string }[];
    return parsed.filter((item) => typeof item.media_id === "string").map((item) => ({ media_id: item.media_id ?? "", alt: item.alt ?? "" }));
  } catch {
    return [];
  }
}
export function setTableRows(node: TableNode, rows: string[][]): void {
  $setState(node, rowsState, JSON.stringify(rows));
}
export function tableRows(node: LexicalNode): string[][] {
  try {
    const parsed = JSON.parse($getState(node, rowsState) || "[]") as unknown;
    if (!Array.isArray(parsed)) return [];
    return parsed.filter(Array.isArray).map((row) => row.map((cell) => String(cell)));
  } catch {
    return [];
  }
}
export function setCta(node: CtaNode, label: string, href: string): void {
  $setState(node, labelState, label);
  $setState(node, hrefState, href);
}
export function ctaFields(node: LexicalNode): { label: string; href: string } {
  return { label: $getState(node, labelState), href: $getState(node, hrefState) };
}

function paintPassport(host: HTMLElement, node: PassportNode): void {
  const sku = $getState(node, skuState) || queuedSku || host.dataset.sku || "";
  host.dataset.sku = sku;
  host.dataset.block = "passport";
  host.replaceChildren();
  if (!catalogCache.items) {
    const note = document.createElement("p");
    note.textContent = t("ed.loading-the-catalog");
    host.append(note, removeButton(node.getKey()));
    ensureCatalog(node.getKey(), sku);
    return;
  }
  fillPassport(host, sku, findProduct(catalogCache.items, sku), node.getKey());
}

function fillPassport(host: HTMLElement, sku: string, product: CatalogProduct | undefined, key: NodeKey): void {
  host.replaceChildren();
  if (!product) {
    const missing = document.createElement("p");
    missing.textContent = t("ed.this-sku-is-not-in-the-catalog");
    host.append(missing, removeButton(key));
    return;
  }
  if (product.bg_hex) host.style.setProperty("--gas", product.bg_hex);
  const photo = document.createElement("div");
  photo.className = "uad-pass__photo";
  const image = document.createElement("img");
  image.alt = product.name;
  image.src = photoUrl(product);
  image.loading = "lazy";
  photo.append(image);
  const body = document.createElement("div");
  const art = document.createElement("span");
  art.className = "uad-label";
  art.textContent = t("goods.sku", { sku });
  const name = document.createElement("div");
  name.className = "uad-pass__name";
  name.textContent = product.name;
  const list = document.createElement("dl");
  for (const [label, value] of specRows(product)) {
    const row = document.createElement("div");
    const term = document.createElement("dt");
    term.textContent = label;
    const detail = document.createElement("dd");
    detail.textContent = value;
    row.append(term, detail);
    list.append(row);
  }
  const price = document.createElement("p");
  price.className = "uad-pass__price";
  price.textContent = money(product.price);
  if (product.old_price) {
    const old = document.createElement("s");
    old.textContent = money(product.old_price);
    price.append(old);
  }
  body.append(art, name, list, price);
  host.append(photo, body, removeButton(key));
}

function paintCompare(host: HTMLElement, node: CompareNode): void {
  const skus = $getState(node, skusState).split(",").map((sku) => sku.trim()).filter(Boolean);
  host.dataset.skus = skus.join(",");
  host.dataset.block = "compare";
  host.replaceChildren();
  const note = document.createElement("p");
  note.textContent = t("ed.loading-the-catalog");
  host.append(note, removeButton(node.getKey()));
  void loadCatalog().then((items) => {
    const left = findProduct(items, skus[0] ?? "");
    const right = findProduct(items, skus[1] ?? "");
    host.replaceChildren();
    if (!left || !right) {
      const missing = document.createElement("p");
      missing.textContent = t("ed.one-of-the-skus-is-not-in-the-catalog");
      host.append(missing, removeButton(node.getKey()));
      return;
    }
    const table = document.createElement("div");
    table.className = "uad-compare__grid";
    const head = document.createElement("span");
    table.append(head);
    for (const product of [left, right]) {
      const cell = document.createElement("div");
      const image = document.createElement("img");
      image.alt = product.name;
      image.src = photoUrl(product);
      const name = document.createElement("b");
      name.textContent = product.name;
      cell.append(image, name);
      table.append(cell);
    }
    const leftRows = specRows(left);
    const rightRows = specRows(right);
    const labels = [...new Set([...leftRows.map(([label]) => label), ...rightRows.map(([label]) => label)])];
    for (const label of labels) {
      const leftValue = leftRows.find(([name]) => name === label)?.[1] ?? "";
      const rightValue = rightRows.find(([name]) => name === label)?.[1] ?? "";
      const term = document.createElement("span");
      term.textContent = label;
      const a = document.createElement("span");
      a.textContent = leftValue;
      const b = document.createElement("span");
      b.textContent = rightValue;
      if (leftValue !== rightValue) {
        a.dataset.diff = "true";
        b.dataset.diff = "true";
      }
      table.append(term, a, b);
    }
    host.append(table, removeButton(node.getKey()));
  }).catch(() => {
    host.replaceChildren();
    const error = document.createElement("p");
    error.textContent = t("ed.the-catalog-is-unavailable");
    host.append(error, removeButton(node.getKey()));
  });
}

function paintGif(figure: HTMLElement, node: GifNode): void {
  const fields = gifFields(node);
  figure.replaceChildren();
  figure.dataset.gif = fields.mediaId ? `/api/media/${fields.mediaId}` : "";
  const image = document.createElement("img");
  image.alt = fields.alt;
  image.width = fields.width || 640;
  image.height = fields.height || 360;
  image.decoding = "async";
  image.src = fields.posterId ? `/api/media/${fields.posterId}` : "";
  image.dataset.gif = figure.dataset.gif;
  const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  if (!reduced && image.dataset.gif) {
    const observer = new IntersectionObserver((entries) => {
      for (const entry of entries) {
        if (!entry.isIntersecting) continue;
        image.src = image.dataset.gif ?? image.src;
        observer.disconnect();
      }
    }, { rootMargin: "200px" });
    observer.observe(figure);
  }
  const tag = document.createElement("span");
  tag.className = "uad-gif__tag";
  tag.textContent = reduced ? t("ed.gif-still-frame") : "GIF";
  figure.append(image, tag, removeButton(node.getKey()));
}

function paintGallery(root: HTMLElement, node: GalleryNode): void {
  const items = galleryItems(node);
  root.dataset.cols = items.length > 4 ? "3" : "2";
  root.dataset.block = "gallery";
  root.replaceChildren();
  for (const item of items) {
    const figure = document.createElement("figure");
    const image = document.createElement("img");
    image.alt = item.alt;
    image.src = `/api/media/${item.media_id}`;
    image.loading = "lazy";
    if (!item.alt.trim()) {
      const hint = document.createElement("p");
      hint.className = "uad-alt-hint";
      hint.textContent = t("ed.no-photo-description");
      figure.append(image, hint);
    } else figure.append(image);
    root.append(figure);
  }
  root.append(removeButton(node.getKey()));
}

function paintTable(root: HTMLElement, node: TableNode): void {
  const key = node.getKey();
  const rows = tableRows(node);
  root.replaceChildren();
  const scroll = document.createElement("div");
  scroll.className = "uad-table__scroll";
  const table = document.createElement("table");
  rows.forEach((row, rowIndex) => {
    const tr = document.createElement("tr");
    row.forEach((cell, cellIndex) => {
      const td = document.createElement("td");
      const input = document.createElement("input");
      input.value = cell;
      input.setAttribute("aria-label", t("ed.cell", { n: rowIndex + 1, n2: cellIndex + 1 }));
      input.addEventListener("input", () => {
        editKeyedNode(key, (latest) => {
          if (latest.getType() !== "ua-table") return;
          const next = tableRows(latest);
          const line = next[rowIndex];
          if (!line) return;
          line[cellIndex] = input.value;
          setTableRows(latest as TableNode, next);
        });
      });
      td.append(input);
      tr.append(td);
    });
    table.append(tr);
  });
  scroll.append(table);
  const bar = document.createElement("div");
  bar.className = "uad-table__bar";
  const addRow = document.createElement("button");
  addRow.type = "button";
  addRow.textContent = t("ed.row");
  addRow.disabled = rows.length >= 30;
  addRow.addEventListener("click", () => {
    editKeyedNode(key, (latest) => {
      if (latest.getType() !== "ua-table") return;
      const next = tableRows(latest);
      if (next.length >= 30) return;
      const width = Math.max(1, next[0]?.length ?? 1);
      next.push(Array.from({ length: width }, () => ""));
      setTableRows(latest as TableNode, next);
    });
  });
  const addColumn = document.createElement("button");
  addColumn.type = "button";
  addColumn.textContent = t("ed.column");
  addColumn.disabled = (rows[0]?.length ?? 0) >= 6;
  addColumn.addEventListener("click", () => {
    editKeyedNode(key, (latest) => {
      if (latest.getType() !== "ua-table") return;
      const next = tableRows(latest);
      if ((next[0]?.length ?? 0) >= 6) return;
      for (const line of next) line.push("");
      setTableRows(latest as TableNode, next);
    });
  });
  bar.append(addRow, addColumn);
  root.append(scroll, bar, removeButton(key));
}

function paintCta(root: HTMLElement, node: CtaNode): void {
  const key = node.getKey();
  const fields = ctaFields(node);
  root.replaceChildren();
  const select = document.createElement("select");
  select.setAttribute("aria-label", t("ed.button-label"));
  for (const label of CTA_LABELS) {
    const option = document.createElement("option");
    option.value = label;
    option.textContent = label;
    if (label === fields.label) option.selected = true;
    select.append(option);
  }
  const href = document.createElement("input");
  href.value = fields.href || "/contacts";
  href.setAttribute("aria-label", t("ed.where-the-order-button-leads"));
  const button = document.createElement("a");
  button.href = href.value;
  button.textContent = select.value;
  select.addEventListener("change", () => {
    button.textContent = select.value;
    editKeyedNode(key, (latest) => { if (latest.getType() === "ua-cta") setCta(latest as CtaNode, select.value, href.value); });
  });
  href.addEventListener("input", () => {
    button.href = href.value;
    editKeyedNode(key, (latest) => { if (latest.getType() === "ua-cta") setCta(latest as CtaNode, select.value, href.value); });
  });
  root.append(select, href, button, removeButton(key));
}
