import "../workshop.css";
import { Api, fieldLabel, type CatalogChange, type CatalogListItem, type Session } from "../api.ts";
import { mountGauge } from "../gauge.ts";
import { loadCatalog, photoUrl, type CatalogProduct } from "./article-catalog.ts";
import { categoryTone, siteAsset } from "./site-assets.ts";
import { t, tn } from "../i18n.ts";
import { liveGapCodes } from "./gaps.ts";
import { brokenPhotos, onBrokenPhoto } from "./photo-load.ts";
import { openJournalOnNextVisit } from "./journal-flag.ts";
import { formatWhen, humanNumber, type DeskOrder } from "./orders-desk.ts";
import { currentOrders, oldestNew, onOrders, requestOrder } from "./orders-live.ts";
import { requestCategory } from "../chrome/intent.ts";
import { setBar } from "../chrome/bar.ts";
import { keepFitted, storeLabel } from "../theme/brand.ts";
import { posterEl } from "../theme/poster.ts";


export async function mountWorkshop(main: HTMLElement, nav: HTMLElement, api: Api, session: Session): Promise<void> {
  const conflict = main.querySelector(".conflict");
  for (const item of nav.querySelectorAll("button")) item.removeAttribute("aria-current");
  main.replaceChildren();
  if (conflict) main.append(conflict);
  const shop = document.createElement("div");
  shop.className = "shop";
  const hero = document.createElement("section");
  hero.className = "shop-hero ua-hero";
  const giant = document.createElement("p");
  giant.className = "ua-wordmark shop-hero__giant";
  giant.setAttribute("aria-hidden", "true");
  giant.setAttribute("data-ghost", "");
  giant.dataset.word = storeLabel();
  const heading = document.createElement("h1");
  heading.tabIndex = -1;
  const lead = document.createElement("p");
  lead.className = "shop-hero__lead";
  const cta = document.createElement("button");
  cta.type = "button";
  cta.className = "ua-btn ua-btn--accent ua-bar-dup shop-hero__cta";
  hero.append(giant, heading, lead, cta);
  const facts = document.createElement("ul");
  facts.className = "shop-facts";
  facts.setAttribute("aria-label", t("shop.facts"));
  shop.append(hero, facts);
  main.append(shop);
  keepFitted(giant, hero, (wide) => (wide
    ? { max: 520, min: 64, lines: 5, maxHeight: 470 }
    : { max: 200, min: 36, lines: 5, maxHeight: 300 }));

  const canOrders = session.capabilities.includes("orders.read");
  const paintHero = (orders: readonly DeskOrder[]) => {
    if (!hero.isConnected) return;
    const waiting = orders.filter((order) => order.phase === "placed");
    const oldest = oldestNew(orders);
    if (!canOrders) {
      heading.textContent = t("workshop.title");
      lead.textContent = t("shop.leadNoOrders");
      cta.hidden = true;
      setBar();
      return;
    }
    heading.textContent = waiting.length === 0 ? t("shop.noNew") : tn("shop.waiting", waiting.length);
    if (oldest) {
      lead.textContent = t("shop.oldest", {
        n: humanNumber(oldest),
        name: oldest.contact?.name || oldest.organization || t("orders.buyer"),
        when: formatWhen(oldest.submitted_at),
      });
      const label = t("shop.openOrder", { n: humanNumber(oldest) });
      const open = () => {
        requestOrder(oldest.id);
        openNav(nav, "orders");
      };
      cta.textContent = label;
      cta.onclick = open;
      setBar({ label, run: open });
    } else {
      lead.textContent = t("shop.calm");
      cta.textContent = t("shop.allOrders");
      cta.onclick = () => openNav(nav, "orders");
      setBar({ label: t("shop.allOrders"), run: () => openNav(nav, "orders") });
    }
    cta.hidden = false;
  };
  paintHero(currentOrders());
  const stop = onOrders((orders) => {
    if (!hero.isConnected) {
      stop();
      return;
    }
    paintHero(orders);
  });

  const manager = session.role === "manager" || session.role === "viewer" || session.role === "editor";
  const [items, reviews, changes, cards, drafts, photos, products] = await Promise.all([
    api.catalogItems().then((body) => body.items).catch(() => null),
    // Reviews exist only when the adapter offers moderation; the nav entry is the switch.
    nav.querySelector('[data-nav="moderation"]')
      ? api.moderationItems().then((body) => body.items.length).catch(() => null)
      : Promise.resolve(null),
    api.catalogChanges().then((body) => body.changes).catch(() => null),
    manager ? Promise.resolve(null) : api.editorCards().catch(() => null),
    manager ? Promise.resolve(null) : api.editorDrafts().catch(() => null),
    photoIndex(),
    loadCatalog().catch(() => [] as CatalogProduct[]),
  ]);
  if (!shop.isConnected) return;

  paintFacts(facts, items, reviews, photos, nav);
  if (items && items.length > 0) shop.append(collections(items, photos, products, nav));
  if (!manager && cards) {
    const sample = cards.cards.find((card) => card.sku === "03") ?? cards.cards[0];
    if (sample) shop.append(statement(sample.first_kb, cards.budget.good_kb, cards.budget.heavy_kb, () => openNav(nav, "editor")));
  }
  const work = document.createElement("section");
  work.className = "shop-sec shop-work";
  const workHead = document.createElement("div");
  workHead.className = "shop-sec__h";
  const workTitle = document.createElement("h2");
  workTitle.textContent = t("shop.work");
  workHead.append(workTitle);
  const grid = document.createElement("div");
  grid.className = "shop-work__grid";
  grid.append(editsPanel(changes, items, photos, nav));
  if (reviews !== null) grid.append(reviewPanel(reviews, nav));
  if (!manager && drafts) grid.append(draftPanel(drafts.drafts.length, samplePhoto(items, photos), () => openNav(nav, "editor")));
  work.append(workHead, grid);
  shop.append(work);
  paintCounts(nav, items, reviews, photos);
}

