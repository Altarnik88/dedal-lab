import { t } from "../i18n.ts";
import { currencySymbol, formatMoney } from "../store.ts";
import { gapLabel, liveGapCodes } from "./gaps.ts";
import "../goods.css";
import { Api, ApiError, fieldLabel, type CatalogDraft, type CatalogItem, type CatalogListItem, type CatalogSpec, type Session } from "../api.ts";
import { loadCatalog, photoUrl, type CatalogProduct } from "./article-catalog.ts";
import { setBar } from "../chrome/bar.ts";
import { takeCategory } from "../chrome/intent.ts";
import { storeLabel } from "../theme/brand.ts";
import { posterColour, posterEl } from "../theme/poster.ts";
import { siteAsset } from "./site-assets.ts";
import { takeJournalOnOpen } from "./journal-flag.ts";
import { mountPhoto } from "./photo-load.ts";

export { openJournalOnNextVisit } from "./journal-flag.ts";

const SENTINEL = "UA_PRODUCTS_CHUNK_SENTINEL";
// Field ids are the adapter's; only generic ones are named here. The rest is decided from the value.
const LONG = new Set(["kit", "color", "maker", "material", "specs", "condition_display"]);
const NUMBER_WITH_UNIT = /^[-+]?\d[\d\s.,×x*/–-]*\s?[A-Za-z°%"]{0,4}$/;

/** Monospace for codes and numbers with a short unit (article, "1.4 m", "600 W"). */
export function isMonoSpec(spec: Pick<CatalogSpec, "field" | "numeric_for_drawing">, value: string): boolean {
  return Boolean(spec.numeric_for_drawing) || spec.field === "article" || NUMBER_WITH_UNIT.test(value.trim());
}

type Control = HTMLInputElement | HTMLTextAreaElement;

interface FieldRow {
  spec: CatalogSpec;
  control: Control | null;
  sourceInput: HTMLInputElement | null;
  sourceWrap: HTMLElement | null;
  toggle: HTMLButtonElement | null;
  error: HTMLParagraphElement;
  unlock: HTMLInputElement | null;
  baseline: string;
}

export async function mount(root: HTMLElement, api: Api, session: Session): Promise<void> {
  root.replaceChildren();
  root.dataset.chunk = SENTINEL;
  root.classList.add("is-bleed");
  const plate = document.createElement("div");
  plate.className = "goods-plate";
  const crumb = document.createElement("p");
  crumb.className = "goods-crumb";
  const home = document.createElement("button");
  home.type = "button";
  home.textContent = t("nav.shop");
  home.addEventListener("click", () => document.querySelector<HTMLButtonElement>('.top-link[data-top="shop"]')?.click());
  crumb.append(home, document.createTextNode(` / ${t("nav.catalog")}`));
  const plateRow = document.createElement("div");
  plateRow.className = "goods-plate__r";
  const plateText = document.createElement("div");
  const heading = document.createElement("h1");
  heading.textContent = t("nav.catalog");
  const lead = document.createElement("p");
  lead.textContent = t("goods.lead");
  plateText.append(heading, lead);
  const journal = button(t("goods.journal"), "quiet");
  journal.className = "ua-btn ua-btn--quiet ua-bar-dup";
  plateRow.append(plateText, journal);
  plate.append(crumb, plateRow);
  const tools = document.createElement("div");
  tools.className = "goods-tools";
  const swLabel = document.createElement("span");
  swLabel.className = "goods-tools__lbl";
  swLabel.id = "goods-sw-label";
  swLabel.textContent = t("goods.byColour");
  const categories = document.createElement("div");
  categories.className = "category-filters";
  categories.setAttribute("role", "group");
  categories.setAttribute("aria-labelledby", "goods-sw-label");
  const search = document.createElement("input");
  search.type = "search";
  search.className = "goods-search";
  search.placeholder = t("goods.search");
  search.setAttribute("aria-label", t("goods.search"));
  const count = document.createElement("span");
  count.className = "goods-count";
  count.setAttribute("aria-live", "polite");
  tools.append(swLabel, categories, search, count);
  let categoryFilter = takeCategory() ?? "";
  const host = document.createElement("div");
  host.className = "goods-host";
  const status = note();
  // The plate and its h1 are hidden while a card or the journal is open; screen readers still get the page heading.
  const pageTitle = document.createElement("h1");
  pageTitle.className = "ua-sr";
  pageTitle.textContent = t("nav.catalog");
  pageTitle.hidden = true;
  root.append(pageTitle, plate, tools, host, status);
  let items: CatalogListItem[] = [];
  let photos = new Map<string, string>();
  let products = new Map<string, CatalogProduct>();
  let mode: "list" | "card" | "journal" = "list";
  const publications = new Map<string, string>();
  const setMode = (next: "list" | "card" | "journal") => {
    mode = next;
    tools.hidden = next !== "list";
    plate.hidden = next !== "list";
    pageTitle.hidden = next === "list";
    host.dataset.mode = next;
    if (next !== "list") setBar();
  };
  const paint = () => {
    if (mode !== "list") return;
    count.textContent = t("goods.count", { n: renderList(host, items, photos, products, search.value, categoryFilter, openSku) });
    const next = items.find((item) => liveGaps(item, resolvePhoto(item, photos)).length > 0);
    // Journal is navigation, not the screen's action: it is the quiet secondary, and the primary exists only while a gap is waiting.
    const toJournal = { label: t("goods.journal"), run: () => journal.click() };
    if (next) setBar({ label: t("goods.nextGap"), run: () => openSku(next.sku) }, toJournal);
    else setBar(undefined, toJournal);
  };
  const openSku = (sku: string) => {
    window.scrollTo({ top: 0 });
    {
      setMode("card");
      void openCard(host, api, session, sku, status, () => {
        setMode("list");
        paint();
        setTimeout(() => host.querySelector<HTMLElement>(`#good-${sku}`)?.focus(), 50);
      }, async () => {
        items = (await api.catalogItems()).items;
      }, publications);
    }
  };
  search.addEventListener("input", paint);
  categories.addEventListener("click", (event) => {
    const target = event.target;
    if (!(target instanceof HTMLElement)) return;
    const chip = target.closest<HTMLButtonElement>("button[data-category]");
    if (!chip) return;
    categoryFilter = chip.dataset.category ?? "";
    for (const item of categories.querySelectorAll("button")) {
      item.classList.toggle("is-on", item === chip);
      item.setAttribute("aria-pressed", String(item === chip));
    }
    paint();
  });
  journal.addEventListener("click", () => {
    setMode("journal");
    void showJournal(host, api, items, status, () => {
      setMode("list");
      paint();
    });
  });
  await loadList();

  async function loadList(): Promise<void> {
    setBusy(host, true);
    host.replaceChildren(skeleton(), skeleton(), skeleton());
    try {
      const [listed, index, catalog] = await Promise.all([api.catalogItems(), photoIndex(), loadCatalog().catch(() => [] as CatalogProduct[])]);
      items = listed.items;
      photos = index;
      products = new Map(catalog.map((product) => [product.sku, product]));
      if (categoryFilter && !items.some((item) => item.gas === categoryFilter)) categoryFilter = "";
      fillCategories(categories, items, categoryFilter, products);
      setBusy(host, false);
      paint();
      if (takeJournalOnOpen()) {
        journal.click();
      }
    } catch {
      setBusy(host, false);
      host.replaceChildren();
      const fail = document.createElement("p");
      fail.className = "denied";
      fail.textContent = t("goods.unavailable");
      const retry = button(t("common.retry"), "quiet");
      retry.addEventListener("click", () => { void loadList(); });
      host.append(fail, retry);
    }
  }
}

/** Paints the poster grid and returns how many products it shows. */
function renderList(
  host: HTMLElement,
  items: CatalogListItem[],
  photos: ReadonlyMap<string, string>,
  products: ReadonlyMap<string, CatalogProduct>,
  query: string,
  gas: string,
  open: (sku: string) => void,
): number {
  host.replaceChildren();
  const needle = query.trim().toLowerCase();
  const filtered = Boolean(needle || gas);
  const shown = items.filter((item) => {
    if (gas && item.gas !== gas) return false;
    return !needle || item.name.toLowerCase().includes(needle) || item.sku.includes(needle);
  });
  if (shown.length === 0) {
    const empty = document.createElement("p");
    empty.className = "empty";
    if (!filtered) {
      empty.textContent = t("goods.empty");
      host.append(empty);
      return 0;
    }
    empty.textContent = needle ? t("goods.notFoundQuery", { query: query.trim() }) : t("common.nothingFound");
    const reset = button(t("goods.resetFilters"), "quiet");
    reset.addEventListener("click", () => {
      const root = host.parentElement;
      const search = root?.querySelector<HTMLInputElement>("input[type=search]");
      if (search) search.value = "";
      search?.dispatchEvent(new Event("input"));
      root?.querySelector<HTMLButtonElement>(".category-filters button[data-category='']")?.click();
    });
    host.append(empty, reset);
    return 0;
  }
  const list = document.createElement("div");
  list.className = "goods";
  for (const item of shown) list.append(posterCard(item, photos, products.get(item.sku), open));
  host.append(list);
  return shown.length;
}

function posterCard(
  item: CatalogListItem,
  photos: ReadonlyMap<string, string>,
  product: CatalogProduct | undefined,
  open: (sku: string) => void,
): HTMLElement {
  const photo = resolvePhoto(item, photos);
  const gaps = liveGaps(item, photo);
  const card = document.createElement("article");
  card.className = "good-slot pc";
  const media = document.createElement("div");
  media.className = "pc-m";
  const row = document.createElement("button");
  row.type = "button";
  row.className = "pc-img";
  row.id = `good-${item.sku}`;
  row.setAttribute("aria-label", item.name);
  row.dataset.edit = "true";
  row.dataset.label = t("goods.card");
  const poster = posterEl({ sku: item.sku, name: item.name, category: item.gas, bg: product?.bg_hex }, storeLabel());
  if (photo) {
    const shot = document.createElement("span");
    shot.className = "pc-shot";
    mountPhoto(shot, item.sku, photo, "good-miss");
    poster.append(shot);
  } else {
    const warn = document.createElement("span");
    warn.className = "good-miss";
    warn.textContent = t("goods.gap.photo");
    poster.append(warn);
  }
  row.append(poster);
  if (item.poster_stale || item.drift) {
    const tag = document.createElement("span");
    tag.className = `pc-tag${item.poster_stale ? "" : " is-drift"}`;
    tag.textContent = item.poster_stale ? t("goods.flag.stale") : t("goods.flag.drift");
    row.append(tag);
  }
  // The name holds the words drawn on the card ("No photo", "Poster out of date"), also when a
  // photo fails later and the note appears (WCAG 2.5.3, found by the R8 full axe sweep).
  const named = () => {
    const shown = [...row.querySelectorAll(".good-miss, .pc-tag")].map((node) => node.textContent?.trim() ?? "").filter(Boolean);
    row.setAttribute("aria-label", [item.name, ...shown].join(" "));
  };
  named();
  new MutationObserver(named).observe(row, { childList: true, subtree: true });
  if (gaps.length > 0) {
    const mark = document.createElement("i");
    mark.className = "good-gap";
    mark.setAttribute("aria-hidden", "true");
    row.append(mark);
  }
  const passId = `pass-${item.sku}`;
  const info = document.createElement("button");
  info.type = "button";
  info.className = "pc-i";
  info.textContent = "i";
  info.setAttribute("aria-expanded", "false");
  info.setAttribute("aria-controls", passId);
  info.setAttribute("aria-label", t("goods.passport", { name: item.name }));
  const pass = document.createElement("div");
  pass.className = "pc-pass";
  pass.id = passId;
  pass.inert = true;
  const kicker = document.createElement("p");
  kicker.className = "pc-pass__k";
  kicker.textContent = t("goods.passportTitle");
  const facts = document.createElement("dl");
  const rows: [string, string | undefined][] = [
    [t("goods.passport.sku"), item.sku],
    [t("goods.category"), item.gas],
    [t("goods.passport.state"), item.condition],
    [t("goods.passport.specs"), product?.subtext],
    [t("goods.passport.size"), product?.dimensions],
    [t("goods.passport.weight"), product?.weight_label],
    [t("goods.passport.colour"), product?.color],
  ];
  for (const [label, value] of rows) {
    if (!value) continue;
    const dt = document.createElement("dt");
    dt.textContent = label;
    const dd = document.createElement("dd");
    dd.textContent = value;
    facts.append(dt, dd);
  }
  pass.append(kicker, facts);
  const toggle = () => {
    const opened = !card.classList.contains("is-open");
    card.classList.toggle("is-open", opened);
    info.setAttribute("aria-expanded", String(opened));
    pass.inert = !opened;
  };
  info.addEventListener("click", toggle);
  // With editing off a click shows the passport, as a buyer would see it; links from the palette
  // and the shop screen (programmatic clicks) always open the card.
  row.addEventListener("click", (event) => {
    if (event.isTrusted && document.body.dataset.editing === "false") toggle();
    else open(item.sku);
  });
  media.append(row, info, pass);
  const body = document.createElement("div");
  body.className = "pc-b";
  const name = document.createElement("h2");
  name.textContent = item.name;
  const price = document.createElement("span");
  price.className = "pc-pr";
  price.textContent = formatPrice(item.price);
  body.append(name, price);
  if (product?.subtext) {
    const sub = document.createElement("p");
    sub.className = "pc-sub";
    sub.textContent = product.subtext;
    body.append(sub);
  }
  const meta = document.createElement("span");
  meta.className = "good-meta";
  meta.append(conditionChip(item.condition), fillMark(gaps));
  const flags = statusFlags(item);
  if (flags) meta.append(flags);
  body.append(meta);
  card.append(media, body);
  if (!photo) {
    const upload = document.createElement("button");
    upload.type = "button";
    upload.className = "good-upload";
    upload.textContent = t("goods.upload");
    upload.addEventListener("click", (event) => {
      event.stopPropagation();
      document.dispatchEvent(new CustomEvent("ua-open", { detail: "media" }));
    });
    body.append(upload);
  }
  return card;
}

async function photoIndex(): Promise<Map<string, string>> {
  const map = new Map<string, string>();
  const fill = (items: { sku: string; photos?: string[] }[]): void => {
    for (const product of items) {
      const url = photoUrl({ sku: product.sku, name: "", price: "", photos: product.photos });
      if (url) map.set(product.sku, url);
    }
  };
  try {
    fill(await loadCatalog());
    if (map.size > 0) return map;
  } catch {
/* Fall back to the public list below when the shared catalog cache did not open. */
  }
  for (let attempt = 0; attempt < 2; attempt += 1) {
    try {
      const response = await fetch("/api/catalog/products");
      if (!response.ok) throw new Error("catalog");
      const body = (await response.json()) as { items?: { sku: string; photos?: string[] }[] };
      fill(body.items ?? []);
      return map;
    } catch {
      if (attempt === 0) await new Promise((resolve) => window.setTimeout(resolve, 400));
    }
  }
  return map;
}

function resolvePhoto(item: CatalogListItem, photos: ReadonlyMap<string, string>): string {
  const own = typeof item.photo === "string" ? siteAsset(item.photo) : "";
  if (own) return own;
  return photos.get(item.sku) ?? "";
}

function liveGaps(item: CatalogListItem, photo: string): string[] {
  return liveGapCodes(item.gaps, photo, item.price);
}

function statusFlags(item: CatalogListItem): HTMLElement | null {
  const labels: { text: string; kind: string }[] = [];
  if (item.has_draft) labels.push({ text: t("goods.flag.draft"), kind: "is-draft" });
  if (item.drift) labels.push({ text: t("goods.flag.drift"), kind: "is-drift" });
  if (item.poster_stale) labels.push({ text: t("goods.flag.stale"), kind: "is-stale" });
  if (labels.length === 0) return null;
  const wrap = document.createElement("span");
  wrap.className = "good-flags";
  for (const label of labels) {
    const chip = document.createElement("span");
    chip.className = `good-flag ${label.kind}`;
    chip.textContent = label.text;
    wrap.append(chip);
  }
  return wrap;
}

// The last publication of this sku, unless it was itself a rollback. Keeps
// "Restore previous" after the owner leaves the card, reloads or opens the journal.
async function lastPublication(api: Api, sku: string): Promise<string> {
  try {
    const { changes } = await api.catalogChanges(sku);
    const last = changes[changes.length - 1];
    return last && last.source !== "rollback" && last.publication_id ? last.publication_id : "";
  } catch {
    return "";
  }
}

async function openCard(
  host: HTMLElement,
  api: Api,
  session: Session,
  sku: string,
  status: HTMLElement,
  back: () => void,
  reloadList: () => Promise<void>,
  publications: Map<string, string>,
): Promise<void> {
  setBusy(host, true);
  const publicationId =
    publications.get(sku) ??
    (session.capabilities.includes("catalog.rollback") ? await lastPublication(api, sku) : "");
  host.replaceChildren(skeleton(), skeleton(), skeleton());
  let card: CatalogItem;
  try {
    card = await api.catalogItem(sku);
  } catch {
    setBusy(host, false);
    host.replaceChildren();
    const fail = document.createElement("p");
    fail.className = "denied";
    fail.textContent = t("goods.cardUnavailable");
    const retry = button(t("common.retry"), "quiet");
    retry.addEventListener("click", () => { void openCard(host, api, session, sku, status, back, reloadList, publications); });
    host.append(fail, retry);
    return;
  }
  setBusy(host, false);
  host.replaceChildren();
  const sheet = document.createElement("div");
  sheet.className = "card-sheet";
  const backButton = document.createElement("button");
  backButton.type = "button";
  backButton.className = "back-link";
  backButton.textContent = t("pages.back");
  const title = document.createElement("h2");
  title.textContent = card.name;
  const poster = posterSrc(card);
  const posterImg = poster ? document.createElement("img") : null;
  if (posterImg && poster) {
    posterImg.className = "card-poster";
    posterImg.src = poster;
    posterImg.alt = card.name;
  }
  const meta = document.createElement("p");
  meta.className = "card-meta";
  const line = document.createElement("span");
  line.className = "card-meta-line";
  const metaText = document.createElement("span");
  const pub = document.createElement("span");
  pub.className = "pub-status";
  line.append(metaText, pub);
  const sourceLine = document.createElement("span");
  sourceLine.className = "card-source";
  const sharedSource = commonSource(card.specs);
  if (sharedSource) sourceLine.textContent = t("ed.source", { sharedSource });
  meta.append(line, sourceLine);
  const writeMeta = (revision: number, draft: boolean) => {
    const state = draft ? t("goods.flag.draft") : t("pub.live");
    metaText.textContent = t("ed.sku-rev", { sku: card.sku, revision, state });
  };
  writeMeta(card.revision, Boolean(card.draft));
  const owner = session.role === "owner";
  const priceRow = document.createElement("div");
  priceRow.className = "price-row";
  const priceLabel = document.createElement("span");
  priceLabel.className = "spec-label";
  priceLabel.textContent = t("ed.price");
  const priceRead = document.createElement("p");
  priceRead.className = "price";
  const priceInput = document.createElement("input");
  priceInput.className = "price";
  priceInput.inputMode = "numeric";
  priceInput.setAttribute("aria-label", t("ed.price"));
  const suffix = document.createElement("span");
  suffix.className = "price-suffix";
  suffix.textContent = currencySymbol();
  const priceBox = document.createElement("div");
  priceBox.className = "price-field";
  priceBox.append(priceInput, suffix);
  const initialPrice = priceDigits(shown(card.specs.find((spec) => spec.price), card.draft));
  priceRead.textContent = formatPrice(Number(initialPrice || priceNumber(card)));
  priceInput.value = groupDigits(initialPrice);
  if (!owner) priceInput.disabled = true;
  const fitPrice = () => {
    priceInput.style.width = `${Math.max(priceInput.value.length, 1) + 2}ch`;
  };
  priceInput.addEventListener("blur", () => {
    priceInput.value = groupDigits(priceInput.value.replace(/\D/g, ""));
    fitPrice();
  });
  priceInput.addEventListener("input", fitPrice);
  fitPrice();
  priceRow.append(priceLabel, owner ? priceBox : priceRead);
  // Struck previous price from the live catalog, shown as on the storefront. Read-only here.
  const oldDigits = priceDigits(shown(card.specs.find((spec) => spec.field === "old_price"), card.draft));
  if (oldDigits && Number(oldDigits) > Number(initialPrice || 0)) {
    const old = document.createElement("s");
    old.className = "price-old";
    old.title = t("ed.old-price");
    old.textContent = formatPrice(Number(oldDigits));
    const badge = document.createElement("span");
    badge.className = "price-badge";
    badge.textContent = `−${Math.round((1 - Number(initialPrice) / Number(oldDigits)) * 100)}%`;
    priceRow.append(old, badge);
  }
  const groups = document.createElement("div");
  groups.className = "specs";
  const rows: FieldRow[] = [];
  let groupName = "";
  let groupIndex = 0;
  const specs = card.specs.filter((spec) => !spec.price);
  // Valves and fittings (item_type accessory) are not main products.
  const accessory = shown(card.specs.find((spec) => spec.field === "item_type"), card.draft) === "accessory";
  const titleOf = (group: string) => {
    const title = groupTitle(group);
    return accessory && title === t("ed.product-specs") ? t("ed.specs") : title;
  };
  for (const spec of specs) {
    const title = titleOf(spec.group);
    if (title !== groupName) {
      groupName = title;
      groupIndex += 1;
      const head = document.createElement("h3");
      head.textContent = title;
      groups.append(head);
      const locked = specs.filter((item) => titleOf(item.group) === title && item.locked);
      if (!owner && locked.length > 0) {
        const flag = document.createElement("p");
        flag.className = "group-lock visually-hidden";
        flag.id = `lock-${groupIndex}`;
        flag.textContent = t("ed.read-only", { length: locked.length });
        groups.append(flag);
      }
    }
    const row = buildField(spec, card.draft, owner, groupIndex, sharedSource);
    rows.push(row);
    groups.append(row.element);
  }
  const save = button(t("pages.save"), "primary");
  const saved = note();
  sheet.append(backButton, ...(posterImg ? [posterImg] : []), title, meta, priceRow, groups, save, saved);
  if (publicationId) {
    const rollbackBtn = button(t("ed.restore-previous"), "quiet");
    rollbackBtn.addEventListener("click", () => {
      void rollback(api, publicationId, pub, rollbackBtn, async () => {
        publications.delete(sku);
        await reloadList();
        await openCard(host, api, session, sku, status, back, reloadList, publications);
      });
    });
    line.append(document.createTextNode(" "), rollbackBtn);
  }
  host.append(sheet);

  const priceBaseline = { digits: initialPrice };
  const dirty = () => rows.some((row) => current(row) !== row.baseline) || (owner && priceDigits(priceInput.value) !== priceBaseline.digits);
  const touch = () => {
    for (const row of rows) syncSource(row);
    const box = host.querySelector<HTMLElement>(".preview");
    if (!box) return;
    const publish = box.querySelector<HTMLButtonElement>(".publish");
    if (!dirty()) {
      box.classList.remove("is-stale");
      box.querySelector(".stale")?.remove();
      if (publish) publish.disabled = false;
      return;
    }
    box.classList.add("is-stale");
    let stale = box.querySelector(".stale");
    if (!stale) {
      stale = document.createElement("p");
      stale.className = "stale denied";
      box.prepend(stale);
    }
    stale.textContent = t("ed.the-comparison-is-stale-save-the-draft");
    if (publish) publish.disabled = true;
  };
  for (const row of rows) {
    row.control?.addEventListener("input", touch);
    row.sourceInput?.addEventListener("input", () => {
      row.error.hidden = true;
      row.sourceInput?.removeAttribute("aria-invalid");
      row.control?.removeAttribute("aria-invalid");
    });
  }
  priceInput.addEventListener("input", touch);
  backButton.addEventListener("click", () => {
    if (!dirty()) {
      back();
      return;
    }
    openConfirm(backButton, t("ed.there-are-unsaved-edits"), t("ed.leave-without-saving"), t("ed.leave"), back);
  });
  save.addEventListener("click", () => {
    void saveDraft(api, card, rows, priceInput, owner, priceBaseline, save, saved, async (draft) => {
      writeMeta(card.revision, true);
      await reloadList();
      await showPreview(host, api, draft.id, pub, async () => {
        const id = host.dataset.publication ?? "";
        if (id) publications.set(sku, id);
        await reloadList();
        await openCard(host, api, session, sku, status, back, reloadList, publications);
      });
    });
  });
  if (card.draft) void showPreview(host, api, card.draft.id, pub, async () => {
    const id = host.dataset.publication ?? "";
    if (id) publications.set(sku, id);
    await reloadList();
    await openCard(host, api, session, sku, status, back, reloadList, publications);
  });
}

function buildField(spec: CatalogSpec, draft: CatalogDraft | null, owner: boolean, groupIndex: number, sharedSource: string): FieldRow & { element: HTMLElement } {
  const element = document.createElement("div");
  element.className = "spec";
  const head = document.createElement("div");
  head.className = "spec-head";
  const label = document.createElement("span");
  label.className = "spec-label";
  label.id = `lab-${spec.field}`;
  label.textContent = fieldLabel(spec);
  head.append(label);
  const draftSource = String(draft?.fields[spec.field]?.source ?? "").trim();
  const ownSource = spec.source && spec.source !== sharedSource ? spec.source : "";
  const shownSource = draftSource || ownSource;
  if (shownSource) {
    const sourceText = document.createElement("span");
    sourceText.className = "spec-source";
    sourceText.textContent = shownSource;
    head.append(sourceText);
  }
  const value = shown(spec, draft);
  const lockedRead = spec.locked && !owner;
  let control: Control | null = null;
  const error = document.createElement("p");
  error.className = "field-error";
  error.id = `err-${spec.field}`;
  error.hidden = true;
  error.setAttribute("aria-live", "polite");
  if (lockedRead) {
    const read = document.createElement("p");
    read.className = isMonoSpec(spec, value) ? "spec-read mono" : "spec-read";
    read.textContent = value;
    read.setAttribute("aria-describedby", `lock-${groupIndex}`);
    element.append(head, read);
  } else {
    const long = LONG.has(spec.field) || value.length > 22;
    control = long ? document.createElement("textarea") : document.createElement("input");
    control.id = `spec-${spec.field}`;
    control.value = value;
    control.setAttribute("aria-labelledby", label.id);
    if (isMonoSpec(spec, value)) control.classList.add("mono");
    if (control instanceof HTMLTextAreaElement) {
      control.rows = 2;
      const fit = () => { control!.style.height = "auto"; control!.style.height = `${control!.scrollHeight}px`; };
      control.addEventListener("input", fit);
      queueMicrotask(fit);
    }
    element.append(head, control);
  }
  let sourceInput: HTMLInputElement | null = null;
  let sourceWrap: HTMLElement | null = null;
  let toggle: HTMLButtonElement | null = null;
  let unlock: HTMLInputElement | null = null;
  if (spec.tech && control) {
    toggle = document.createElement("button");
    toggle.type = "button";
    toggle.className = "icon-btn";
    toggle.setAttribute("aria-label", t("ed.source-2", { label: fieldLabel(spec) }));
    toggle.setAttribute("aria-expanded", "false");
    toggle.setAttribute("aria-controls", `src-${spec.field}`);
    toggle.append(icon("M4 2h5.5L13 5.5V14H4zM9.2 2.4V6H12.6"));
    toggle.hidden = true;
    head.append(toggle);
    sourceWrap = document.createElement("div");
    sourceWrap.id = `src-${spec.field}`;
    sourceWrap.hidden = true;
    const sourceLabel = document.createElement("label");
    sourceLabel.textContent = t("ed.edit-source");
    sourceInput = document.createElement("input");
    sourceInput.value = draft?.fields[spec.field]?.source ?? "";
    sourceLabel.append(sourceInput);
    sourceWrap.append(sourceLabel);
    element.append(sourceWrap);
    toggle.addEventListener("click", () => {
      const open = sourceWrap!.hidden;
      sourceWrap!.hidden = !open;
      toggle!.setAttribute("aria-expanded", open ? "true" : "false");
      if (open) sourceInput!.focus();
    });
  }
  if (spec.locked && owner && control) {
    const reason = document.createElement("label");
    reason.className = "unlock";
    reason.textContent = t("mod.reason");
    unlock = document.createElement("input");
    unlock.setAttribute("aria-label", t("ed.reason-for-unlocking"));
    reason.append(unlock);
    reason.hidden = true;
    element.append(reason);
  }
  if (sourceWrap) sourceWrap.after(error);
  else element.append(error);
  const baseline = value;
  return { spec, control, sourceInput, sourceWrap, toggle, error, unlock, baseline, element };
}

function syncSource(row: FieldRow): void {
  const changed = current(row) !== row.baseline;
  const reason = row.unlock?.closest("label");
  if (reason instanceof HTMLElement) reason.hidden = !changed;
  if (!row.sourceWrap || !row.toggle) return;
  row.toggle.hidden = !changed;
  if (!changed) {
    row.sourceWrap.hidden = true;
    row.toggle.setAttribute("aria-expanded", "false");
    return;
  }
  if (row.sourceWrap.hidden) {
    row.sourceWrap.hidden = false;
    row.toggle.setAttribute("aria-expanded", "true");
  }
}

function current(row: FieldRow): string {
  return row.control ? row.control.value : row.spec.value;
}

async function saveDraft(
  api: Api,
  card: CatalogItem,
  rows: FieldRow[],
  price: HTMLInputElement,
  owner: boolean,
  priceBaseline: { digits: string },
  save: HTMLButtonElement,
  saved: HTMLElement,
  after: (draft: CatalogDraft) => Promise<void>,
): Promise<void> {
  const fields: Record<string, { value: unknown; source?: string; unlock_reason?: string }> = {};
  let invalid: FieldRow | null = null;
  for (const row of rows) {
    row.error.hidden = true;
    row.control?.removeAttribute("aria-invalid");
    row.sourceInput?.removeAttribute("aria-invalid");
    if (!row.control || current(row) === row.baseline) continue;
    const edit: { value: string; source?: string; unlock_reason?: string } = { value: current(row) };
    if (row.spec.tech) {
      const source = row.sourceInput?.value.trim() ?? "";
      if (!source) {
        invalid = invalid ?? row;
        markSourceMissing(row);
        continue;
      }
      edit.source = source;
    }
    if (row.spec.locked) {
      const reason = row.unlock?.value.trim() ?? "";
      if (!reason) {
        invalid = invalid ?? row;
        row.error.hidden = false;
        row.error.textContent = t("ed.a-reason-is-required");
        row.control.setAttribute("aria-invalid", "true");
        continue;
      }
      edit.unlock_reason = reason;
    }
    fields[row.spec.field] = edit;
  }
  const digits = priceDigits(price.value);
  if (owner && digits && digits !== priceBaseline.digits) fields.price = { value: Number(digits) };
  if (invalid) {
    (invalid.sourceInput ?? invalid.control)?.focus();
    return;
  }
  if (Object.keys(fields).length === 0) {
    saved.textContent = t("ed.no-changes");
    return;
  }
  const body = { base_revision: card.revision, fields };
  const send = async () => api.saveCatalogDraft(card.sku, body);
  save.disabled = true;
  const previous = save.textContent;
  save.textContent = t("ed.saving");
  try {
    const draft = await send();
    for (const row of rows) {
      row.baseline = current(row);
      syncSource(row);
    }
    if (digits) priceBaseline.digits = digits;
    saved.textContent = t("ed.draft-saved-rev", { revision: card.revision });
    await after(draft);
  } catch (reason) {
    if (codeOf(reason) === "reauth_required") {
      openStepUp(save, t("orders.confirmTitle"), async (code) => {
        await api.staffStepUpTotp(code);
        const draft = await send();
        for (const row of rows) {
          row.baseline = current(row);
          syncSource(row);
        }
        if (digits) priceBaseline.digits = digits;
        saved.textContent = t("ed.draft-saved-rev", { revision: card.revision });
        await after(draft);
      });
      return;
    }
    if (codeOf(reason) === "source_required") {
      const row = rows.find((item) => item.spec.tech && item.control && current(item) !== item.baseline && !(item.sourceInput?.value.trim()));
      if (row) markSourceMissing(row);
      return;
    }
    saved.textContent = t("ed.not-saved-2");
  } finally {
    save.disabled = false;
    save.textContent = previous;
  }
}

async function showPreview(
  host: HTMLElement,
  api: Api,
  draftId: string,
  pub: HTMLElement,
  onLive: () => Promise<void>,
): Promise<void> {
  const preview = await api.catalogPreview(draftId);
  host.dataset.draft = draftId;
  const box = document.createElement("section");
  box.className = "preview";
  const title = document.createElement("h3");
  title.textContent = t("ed.before-after");
  const table = document.createElement("div");
  table.className = "diff";
  for (const row of preview.rows) {
    const line = document.createElement("p");
    line.textContent = `${fieldLabel(row)}: ${row.before} → ${row.after}`;
    table.append(line);
  }
  if (preview.rows.length === 0) {
    const line = document.createElement("p");
    line.textContent = t("ed.no-changes");
    table.append(line);
  }
  const pages = pageLinks(preview.pages);
  const publish = button(t("pages.publish"), "form");
  publish.classList.add("publish");
  publish.addEventListener("click", () => {
    void publishDraft(host, api, draftId, pub, publish, onLive);
  });
  box.append(title, table, pages, publish);
  host.querySelector(".preview")?.remove();
  host.querySelector(".card-sheet")?.append(box);
}

async function publishDraft(
  host: HTMLElement,
  api: Api,
  draftId: string,
  pub: HTMLElement,
  publish: HTMLButtonElement,
  onLive: () => Promise<void>,
): Promise<void> {
  const run = async () => {
    publish.disabled = true;
    const created = await api.publishCatalog([draftId]);
    host.dataset.publication = created.publication_id;
    const live = await poll(api, created.publication_id, pub);
    if (live) {
      publish.remove();
      await onLive();
    }
  };
  try {
    await run();
  } catch (reason) {
    publish.disabled = false;
    if (codeOf(reason) === "reauth_required") {
      openStepUp(publish, t("pages.publish"), async (code) => {
        await api.staffStepUpTotp(code);
        await run();
      });
      return;
    }
    pub.textContent = t("ed.publication-did-not-start");
  }
}

async function poll(api: Api, id: string, pub: HTMLElement): Promise<boolean> {
  let last = "queued";
  for (let attempt = 0; attempt < 40; attempt += 1) {
    const publication = await api.catalogPublication(id);
    last = publication.status;
    pub.replaceChildren(dot(last), document.createTextNode(` ${labelStatus(last)}`));
    if (last === "live" || last === "failed" || last === "rolled_back") return last === "live";
    await new Promise((resolve) => setTimeout(resolve, 500));
  }
  pub.textContent = labelStatus(last);
  return false;
}

async function rollback(
  api: Api,
  id: string,
  pub: HTMLElement,
  opener: HTMLButtonElement,
  onLive: () => Promise<void>,
): Promise<void> {
  const run = async () => {
    const created = await api.rollbackCatalog(id);
    const live = await poll(api, created.publication_id, pub);
    if (live) await onLive();
  };
  try {
    await run();
  } catch (reason) {
    if (codeOf(reason) === "reauth_required") {
      openStepUp(opener, t("ed.restore-previous"), async (code) => {
        await api.staffStepUpTotp(code);
        await run();
      });
      return;
    }
    pub.textContent = t("ed.rollback-failed");
  }
}

async function showJournal(
  host: HTMLElement,
  api: Api,
  items: CatalogListItem[],
  status: HTMLElement,
  back: () => void,
): Promise<void> {
  host.replaceChildren();
  const backButton = document.createElement("button");
  backButton.type = "button";
  backButton.className = "back-link";
  backButton.textContent = t("pages.back");
  backButton.addEventListener("click", back);
  const title = document.createElement("h2");
  title.textContent = t("goods.journal");
  const filter = document.createElement("select");
  filter.setAttribute("aria-label", t("ed.product"));
  const any = document.createElement("option");
  any.value = "";
  any.textContent = t("ed.all-products");
  filter.append(any);
  for (const item of items) {
    const option = document.createElement("option");
    option.value = item.sku;
    option.textContent = item.name;
    filter.append(option);
  }
  const list = document.createElement("div");
  const exportMd = button(t("ed.download-entries"), "quiet");
  const weakened = document.createElement("section");
  const render = async () => {
    const body = await api.catalogChanges(filter.value);
    list.replaceChildren();
    if (body.changes.length === 0) {
      const none = document.createElement("p");
      none.className = "empty";
      none.textContent = t("ed.no-entries-yet-product-edits-appear-here");
      list.append(none);
    }
    const weak: string[] = [];
    for (const change of body.changes) {
      const line = document.createElement("p");
      line.textContent = `${change.name}. ${fieldLabel(change)}: ${change.before} → ${change.after}`;
      list.append(line);
      if (change.after.trim() === "" || change.after.length < change.before.length) weak.push(line.textContent ?? "");
    }
    weakened.replaceChildren();
    const head = document.createElement("h3");
    head.textContent = t("ed.removed-or-weakened");
    weakened.append(head);
    if (weak.length === 0) {
      const empty = document.createElement("p");
      empty.className = "empty";
      empty.textContent = t("ed.no-such-edits");
      weakened.append(empty);
    } else {
      for (const line of weak) {
        const row = document.createElement("p");
        row.textContent = line;
        weakened.append(row);
      }
    }
  };
  filter.addEventListener("change", () => { void render(); });
  exportMd.addEventListener("click", () => {
    void api.catalogChangesMarkdown(filter.value).then((markdown) => {
      const blob = new Blob([markdown], { type: "text/markdown" });
      const link = document.createElement("a");
      link.href = URL.createObjectURL(blob);
      link.download = "zhurnal.md";
      link.click();
      URL.revokeObjectURL(link.href);
    }).catch(() => { status.textContent = t("ed.export-is-unavailable"); });
  });
  host.append(backButton, title, filter, exportMd, list, weakened);
  await render();
}

function openStepUp(opener: HTMLElement, title: string, action: (code: string) => Promise<void>): void {
  openLayer(opener, title, (drawer, close) => {
    const field = labeled(t("auth.totp"), "");
    field.input.inputMode = "numeric";
    field.input.autocomplete = "one-time-code";
    field.input.maxLength = 6;
    const submit = button(t("auth.confirm"), "form");
    const cancel = button(t("shell.close"), "quiet");
    const error = note();
    error.className = "denied";
    error.hidden = true;
    cancel.addEventListener("click", close);
    submit.addEventListener("click", () => {
      void action(field.input.value).then(close).catch(() => {
        error.hidden = false;
        error.textContent = t("login.demo.rejected");
      });
    });
    drawer.append(field.label, submit, cancel, error);
    field.input.focus();
  });
}

function openConfirm(opener: HTMLElement, title: string, text: string, confirm: string, action: () => void): void {
  openLayer(opener, title, (drawer, close) => {
    const copy = document.createElement("p");
    copy.textContent = text;
    const leave = button(confirm, "primary");
    const stay = button(t("ed.stay"), "quiet");
    stay.addEventListener("click", close);
    leave.addEventListener("click", () => { close(); action(); });
    drawer.append(copy, leave, stay);
    stay.focus();
  });
}

function openLayer(opener: HTMLElement, title: string, fill: (drawer: HTMLElement, close: () => void) => void): void {
  document.querySelector(".scrim")?.remove();
  const desk = document.querySelector(".desk");
  const scrim = document.createElement("div");
  scrim.className = "scrim";
  const drawer = document.createElement("aside");
  drawer.className = "drawer";
  drawer.setAttribute("role", "dialog");
  drawer.setAttribute("aria-modal", "true");
  const heading = document.createElement("h2");
  heading.id = "sheet-title";
  heading.textContent = title;
  drawer.setAttribute("aria-labelledby", heading.id);
  drawer.append(heading);
  scrim.append(drawer);
  document.body.append(scrim);
  desk?.setAttribute("inert", "");
  const close = () => {
    document.removeEventListener("keydown", onKey);
    scrim.remove();
    desk?.removeAttribute("inert");
    opener.focus();
  };
  const onKey = (event: KeyboardEvent) => {
    if (event.key === "Escape") {
      event.preventDefault();
      close();
      return;
    }
    if (event.key !== "Tab") return;
    const items = [...drawer.querySelectorAll<HTMLElement>("button, input, textarea")].filter((el) => !el.hidden && el.tabIndex !== -1);
    const first = items[0];
    const last = items[items.length - 1];
    if (!first || !last) return;
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  };
  document.addEventListener("keydown", onKey);
  fill(drawer, close);
}

function shown(spec: CatalogSpec | undefined, draft: CatalogDraft | null): string {
  if (!spec) return "";
  const edit = draft?.fields[spec.field];
  if (!edit) return spec.value;
  if (spec.price && typeof edit.value === "number") return formatPrice(edit.value);
  return edit.value === undefined || edit.value === null ? spec.value : String(edit.value);
}

function posterSrc(card: CatalogItem): string {
  const first = card.item?.photos?.[0];
  return typeof first === "string" ? siteAsset(first) : "";
}


function conditionChip(value: string): HTMLElement {
  const chip = document.createElement("span");
  const fresh = /\u043d\u043e\u0432|new/i.test(value);
  chip.className = `cond-chip ${fresh ? "is-new" : "is-used"}`;
  chip.textContent = value || (fresh ? t("goods.cond.new") : t("goods.cond.used"));
  return chip;
}


function fillMark(gaps: string[]): HTMLElement {
  const mark = document.createElement("span");
  if (gaps.length === 0) {
    mark.className = "fill-mark is-ok";
    mark.textContent = t("goods.filled");
    return mark;
  }
  const bad = gaps.some((gap) => gap === "no_photo" || gap === "no_price");
  mark.className = `fill-mark ${bad ? "is-bad" : "is-wait"}`;
  mark.textContent = gaps.map(gapLabel).join(", ");
  return mark;
}

function fillCategories(host: HTMLElement, items: CatalogListItem[], current: string, products: ReadonlyMap<string, CatalogProduct>): void {
  host.replaceChildren();
  const names = ["", ...new Set(items.map((item) => item.gas).filter(Boolean))];
  for (const name of names) {
    const chip = document.createElement("button");
    chip.type = "button";
    chip.dataset.category = name;
    chip.className = "goods-sw";
    chip.setAttribute("aria-pressed", String(name === current));
    if (name === current) chip.classList.add("is-on");
    if (!name) chip.textContent = t("goods.all");
    else {
      // The swatch is the poster colour of the first product in the category, as on the storefront.
      const first = items.find((item) => item.gas === name);
      const swatch = document.createElement("i");
      const colour = posterColour(first ? products.get(first.sku)?.bg_hex : undefined);
      if (colour) swatch.style.setProperty("--c", colour);
      chip.append(swatch, document.createTextNode(name));
    }
    host.append(chip);
  }
  if (![...host.querySelectorAll("button")].some((button) => button.classList.contains("is-on"))) {
    const first = host.querySelector("button");
    first?.classList.add("is-on");
    first?.setAttribute("aria-pressed", "true");
  }
}

function setBusy(host: HTMLElement, busy: boolean): void {
  if (busy) host.setAttribute("aria-busy", "true");
  else host.removeAttribute("aria-busy");
}

function skeleton(): HTMLElement {
  const line = document.createElement("div");
  line.className = "skeleton";
  return line;
}

function button(text: string, kind: string): HTMLButtonElement {
  const element = document.createElement("button");
  element.type = "button";
  element.className = kind;
  element.textContent = text;
  return element;
}

function labeled(text: string, value: string): { label: HTMLLabelElement; input: HTMLInputElement } {
  const label = document.createElement("label");
  const caption = document.createElement("span");
  caption.textContent = text;
  const input = document.createElement("input");
  input.value = value;
  label.append(caption, input);
  return { label, input };
}

function note(): HTMLParagraphElement {
  const element = document.createElement("p");
  element.className = "ua-status";
  element.setAttribute("role", "status");
  return element;
}

function dot(status: string): HTMLElement {
  const mark = document.createElement("span");
  mark.className = status === "failed" ? "dot bad" : status === "live" || status === "rolled_back" ? "dot ok" : "dot";
  return mark;
}

function labelStatus(status: string): string {
  if (status === "queued") return t("pub.queued");
  if (status === "running") return t("pub.running");
  if (status === "verified") return t("pub.verified");
  if (status === "live") return t("pub.live");
  if (status === "failed") return t("pub.failed");
  if (status === "rolled_back") return t("pub.rolledBack");
  return status;
}

function formatPrice(price: number): string {
  return formatMoney(Math.trunc(price));
}

function groupDigits(digits: string): string {
  return digits.replace(/\B(?=(\d{3})+(?!\d))/g, " ");
}

function priceDigits(value: string): string {
  return value.replace(/\D/g, "");
}

function priceNumber(card: CatalogItem): number {
  const spec = card.specs.find((item) => item.price);
  return Number(priceDigits(spec?.value ?? "") || 0);
}

function codeOf(reason: unknown): string {
  if (!(reason instanceof ApiError) || !reason.payload || typeof reason.payload !== "object" || !("code" in reason.payload)) return "";
  return String((reason.payload as { code?: string }).code ?? "");
}

function groupTitle(group: string): string {
  if (group === "price") return t("goods.group.price");
  if (group === "main") return t("goods.group.main");
  if (group === "specs") return t("ed.specs");
  if (group === "card" || group === "drawing") return t("ed.product-specs");
  return group;
}

function commonSource(specs: CatalogSpec[]): string {
  const counts = new Map<string, number>();
  for (const spec of specs) {
    if (!spec.source) continue;
    counts.set(spec.source, (counts.get(spec.source) ?? 0) + 1);
  }
  let best = "";
  let count = 0;
  for (const [source, seen] of counts) {
    if (seen > count) {
      best = source;
      count = seen;
    }
  }
  return best;
}

function markSourceMissing(row: FieldRow): void {
  row.error.hidden = false;
  row.error.textContent = t("goods.sourceRequired");
  if (row.sourceWrap) row.sourceWrap.hidden = false;
  if (row.toggle) {
    row.toggle.hidden = false;
    row.toggle.setAttribute("aria-expanded", "true");
  }
  row.control?.removeAttribute("aria-invalid");
  row.control?.removeAttribute("aria-describedby");
  const target = row.sourceInput ?? row.control;
  if (!target) return;
  target.setAttribute("aria-invalid", "true");
  target.setAttribute("aria-describedby", row.error.id);
}

function pageLinks(pages: string[]): HTMLParagraphElement {
  const line = document.createElement("p");
  line.className = "meta";
  const visible = pages.filter((page) => page.startsWith("/") || page.startsWith("http"));
  visible.forEach((page, index) => {
    if (index > 0) line.append(document.createTextNode(" · "));
    const link = document.createElement("a");
    link.href = page;
    link.target = "_blank";
    link.rel = "noreferrer";
    if (page.includes("/en/")) link.textContent = "EN";
    else if (/compare|sravn/i.test(page)) link.textContent = t("goods.link.compare");
    else link.textContent = t("goods.link.card");
    line.append(link);
  });
  return line;
}

function icon(path: string): SVGSVGElement {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("width", "16");
  svg.setAttribute("height", "16");
  svg.setAttribute("aria-hidden", "true");
  const shape = document.createElementNS("http://www.w3.org/2000/svg", "path");
  shape.setAttribute("d", path);
  shape.setAttribute("fill", "none");
  shape.setAttribute("stroke", "currentColor");
  shape.setAttribute("stroke-width", "1.5");
  svg.append(shape);
  return svg;
}
