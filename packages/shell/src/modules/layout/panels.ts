// Guard cards, history list and releases list of the layout editor (ux-spec §5, §6).
import { t, type MessageKey } from "../../i18n.ts";
import type { LayoutHistoryRow, LayoutRelease } from "../../api.ts";
import type { Finding, Fix } from "./guard.ts";

const LEVEL_KEY: Record<Finding["level"], MessageKey> = { error: "ed.guard-error", warning: "ed.guard-warning", note: "ed.guard-note" };

export function fixLabel(fix: Fix): string {
  if (fix.ink) return t("ed.fix-ink");
  if (fix.label === "show") return t("ed.fix-show");
  if (fix.label.startsWith("type ")) return t("ed.fix-type", { step: fix.label.slice(5) });
  if (fix.label.startsWith("title ")) return t("ed.fix-title", { step: fix.label.slice(6) });
  if (fix.label.startsWith("aspect ")) return t("ed.fix-aspect", { aspect: fix.label.slice(7) });
  if (fix.label === "split") return t("ed.fix-split");
  if (fix.label === "stack") return t("ed.fix-stack");
  if (fix.label === "reset-slot") return t("ed.fix-reset-slot");
  if (fix.label === "columns") return t("ed.fix-columns");
  if (fix.label === "sticky-off") return t("ed.fix-sticky-off");
  if (fix.label === "measure") return t("ed.fix-measure");
  if (fix.label === "scrim-auto") return t("ed.fix-scrim-auto");
  if (fix.label === "one-column") return t("ed.fix-one-column");
  if (fix.label === "wrap-none") return t("ed.fix-wrap-none");
  return t("ed.fix-motion-none");
}

const NODE_KEY: Record<string, MessageKey> = { page: "ed.page", "pdp.hero": "ed.section", "pdp.gallery": "ed.photo", "pdp.title": "pages.field.title", "pdp.desc": "ed.description", "pdp.buy": "ed.button", "pdp.specs": "ed.specs", "pdp.price": "ed.price", "pdp.info": "ed.slot-info", "site.header": "ed.header" };

let names: ((node: string) => string) | null = null;

/** The Journal editor names its blocks ("Text run · Short days change..."); null resets. */
export function setNodeNames(resolve: ((node: string) => string) | null): void {
  names = resolve;
}

/** The owner's word for a slot ("Photo"), or the block's name in the Journal; never a raw id when a name exists. */
export function nodeLabel(node: string): string {
  const key = NODE_KEY[node];
  return key ? t(key) : names ? names(node) : node;
}

/** A card for one width, or for both (width 0) when the same check fails at 1440 and 390 (m-5). */
export function findingTitle(item: Finding): string {
  const where = item.width === 0 ? t("ed.guard-both") : t("ed.guard-at", { width: item.width >= 768 ? 1440 : 390 });
  const of = item.item ? ` · ${item.item}` : "";
  return `${t(LEVEL_KEY[item.level])} · ${t(`ed.guard-${item.code}` as MessageKey)} · ${where}${of}`;
}

/** Joins findings with the same level, code and slot at both widths into one card; the details keep their width. */
export function mergeWidths(list: readonly Finding[]): Finding[] {
  const out: Finding[] = [];
  for (const item of list) {
    const twin = out.find((seen) => seen.level === item.level && seen.code === item.code && seen.node === item.node && seen.item === item.item && seen.width !== item.width && seen.width !== 0);
    if (!twin) { out.push({ ...item }); continue; }
    const first = twin.width >= 768 ? twin : item;
    const second = first === twin ? item : twin;
    Object.assign(twin, { width: 0, detail: `1440: ${first.detail}; 390: ${second.detail}`, fixes: [...twin.fixes, ...item.fixes.filter((fix) => !twin.fixes.some((have) => have.label === fix.label))] });
  }
  return out;
}

const ICON: Record<Finding["level"], string> = {
  error: '<circle cx="8" cy="8" r="7" fill="none" stroke="currentColor" stroke-width="1.5"/><rect x="7.25" y="3.5" width="1.5" height="6" fill="currentColor"/><rect x="7.25" y="11" width="1.5" height="1.5" fill="currentColor"/>',
  warning: '<path d="M8 1.5 15 14.5H1Z" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linejoin="miter"/><rect x="7.25" y="5.5" width="1.5" height="4.5" fill="currentColor"/><rect x="7.25" y="11.25" width="1.5" height="1.5" fill="currentColor"/>',
  note: '<circle cx="8" cy="8" r="7" fill="none" stroke="currentColor" stroke-width="1.5"/><rect x="7.25" y="3.5" width="1.5" height="1.5" fill="currentColor"/><rect x="7.25" y="6.5" width="1.5" height="6" fill="currentColor"/>',
};