function paintFacts(
  host: HTMLElement,
  items: CatalogListItem[] | null,
  reviews: number | null,
  photos: Map<string, string>,
  nav: HTMLElement,
): void {
  host.replaceChildren();
  if (!items) {
    const fail = document.createElement("li");
    fail.textContent = t("workshop.err.list");
    host.append(fail);
    return;
  }
  const noPhoto = items.filter((item) => !resolvePhoto(item, photos));
  const noPrice = items.filter((item) => !(item.price > 0));
  const stale = items.filter((item) => item.poster_stale);
  const drifted = items.filter((item) => item.drift);
  const unseen = (): CatalogListItem[] => items.filter((item) => !resolvePhoto(item, photos) || brokenPhotos().has(item.sku));
  const fact = (count: number, label: string, bad: boolean, open: () => void): HTMLLIElement => {
    const row = document.createElement("li");
    const button = document.createElement("button");
    button.type = "button";
    button.className = `shop-fact${bad ? " is-bad" : ""}`;
    const num = document.createElement("b");
    num.textContent = String(count);
    button.append(num, document.createTextNode(` ${label}`));
    button.addEventListener("click", open);
    row.append(button);
    return row;
  };
  const photoFact = fact(noPhoto.length, t("shop.noPoster"), noPhoto.length > 0, () => openMatch(nav, unseen()));
  onBrokenPhoto(() => {
    const num = photoFact.querySelector("b");
    const count = unseen().length;
    if (num) num.textContent = String(count);
    photoFact.querySelector("button")?.classList.toggle("is-bad", count > 0);
  });
  host.append(
    fact(items.length, tn("shop.products", items.length), false, () => openNav(nav, "catalog")),
    photoFact,
    fact(noPrice.length, t("shop.noPrice"), noPrice.length > 0, () => openMatch(nav, noPrice)),
    fact(stale.length, t("shop.stale"), stale.length > 0, () => openMatch(nav, stale)),
    fact(drifted.length, t("shop.drift"), drifted.length > 0, () => openMatch(nav, drifted)),
  );
  if (reviews !== null) host.append(fact(reviews, t("shop.reviews"), reviews > 0, () => openNav(nav, "moderation")));
}

function collections(
  items: CatalogListItem[],
  photos: Map<string, string>,
  products: CatalogProduct[],
  nav: HTMLElement,
): HTMLElement {
  const section = document.createElement("section");
  section.className = "shop-sec";
  const head = document.createElement("div");
  head.className = "shop-sec__h";
  const title = document.createElement("h2");
  title.textContent = t("shop.collections");
  const open = document.createElement("button");
  open.type = "button";
  open.className = "shop-link";
  open.textContent = t("shop.openCatalog");
  open.addEventListener("click", () => openNav(nav, "catalog"));
  head.append(title, open);
  const grid = document.createElement("div");
  grid.className = "shop-colls";
  const byId = new Map(products.map((product) => [product.sku, product]));
  for (const group of groupItems(items)) {
    const category = group[0]?.gas || t("workshop.other");
    const ready = group.filter((item) => !item.poster_stale && !item.drift && liveGaps(item, resolvePhoto(item, photos)).length === 0).length;
    const card = document.createElement("button");
    card.type = "button";
    card.className = "shop-coll";
    const stale = group.filter((item) => item.poster_stale).length;
    const drift = group.filter((item) => item.drift).length;
    if (stale || drift) {
      const tag = document.createElement("span");
      tag.className = `shop-tag${stale ? "" : " is-drift"}`;
      tag.textContent = stale ? t("shop.tagStale", { n: stale }) : t("shop.tagDrift", { n: drift });
      card.append(tag, " ");
    }
    const shelf = document.createElement("span");
    shelf.className = "shop-coll__img";
    for (const item of group.slice(0, 3)) {
      const product = byId.get(item.sku);
      shelf.append(posterEl({
        sku: item.sku,
        name: item.name,
        category,
        bg: product?.bg_hex,
        photo: resolvePhoto(item, photos),
      }, storeLabel()));
    }
    const foot = document.createElement("span");
    foot.className = "shop-coll__b";
    const name = document.createElement("b");
    name.textContent = category;
    const count = document.createElement("span");
    count.textContent = t("shop.ready", { ready, n: group.length });
    foot.append(name, " ", count);
    card.append(shelf, foot);
    // The name starts with the words drawn on the card, in order (WCAG 2.5.3, found by the R8 full sweep).
    const shown = [card.querySelector(".shop-tag")?.textContent, category, count.textContent].filter(Boolean).join(" ");
    card.setAttribute("aria-label", t("shop.collLabel", { shown }));
    card.addEventListener("click", () => {
      requestCategory(category);
      openNav(nav, "catalog");
    });
    grid.append(card);
  }
  section.append(head, grid);
  return section;
}

function statement(kb: number, goodKb: number, heavyKb: number, open: () => void): HTMLElement {
  const block = document.createElement("section");
  block.className = "shop-stmt ua-on-dark";
  const text = document.createElement("div");
  const title = document.createElement("h2");
  title.textContent = t("workshop.speed");
  const note = document.createElement("p");
  note.textContent = t("workshop.speedNote");
  const go = document.createElement("button");
  go.type = "button";
  go.className = "shop-link shop-link--dark";
  go.textContent = t("shop.openEditor");
  go.addEventListener("click", open);
  text.append(title, note, go);
  const card = document.createElement("div");
  card.className = "shop-stmt__card";
  mountGauge(card, kb, goodKb, heavyKb);
  block.append(text, card);
  return block;
}

export function paintCounts(
  nav: HTMLElement,
  items: CatalogListItem[] | null,
  reviews: number | null,
  photos?: ReadonlyMap<string, string>,
): void {
  if (items) {
    const problems = items.filter((item) => liveGaps(item, resolvePhoto(item, photos)).length > 0).length;
    setCount(nav, "catalog", problems, "is-bad");
  }
  if (reviews !== null) setCount(nav, "moderation", reviews, "is-wait");
}

function setCount(nav: HTMLElement, title: string, count: number, kind: string): void {
  const button = [...nav.querySelectorAll("button")].find((item) => item.dataset.nav === title);
  const badge = button?.querySelector<HTMLElement>(".nav-count");
  if (!badge) return;
  if (count <= 0) {
    badge.hidden = true;
    return;
  }
  badge.hidden = false;
  badge.textContent = String(count);
  badge.className = `nav-count ${kind}`;
}

function openNav(nav: HTMLElement, title: string): void {
  const button = [...nav.querySelectorAll("button")].find((item) => item.dataset.nav === title);
  button?.click();
}

function openJournal(nav: HTMLElement): void {
  openJournalOnNextVisit();
  openNav(nav, "catalog");
}

function openSku(nav: HTMLElement, sku: string): void {
  openNav(nav, "catalog");
  const started = Date.now();
  const tick = () => {
    const row = document.getElementById(`good-${sku}`);
    if (row) {
      row.click();
      return;
    }
    if (Date.now() - started < 8000) window.setTimeout(tick, 50);
  };
  window.setTimeout(tick, 40);
}