/** Error (red 1px frame, blocks publish), warning, note: icon and level word, "Show" as a link on the title row, 0-2 fixes in one button family. */
export function guardCard(item: Finding, apply: (fix: Fix) => void, reveal: (() => void) | null): HTMLElement {
  const card = document.createElement("div");
  card.className = "ed-guard";
  card.dataset.level = item.level;
  card.dataset.code = item.code;
  card.setAttribute("role", "note");
  const top = document.createElement("div");
  top.className = "ed-guard-head";
  const icon = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  icon.setAttribute("viewBox", "0 0 16 16");
  icon.setAttribute("width", "16");
  icon.setAttribute("height", "16");
  icon.setAttribute("aria-hidden", "true");
  icon.classList.add("ed-guard-icon");
  icon.innerHTML = ICON[item.level];
  const head = document.createElement("b");
  head.textContent = findingTitle(item);
  top.append(icon, head);
  if (reveal) {
    const show = document.createElement("button");
    show.type = "button";
    show.className = "ed-guard-show";
    show.textContent = t("ed.guard-show");
    show.addEventListener("click", reveal);
    top.append(show);
  }
  const body = document.createElement("p");
  body.textContent = `${nodeLabel(item.node)} · ${item.detail}`;
  card.append(top, body);
  const row = document.createElement("div");
  row.className = "ed-guard-fixes";
  item.fixes.slice(0, 2).forEach((fix, index) => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = index === 0 ? "ua-btn ua-btn--quiet ua-btn--sm" : "ua-btn ua-btn--secondary ua-btn--sm";
    button.dataset.fix = fix.label;
    button.textContent = fixLabel(fix);
    button.addEventListener("click", () => apply(fix));
    row.append(button);
  });
  if (row.childElementCount) card.append(row);
  return card;
}

function when(at: number | string): string {
  const date = typeof at === "number" ? new Date(at) : new Date(at);
  return Number.isNaN(date.getTime()) ? "" : date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

/** Newest first: done, current ("Now"), undone (struck, "Restore"), "Live" on the published step, then the start. */
export function historyList(rows: readonly LayoutHistoryRow[], go: (id: number) => void, liveNumber: number | null): HTMLElement {
  const list = document.createElement("ol");
  list.className = "ed-hist";
  const anyCurrent = rows.some((row) => row.current);
  const entry = (label: string, meta: string, state: "done" | "current" | "undone", id: number, live: boolean) => {
    const item = document.createElement("li");
    item.dataset.state = state;
    const name = document.createElement("span");
    name.className = "ed-hist-name";
    name.textContent = label;
    const small = document.createElement("small");
    small.textContent = meta;
    item.append(name, small);
    if (live) {
      const mark = document.createElement("span");
      mark.className = "ed-hist-live";
      mark.textContent = liveNumber === null ? t("ed.hist-live") : `${t("ed.hist-live")} · ${t("ed.rel-name", { number: liveNumber })}`;
      item.append(mark);
    }
    if (state === "current") {
      const now = document.createElement("span");
      now.className = "ed-hist-now";
      now.textContent = t("ed.hist-now");
      item.append(now);
    } else {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "ua-btn ua-btn--quiet ua-btn--sm";
      button.dataset.goto = String(id);
      button.textContent = state === "undone" ? t("ed.hist-restore") : t("ed.hist-back");
      button.setAttribute("aria-label", `${button.textContent}: ${label}`);
      button.addEventListener("click", () => go(id));
      item.append(button);
    }
    list.append(item);
  };
  for (const row of rows) entry(row.label, `${row.actor} · ${when(row.at)}`, row.current ? "current" : row.undone ? "undone" : "done", row.id, row.live);
  entry(t("ed.hist-start"), "", anyCurrent ? "done" : "current", 0, false);
  return list;
}

/** Releases newest first; the live one is marked, older ones carry "Restore" (owner only). */
export function releasesList(items: readonly LayoutRelease[], restore: ((number: number) => void) | null): HTMLElement {
  const box = document.createElement("div");
  box.className = "ed-rel";
  if (!items.length) {
    const empty = document.createElement("p");
    empty.className = "ed-ly-note";
    empty.textContent = t("ed.rel-empty");
    box.append(empty);
    return box;
  }
  const list = document.createElement("ol");
  list.className = "ed-rel-list";
  for (const release of items) {
    const item = document.createElement("li");
    item.dataset.number = String(release.number);
    const name = document.createElement("b");
    name.textContent = t("ed.rel-name", { number: release.number });
    const meta = document.createElement("small");
    const parts = [when(release.published_at), `${release.css_bytes} B`, release.sha256.slice(0, 8)];
    if (release.restored_from) parts.push(t("ed.rel-from", { number: release.restored_from }));
    if (!release.delivered) parts.push(t("ed.rel-local"));
    meta.textContent = parts.filter(Boolean).join(" · ");
    item.append(name, meta);
    if (release.live) {
      const mark = document.createElement("span");
      mark.className = "ed-hist-live";
      mark.textContent = t("ed.hist-live");
      item.append(mark);
    } else if (restore) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "ua-btn ua-btn--quiet ua-btn--sm";
      button.dataset.restore = String(release.number);
      button.textContent = t("ed.rel-restore");
      button.addEventListener("click", () => restore(release.number));
      item.append(button);
    }
    list.append(item);
  }
  const hint = document.createElement("p");
  hint.className = "ed-ly-note";
  hint.textContent = t("ed.rel-hint");
  box.append(list, hint);
  return box;
}