function openMatch(nav: HTMLElement, matched: CatalogListItem[]): void {
  const sku = matched[0]?.sku;
  if (!sku) {
    openNav(nav, "catalog");
    return;
  }
  openSku(nav, sku);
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

function resolvePhoto(item: CatalogListItem, photos: ReadonlyMap<string, string> | undefined): string {
  const own = typeof item.photo === "string" ? siteAsset(item.photo) : "";
  if (own) return own;
  return photos?.get(item.sku) ?? "";
}

function liveGaps(item: CatalogListItem, photo: string): string[] {
  return liveGapCodes(item.gaps, photo, item.price);
}



function groupItems(items: CatalogListItem[]): CatalogListItem[][] {
  const groups = new Map<string, CatalogListItem[]>();
  for (const item of items) {
    const key = item.gas || t("workshop.other");
    const list = groups.get(key) ?? [];
    list.push(item);
    groups.set(key, list);
  }
  return [...groups.entries()]
    .sort((left, right) => left[0].localeCompare(right[0]))
    .map((entry) => entry[1]);
}


function samplePhoto(items: CatalogListItem[] | null, photos: Map<string, string>): string {
  if (!items) return "";
  for (const item of items) {
    const photo = resolvePhoto(item, photos);
    if (photo) return photo;
  }
  return "";
}

function reviewPanel(count: number, nav: HTMLElement): HTMLButtonElement {
  const tile = document.createElement("button");
  tile.type = "button";
  tile.className = `wh-panel wh-stat ${count === 0 ? "wh-ok" : "wh-attn"}`;
  const kicker = document.createElement("span");
  kicker.className = "wh-kicker";
  kicker.textContent = t("workshop.reviews");
  const num = document.createElement("b");
  num.className = "wh-num";
  num.textContent = String(count);
  const note = document.createElement("span");
  note.className = "wh-note";
  note.textContent = count === 0 ? t("workshop.queueEmpty") : t("workshop.awaiting");
  tile.append(kicker, num, note);
  tile.addEventListener("click", () => openNav(nav, "moderation"));
  return tile;
}

function draftPanel(count: number, photo: string, open: () => void): HTMLButtonElement {
  const tile = document.createElement("button");
  tile.type = "button";
  tile.className = `wh-panel wh-stat ${count === 0 ? "wh-ok" : "wh-attn"}`;
  const kicker = document.createElement("span");
  kicker.className = "wh-kicker";
  kicker.textContent = t("workshop.styleDrafts");
  const num = document.createElement("b");
  num.className = "wh-num";
  num.textContent = String(count);
  const note = document.createElement("span");
  note.className = "wh-note";
  note.textContent = count === 0 ? t("workshop.noStyleDrafts") : t("workshop.awaitingPublish");
  tile.append(kicker, num, note);
  if (count > 0 && photo) {
    const img = document.createElement("img");
    img.src = photo;
    img.alt = "";
    tile.append(img);
  }
  tile.addEventListener("click", open);
  return tile;
}

function editsPanel(
  changes: CatalogChange[] | null,
  items: CatalogListItem[] | null,
  photos: Map<string, string>,
  nav: HTMLElement,
): HTMLElement {
  const panel = document.createElement("section");
  panel.className = "wh-panel wh-edits";
  const open = document.createElement("button");
  open.type = "button";
  open.className = "wh-kicker";
  open.textContent = t("workshop.recent");
  open.addEventListener("click", () => openJournal(nav));
  panel.append(open);
  if (!changes || changes.length === 0) {
    const note = document.createElement("p");
    note.className = "wh-empty";
    note.textContent = changes ? t("workshop.noRecords") : t("workshop.err.journal");
    panel.append(note);
    return panel;
  }
  const list = document.createElement("div");
  list.className = "wh-edit-list";
  for (const change of changes.slice(0, 5)) list.append(editRow(change, items, photos, nav));
  panel.append(list);
  return panel;
}

function editRow(change: CatalogChange, items: CatalogListItem[] | null, photos: Map<string, string>, nav: HTMLElement): HTMLButtonElement {
  const row = document.createElement("button");
  row.type = "button";
  row.className = "wh-edit";
  const item = items?.find((entry) => entry.name === change.name);
  const photo = item ? resolvePhoto(item, photos) : "";
  const tone = categoryTone(item?.gas ?? "");
  const shot = document.createElement("span");
  shot.className = `wh-edit-shot ${tone}`;
  if (photo) {
    const img = document.createElement("img");
    img.src = photo;
    img.alt = "";
    shot.append(img);
  }
  const strip = document.createElement("i");
  strip.className = `wh-strip ${tone}`;
  shot.append(strip);
  const name = document.createElement("span");
  name.className = "wh-edit-name";
  name.textContent = change.name;
  const field = document.createElement("span");
  field.className = "wh-field";
  field.textContent = fieldLabel(change);
  const diff = document.createElement("span");
  diff.className = "wh-diff";
  const before = document.createElement("span");
  before.textContent = change.before;
  const after = document.createElement("span");
  after.textContent = change.after;
  diff.append(before, document.createTextNode(" → "), after);
  const time = document.createElement("time");
  time.textContent = formatWhen(change.at);
  row.append(shot, name, field, diff, time);
  row.addEventListener("click", () => openJournal(nav));
  return row;
}

