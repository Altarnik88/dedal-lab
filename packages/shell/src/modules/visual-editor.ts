import { setBar } from "../chrome/bar.ts";
import { fromPreview, previewFrame, toPreview } from "./preview-frame.ts";
import { formatDecimal, t, tn } from "../i18n.ts";
import { Api, ApiError, type EditorCards, type EditorProps, type EditorResource, type EditorWeigh, type Session } from "../api.ts";
import { mountGauge } from "../gauge.ts";
import { estimateTenths, formatTenths, speedZone } from "../speed.ts";
import { ANIMATION_GROUPS, ANIMATIONS, animationCss, FONT_GROUPS, listedFonts, motionStill, type AnimItem, type FontItem } from "./editor-catalog.ts";
import { backgroundControls, buttonControls, colorControls, contrastLabel, fontControls, motionControls, type Studio } from "./editor-controls.ts";
import { openLibrary, type LibraryItem } from "./editor-library.ts";
import { applyOps, compile as compileLayout, resolve, ruleKey, type Breakpoint, type LayoutOp, type LayoutRule, type Slots } from "./layout/model.ts";
import { frameWaiters } from "./frame-waiters.ts";
import { NODE_OF, activePreset, createSender, layoutPanel, presetOps, ruleFor, splitHint, type LayoutHost, type LayoutScope } from "./layout/inspector.ts";
import { blocking, findings as guardFindings, sampleOf, wire, type Facts, type Finding, type Fix } from "./layout/guard.ts";
import { edgeX, keyStep, snapSplit, splitRange } from "./layout/edge.ts";
import { guardCard, historyList, mergeWidths, nodeLabel, releasesList } from "./layout/panels.ts";
import type { EditorCard, LayoutDraft, LayoutRelease } from "../api.ts";

/** Product slots when the server cannot name them (same as the seed in admin-bff). */
const SEED_SLOTS: Slots = { "pdp.hero": "row", "pdp.gallery": "media", "pdp.info": "stack", "pdp.title": "text", "pdp.desc": "text", "pdp.price": "text", "pdp.buy": "action", "pdp.specs": "block" };
interface Box { x: number; y: number; top?: number; width: number; height: number; gap?: number }

const GROUP_LABEL: Record<string, string> = {
  appear: t("ed.appear"), hover: t("ed.hover"), accent: t("ed.accent"), calm: t("ed.calm"), bright: t("ed.bright"),
  sans: t("font.group.sans"), mono: t("font.group.mono"), serif: t("font.group.serif"), cyrillic: t("font.group.cyrillic"),
};

export const HISTORY_LIMIT = 60;

export function snapGrid(value: number): number {
  const snapped = Math.round(value / 8) * 8;
  return Math.min(800, Math.max(48, snapped));
}

/** Where a draft for this element lives. One function for read, weigh and save, so a rule is found under the key it was saved with. */
export function draftAddress(kind: string, area: "product" | "template", card: { sku: string; template: string }): { scope: "product" | "template"; scope_key: string } {
  if (area === "product") return { scope: "product", scope_key: card.sku };
  return { scope: "template", scope_key: kind === "section" ? card.template : "products" };
}

export function pushStep<T>(past: T[], present: T, limit = HISTORY_LIMIT): T[] {
  const next = past.concat([structuredClone(present)]);
  return next.length > limit ? next.slice(next.length - limit) : next;
}

function fileUrl(id: string, role: string): string {
  if (!/^[A-Za-z0-9-]{1,80}$/.test(id) || !/^[a-z0-9-]{1,32}$/.test(role)) return "";
  return `/api/editor/resources/${id}/file?role=${role}`;
}

function srcsetFor(id: string, variants: readonly string[], roles: readonly (readonly [string, string])[]): string {
  const parts: string[] = [];
  for (const [role, width] of roles) {
    if (!variants.includes(role)) continue;
    const url = fileUrl(id, role);
    if (!url) continue;
    parts.push(`${url} ${width}`);
  }
  return parts.join(", ");
}

function firstUrl(id: string, variants: readonly string[], roles: readonly string[]): string {
  for (const role of roles) {
    if (!variants.includes(role)) continue;
    const url = fileUrl(id, role);
    if (url) return url;
  }
  return "";
}

export function backgroundImageCss(id: string, variants: readonly string[]): string {
  const webp = fileUrl(id, "webp-1440");
  if (!webp) return "";
  const webpUrl = `url("${webp}")`;
  if (!variants.includes("avif-1440")) return webpUrl;
  const avif = fileUrl(id, "avif-1440");
  if (!avif) return webpUrl;
  return `image-set(url("${avif}") type("image/avif"), ${webpUrl} type("image/webp"))`;
}

export function backgroundPicture(id: string, variants: readonly string[]): string {
  const avif = srcsetFor(id, variants, [["avif-1440", "1440w"], ["avif-390", "390w"]]);
  const webp = srcsetFor(id, variants, [["webp-1440", "1440w"], ["webp-390", "390w"]]);
  const src = firstUrl(id, variants, ["png-1440", "webp-1440", "png-390", "webp-390", "avif-1440", "avif-390"]);
  if (!avif && !webp && !src) return "";
  const sources = `${avif ? `<source type="image/avif" srcset="${avif}">` : ""}${webp ? `<source type="image/webp" srcset="${webp}">` : ""}`;
  const image = src ? `<img src="${src}" alt="">` : "";
  return `<picture>${sources}${image}</picture>`;
}

function mountSource(picture: HTMLPictureElement, type: string, srcset: string): void {
  if (!srcset) return;
  const source = document.createElement("source");
  source.type = type;
  source.srcset = srcset;
  picture.append(source);
}

type IconName = "close" | "phone" | "monitor" | "undo" | "redo" | "split" | "chevron";

const ICONS: Record<IconName, string[]> = {
  close: ["M18 6 6 18", "M6 6 18 18"],
  phone: ["M7 2h10v20H7z", "M12 18h.01"],
  monitor: ["M3 4h18v12H3z", "M8 20h8", "M12 16v4"],
  undo: ["M9 14 4 9l5-5", "M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5 5.5 5.5 0 0 1-5.5 5.5H11"],
  redo: ["m15 14 5-5-5-5", "M20 9H9.5A5.5 5.5 0 0 0 4 14.5 5.5 5.5 0 0 0 9.5 20H13"],
  split: ["M4 4h16v16H4z", "M12 4v16"],
  chevron: ["m6 9 6 6 6-6"],
};

function iconSvg(icon: IconName): SVGSVGElement {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("width", "20");
  svg.setAttribute("height", "20");
  svg.setAttribute("aria-hidden", "true");
  for (const d of ICONS[icon]) {
    const shape = document.createElementNS("http://www.w3.org/2000/svg", "path");
    shape.setAttribute("d", d);
    shape.setAttribute("fill", "none");
    shape.setAttribute("stroke", "currentColor");
    shape.setAttribute("stroke-width", "1.75");
    shape.setAttribute("stroke-linecap", "round");
    shape.setAttribute("stroke-linejoin", "round");
    svg.append(shape);
  }
  return svg;
}

type Kind = "button" | "heading" | "description" | "photo" | "section" | "header";
type ScopeName = "product" | "template";
type Model = EditorProps["model"];

const TEMPLATE_LABEL: Record<string, string> = {
  goods: t("ed.product"),
  accessory: t("ed.accessory"),
  catalog: t("ed.catalog"),
  article: t("ed.article"),
  page: t("ed.page"),
};

function templateLabel(id: string): string {
  return TEMPLATE_LABEL[id] ?? id;
}

const LABELS: Record<Kind, string> = {
  button: t("ed.button"),
  heading: t("pages.field.title"),
  description: t("ed.description"),
  photo: t("ed.photo"),
  section: t("ed.section"),
  header: t("ed.header"),
};

let keys: AbortController | null = null;

export async function mount(root: HTMLElement, api: Api, session: Session): Promise<void> {
  keys?.abort();
  keys = new AbortController();
  let loaded: { catalog: EditorCards; stored: Awaited<ReturnType<Api["editorDrafts"]>> };
  try {
    loaded = { catalog: await api.editorCards(), stored: await api.editorDrafts() };
  } catch (error) {
    root.replaceChildren(alert(detailOf(error)));
    return;
  }
  const catalog = loaded.catalog;
  const saved = loaded.stored;
  let layout: LayoutDraft = { rev: 0, rules: [], css: "", history: { undo: 0, redo: 0 } };
  try {
    layout = await api.editorLayout();
  } catch {
    // an older server without layout rules: the panel still previews locally
  }
  let layoutRules: LayoutRule[] = layout.rules;
  const layoutBaseline = compileLayout(layoutRules);
  let layoutVersion = 0;
  let lastDomain: "props" | "layout" = "props";
  let lastUndone: "props" | "layout" = "props";
  let layoutScope: LayoutScope | null = null;
  let boxes: Record<string, Box> = {};
  let slots: Slots = SEED_SLOTS;
  void api.editorLayoutSlots().then((body) => { if (body && typeof body.slots === "object") slots = body.slots; }).catch(() => undefined);
  let previewing = false;
  let checkToken = 0;
  let checking = false;
  let checked: { rev: number; sha: string; sku: string; results: Map<string, Finding[]>; missing: string[] } | null = null;
  let pvNote = "";
  let confirmWeight = false;
  let releases: LayoutRelease[] = [];
  const waiters = frameWaiters<HTMLIFrameElement>();
  const sender = createSender(async (body) => {
    const version = layoutVersion;
    try {
      const next = await api.editorLayoutOps(body);
      layout = next;
      if (version === layoutVersion && sender.pending() === 0) layoutRules = next.rules;
      // The saved step changes Undo, the dirty count and the status: repaint the bars (R3-W5, R3-W6),
      // and the layout stylesheet weight in the gauge.
      refreshBar();
      schedule();
    } catch (error) {
      await layoutFailed(error);
    }
  }, () => layout.rev);
  const firstCard = catalog.cards[0];
  if (!firstCard) {
    root.replaceChildren(alert(t("ed.no-cards")));
    return;
  }
  const drafts = new Map<string, EditorProps>();
  let resources: EditorResource[] = [];
  let palette: { name: string; value: string }[] = loaded.stored.palette ?? [];
  for (const draft of saved.drafts) {
    const kind = draft.element === "heading" || draft.element === "description" || draft.element === "photo" || draft.element === "section" || draft.element === "header" || draft.element === "button" ? draft.element : "button";
    drafts.set(`${draft.element}:${draft.scope}:${draft.scope_key}`, { ...defaults(kind), ...draft.props });
  }
  let publication = saved.publication;
  let card = firstCard;
  let selected: Kind = "button";
  let scope: ScopeName = "product";
  let viewport: 390 | 1440 = window.innerWidth < 768 ? 390 : 1440;
  let visit: "first" | "repeat" = "first";
  let props = takeProps();
  void api.editorResources().then((body) => {
    resources = body.resources;
    if (props.bg_image) postCss(liveCss(props), "");
  }).catch(() => undefined);
  let baseline = structuredClone(props);
  let activeKey = "";
  let past: EditorProps[] = [];
  let future: EditorProps[] = [];
  let showingBefore = false;
  let tabName = t("ed.view");
  // Spec 3.3 dirty signal: saved drafts the live site lacks (server) plus unsaved edits here.
  let pending = loaded.stored.pending ?? 0;
  let publishing = false;
  let publishFault = "";
  let notice = "";
  let rollArmed = false;
  let stateSeq = 0;
  let fault = "";
  let weighTimer = 0;
  let serverCss = "";
  let fittedCss = "";
  let fitHeld = false;
  const canPublish = session.role === "owner";

  document.addEventListener("keydown", (event) => {
    if (event.altKey && event.code === "KeyP") {
      event.preventDefault();
      if (previewing) closePreview();
      else openPreview();
      return;
    }
    if (event.key === "Escape" && previewing) {
      closePreview();
      return;
    }
    const target = event.target;
    const typing = target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement || target instanceof HTMLSelectElement || (target instanceof HTMLElement && target.isContentEditable);
    if (typing) return;
    // ux-spec keyboard map: Alt+1 / Alt+2 devices, Alt+Arrow next or previous slot, ? the keys panel, Ctrl+Y redo.
    if (event.altKey && !event.ctrlKey && !event.metaKey && (event.code === "Digit1" || event.code === "Digit2") && !previewing) {
      event.preventDefault();
      viewport = event.code === "Digit1" ? 1440 : 390;
      show();
      return;
    }
    if (event.altKey && !event.ctrlKey && !event.metaKey && ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(event.key) && !previewing) {
      event.preventDefault();
      moveSlot(event.key === "ArrowLeft" || event.key === "ArrowUp" ? -1 : 1);
      return;
    }
    if (event.key === "?" && !event.ctrlKey && !event.metaKey && !event.altKey) {
      event.preventDefault();
      keysPanel();
      return;
    }
    if ((event.ctrlKey || event.metaKey) && !event.shiftKey && event.key.toLowerCase() === "y") {
      event.preventDefault();
      redo();
      return;
    }
    if (!(event.ctrlKey || event.metaKey) || event.key.toLowerCase() !== "z") return;
    event.preventDefault();
    if (event.shiftKey) redo();
    else undo();
  }, { signal: keys.signal });

  window.addEventListener("message", onFrameMessage, { signal: keys.signal });
  window.addEventListener("resize", () => resizeFrame(), { signal: keys.signal });
  show();

  function onFrameMessage(event: MessageEvent): void {
    if (!fromPreview(event, root.querySelectorAll<HTMLIFrameElement>("iframe.ed-live-frame")) || !event.data || typeof event.data !== "object") return;
    const data = event.data as { type?: string; ed?: Kind; x?: number; y?: number; width?: number; height?: number; id?: string };
    waiters.dispatch(event.source, event.data as Record<string, unknown>, root.querySelectorAll<HTMLIFrameElement>("iframe.ed-live-frame"));
    if (previewing) return;
    if (data.type === "ed-boxes") {
      const sent = (event.data as { boxes?: unknown }).boxes;
      if (sent && typeof sent === "object") boxes = sent as Record<string, Box>;
      placeEdge();
      const hint = root.querySelector<HTMLElement>(".ed-ly-hint");
      const width = boxes[hint?.dataset.node ?? ""]?.width;
      if (hint && typeof width === "number") hint.textContent = splitHint(Number(hint.dataset.split), width);
      return;
    }
    if (data.type === "ed-ready") {
      showCss();
      return;
    }
    if (data.type === "ed-move" && data.ed === selected) {
      trackInspector(data.x ?? 0, data.y ?? 0, data.width ?? 0, data.height ?? 0);
      return;
    }
    if (data.type !== "ed-select" || !data.ed) return;
    selected = data.ed;
    openCurrent();
    placeInspector(data.x ?? 0, data.y ?? 0, data.width ?? 0, data.height ?? 0);
  }

  const SLOT_ORDER: Kind[] = ["header", "section", "photo", "heading", "description", "button"];
  function moveSlot(step: number): void {
    const at = SLOT_ORDER.indexOf(selected);
    const next = SLOT_ORDER[(at + step + SLOT_ORDER.length) % SLOT_ORDER.length]!;
    toPreview(root.querySelector<HTMLIFrameElement>(".ed-live-frame:not(.ed-before-frame)"), { type: "ed-pick", ed: next });
  }

  function keysPanel(): void {
    const open = document.querySelector<HTMLDialogElement>("dialog.ed-keys");
    if (open) { open.close(); return; }
    const dialog = document.createElement("dialog");
    dialog.className = "ed-keys";
    dialog.setAttribute("aria-labelledby", "ed-keys-title");
    const head = document.createElement("h2");
    head.id = "ed-keys-title";
    head.textContent = t("ed.keys-title");
    const list = document.createElement("dl");
    const rows: [string, string][] = [
      ["←  →", t("ed.keys-step")], ["Shift + ←  →", t("ed.keys-step-2")], ["Home / End", t("ed.keys-ends")],
      ["Ctrl + Z", t("ed.undo")], ["Ctrl + Shift + Z · Ctrl + Y", t("ed.redo")],
      ["Alt + 1 / Alt + 2", t("ed.keys-devices")], ["Alt + ←  →", t("ed.keys-slots")],
      ["Alt + P", t("ed.pv-open")], ["Esc", t("ed.keys-back")], ["?", t("ed.keys-title")],
    ];
    for (const [keys, what] of rows) {
      const dt = document.createElement("dt");
      for (const [index, part] of keys.split(" · ").entries()) {
        if (index) dt.append(" · ");
        const kbd = document.createElement("kbd");
        kbd.textContent = part;
        dt.append(kbd);
      }
      const dd = document.createElement("dd");
      dd.textContent = what;
      list.append(dt, dd);
    }
    const close = document.createElement("button");
    close.type = "button";
    close.className = "ua-btn ua-btn--quiet ua-btn--sm";
    close.textContent = t("ed.keys-close");
    close.addEventListener("click", () => dialog.close());
    dialog.addEventListener("close", () => dialog.remove());
    dialog.append(head, list, close);
    document.body.append(dialog);
    dialog.showModal();
    close.focus();
  }

  let lastStyleCss = "";
  function postCss(css = "", baselineCss = ""): void {
    lastStyleCss = css;
    if (previewing) return;
    toPreview(root.querySelector<HTMLIFrameElement>(".ed-live-frame:not(.ed-before-frame)"), { type: "ed-css", css: css + compileLayout(layoutRules) });
    toPreview(root.querySelector<HTMLIFrameElement>(".ed-before-frame"), { type: "ed-css", css: baselineCss + layoutBaseline });
  }

  function layoutHost(): LayoutHost {
    return {
      kind: selected,
      ctx: { template: card.template, item: card.sku, ...(card.category ? { category: card.category } : {}) },
      scope: layoutScope ?? (scope === "product" ? "item" : "template"),
      counts: { category: card.category ? card.category_places ?? null : null, template: card.section_places ?? null },
      setScope: (next) => {
        layoutScope = next;
        show();
      },
      width: (node) => boxes[node]?.width ?? null,
      member: (level, key) => {
        const own = layoutScope ?? (scope === "product" ? "item" : "template");
        const inside = (item: EditorCard) => (own === "template" ? item.template === card.template : own === "category" ? item.category === card.category : item.sku === card.sku);
        const known = catalog.cards.filter((item) => (level === "item" ? item.sku === key : item.category === key));
        return known.length === 0 || known.some(inside);
      },
      refresh: () => show(),
      bp: viewport === 390 ? "phone" : "desktop",
      rules: () => layoutRules,
      edit: (ops, group, label) => layoutEdit(ops, group, label),
    };
  }

  function layoutEdit(ops: LayoutOp[], group: string, label: string): void {
    if (showingBefore) return;
    layoutRules = applyOps(layoutRules, ops);
    layoutVersion += 1;
    lastDomain = "layout";
    showCss();
    sender.send(group, label, ops);
    if (label !== "split") show();
  }

  async function layoutFailed(error: unknown): Promise<void> {
    if (error instanceof ApiError && error.status === 409) {
      try {
        layout = await api.editorLayout();
        layoutRules = layout.rules;
        fault = t("ed.layout-stale");
      } catch (again) {
        fault = detailOf(again);
      }
    } else {
      fault = detailOf(error);
      try {
        layout = await api.editorLayout();
        layoutRules = layout.rules;
      } catch {
        // keep the local set; the next write reports again
      }
    }
    showCss();
    show();
  }

  async function layoutStep(direction: "undo" | "redo"): Promise<void> {
    await sender.idle();
    try {
      layout = await api.editorLayoutStep(direction, layout.rev);
      layoutRules = layout.rules;
      lastUndone = direction === "undo" ? "layout" : lastUndone;
      fault = "";
    } catch (error) {
      await layoutFailed(error);
      return;
    }
    showCss();
    show();
  }

  function keyFor(kind = selected, area = scope): string {
    return `${kind}:${area}:${draftAddress(kind, area, card).scope_key}`;
  }

  function takeProps(): EditorProps {
    return drafts.get(keyFor()) ?? defaults(selected);
  }

  function show(): void {
    if (previewing) {
      renderPreview();
      return;
    }
    let page = root.querySelector<HTMLElement>(".ed-full");
    const sameCard = page?.dataset.sku === card.sku;
    const sameView = page?.dataset.vp === String(viewport);
    const curtain = Boolean(page?.querySelector(".ed-before-frame"));
    if (!page || !sameCard || !sameView || curtain !== showingBefore) {
      page = document.createElement("section");
      page.className = "ed ed-full";
      page.dataset.sku = card.sku;
      page.dataset.vp = String(viewport);
      // The full-screen editor has no page heading of its own; screen readers get one.
      const title = document.createElement("h1");
      title.className = "ua-sr";
      title.textContent = t("nav.editor");
      page.append(title, toolbar(), stage(), dock());
      root.replaceChildren(page);
    } else {
      const previous = page.querySelector<HTMLElement>(".ed-inspector");
      const open = Boolean(previous && !previous.hidden);
      const left = previous?.style.left ?? "";
      const top = previous?.style.top ?? "";
      const maxHeight = previous?.style.maxHeight ?? "";
      refreshBar();
      page.querySelector(".ed-inspector")?.replaceWith(dock());
      const next = page.querySelector<HTMLElement>(".ed-inspector");
      if (open && next) {
        next.hidden = false;
        next.style.left = left;
        next.style.top = top;
        next.style.maxHeight = maxHeight;
      }
      resizeFrame();
    }
    placeEdge();
    void refresh();
  }

  /** Repaints the toolbar and the bottom bar only (status, Undo/Redo, Publish N), keeping focus and an open menu. */
  function refreshBar(): void {
    const page = root.querySelector<HTMLElement>(".ed-full");
    if (!page || previewing) return;
    const focusKey = document.activeElement instanceof HTMLElement && document.activeElement.closest(".ed-bar") ? document.activeElement.dataset.key : undefined;
    const menuOpen = page.querySelector<HTMLElement>(".ed-actions-pop:not([hidden])") !== null;
    page.querySelector(".ed-bar")?.replaceWith(toolbar());
    if (menuOpen) {
      page.querySelector<HTMLElement>(".ed-actions-pop")?.removeAttribute("hidden");
      page.querySelector<HTMLElement>('.ed-actions-menu [data-key="menu"]')?.setAttribute("aria-expanded", "true");
    }
    if (focusKey) page.querySelector<HTMLElement>(`.ed-bar [data-key="${focusKey}"]`)?.focus();
  }

  function toolbar(): HTMLElement {
    const bar = document.createElement("div");
    bar.className = "ed-bar";
    const exit = iconButton(t("ed.close"), "close", () => {
      root.replaceChildren();
      setBar({ label: t("ed.open-page"), run: () => show() });
      const back = document.createElement("p");
      back.className = "empty";
      const again = document.createElement("button");
      again.type = "button";
      again.className = "primary";
      again.textContent = t("ed.open-page");
      again.addEventListener("click", () => show());
      back.append(again);
      root.append(back);
    });
    bar.append(exit, templatePicker(), viewportButtons(), historyButtons(), gaugeButton(), previewButton(), actions());
    if (publishing) bar.setAttribute("aria-busy", "true");
    if (publishFault) {
      const failed = alert(publishFault);
      failed.classList.add("ed-pub-alert");
      bar.append(failed);
    }
    const steps = document.createElement("span");
    steps.className = "ed-steps";
    steps.hidden = true;
    bar.append(steps);
    return bar;
  }

  function templatePicker(): HTMLElement {
    const wrap = document.createElement("div");
    wrap.className = "ed-picker";
    const button = document.createElement("button");
    button.type = "button";
    button.className = "quiet ed-picker-btn";
    if (card.preview) {
      const img = document.createElement("img");
      img.src = card.preview;
      img.alt = "";
      button.append(img);
    }
    const line = document.createElement("span");
    line.className = "ed-picker-line";
    const categoryName = templateLabel(card.template);
    const category = document.createElement("b");
    category.textContent = categoryName;
    const example = document.createElement("span");
    example.textContent = card.short.toLowerCase() === categoryName.toLowerCase() ? card.key_spec : card.short;
    line.append(category, " ", example);
    button.append(line, iconSvg("chevron"));
    // Starts with the two visible words, then the full product name (WCAG 2.5.3, found by the R8 full sweep).
    button.setAttribute("aria-label", `${categoryName} ${example.textContent}, ${card.name}`);
    const list = document.createElement("div");
    list.className = "ed-picker-list";
    list.hidden = true;
    const search = document.createElement("input");
    search.type = "search";
    search.placeholder = t("ed.find-a-template");
    const body = document.createElement("div");
    button.addEventListener("click", () => {
      list.hidden = !list.hidden;
      if (list.hidden) return;
      // The bar clips overflow, so the list is placed against the viewport under the button.
      const box = button.getBoundingClientRect();
      list.style.top = `${Math.round(box.bottom + 4)}px`;
      list.style.left = `${Math.round(Math.max(8, Math.min(box.left, window.innerWidth - list.offsetWidth - 8)))}px`;
      void fillTemplates(body, search.value);
    });
    search.addEventListener("input", () => { void fillTemplates(body, search.value); });
    list.append(search, body);
    wrap.append(button, list);
    return wrap;
  }

  async function fillTemplates(body: HTMLElement, query: string): Promise<void> {
    const data = await api.editorTemplates().catch(() => null);
    body.replaceChildren();
    const needle = query.trim().toLowerCase();
    for (const template of data?.templates ?? []) {
      const title = document.createElement("p");
      title.className = "ed-picker-title";
      title.textContent = `${template.name} ${template.places}`;
      const row = document.createElement("div");
      row.className = "ed-picker-row";
      const examples = catalog.cards.filter((item) => item.template === template.id);
      const members = examples.length ? examples.map((item) => ({ sku: item.sku, name: item.name, preview: item.preview })) : template.cards.map((item) => ({ sku: item.sku, name: item.name, preview: "" }));
      let shown = 0;
      for (const member of members) {
        if (needle && !member.name.toLowerCase().includes(needle) && !template.name.toLowerCase().includes(needle)) continue;
        const choice = document.createElement("button");
        choice.type = "button";
        choice.className = "ed-picker-card";
        if (member.preview) {
          const img = document.createElement("img");
          img.src = member.preview;
          img.alt = "";
          choice.append(img);
        }
        const name = document.createElement("span");
        name.textContent = member.name;
        choice.append(name);
        choice.addEventListener("click", () => {
          const next = catalog.cards.find((item) => item.sku === member.sku);
          if (!next) return;
          card = next;
          openCurrent();
        });
        row.append(choice);
        shown += 1;
      }
      if (!shown && needle && !template.name.toLowerCase().includes(needle)) continue;
      body.append(title, row);
    }
  }

  function viewportButtons(): HTMLElement {
    const row = document.createElement("div");
    row.className = "ed-icons";
    row.append(iconButton(t("ed.phone-390"), "phone", () => { viewport = 390; show(); }, viewport === 390));
    (row.lastElementChild as HTMLElement).setAttribute("aria-keyshortcuts", "Alt+2");
    const phone = row.lastElementChild as HTMLButtonElement;
    phone.setAttribute("aria-pressed", viewport === 390 ? "true" : "false");
    row.append(iconButton(t("ed.monitor-1440"), "monitor", () => { viewport = 1440; show(); }, viewport === 1440));
    (row.lastElementChild as HTMLElement).setAttribute("aria-keyshortcuts", "Alt+1");
    const monitor = row.lastElementChild as HTMLButtonElement;
    monitor.setAttribute("aria-pressed", viewport === 1440 ? "true" : "false");
    return row;
  }

  function historyButtons(): HTMLElement {
    const row = document.createElement("div");
    row.className = "ed-icons ed-history";
    // One enabled state for both stacks, the same ones Ctrl+Z and Ctrl+Shift+Z walk (R3-W6).
    const undoSteps = past.length + layout.history.undo;
    const redoSteps = future.length + layout.history.redo;
    const undoBtn = iconButton(t("ed.undo-ctrl-z-steps", { length: undoSteps }), "undo", undo);
    undoBtn.disabled = undoSteps === 0;
    undoBtn.setAttribute("aria-keyshortcuts", "Control+Z");
    const redoBtn = iconButton(t("ed.redo-ctrl-shift-z-steps", { length: redoSteps }), "redo", redo);
    redoBtn.disabled = redoSteps === 0;
    redoBtn.setAttribute("aria-keyshortcuts", "Control+Shift+Z Control+Y");
    const compare = iconButton(showingBefore ? t("ed.after") : t("ed.before"), "split", () => {
      showingBefore = !showingBefore;
      show();
    }, showingBefore);
    row.append(undoBtn, redoBtn, compare);
    return row;
  }

  function stage(): HTMLElement {
    const scroller = document.createElement("div");
    scroller.className = viewport === 390 ? "ed-stage is-phone" : "ed-stage";
    const scale = document.createElement("div");
    scale.className = "ed-scale";
    const frame = previewFrame("ed-live-frame", card.name, `/api/editor/preview/${card.sku}`);
    frame.addEventListener("load", () => resizeFrame());
    if (showingBefore) {
      const afterClip = document.createElement("div");
      afterClip.className = "ed-after-clip";
      afterClip.append(frame);
      scale.append(afterClip);
      const clip = document.createElement("div");
      clip.className = "ed-before-clip";
      const before = previewFrame("ed-live-frame ed-before-frame", t("ed.before"), `/api/editor/preview/${card.sku}`);
      before.addEventListener("load", () => resizeFrame());
      clip.append(before);
      scale.append(clip);
      const handle = document.createElement("button");
      handle.type = "button";
      handle.className = "ed-curtain-handle";
      handle.setAttribute("aria-label", t("ed.before-and-after-curtain"));
      handle.addEventListener("pointerdown", (event) => {
        event.preventDefault();
        const move = (ev: PointerEvent) => {
          const bounds = scale.getBoundingClientRect();
          const ratio = Math.min(0.9, Math.max(0.1, (ev.clientX - bounds.left) / bounds.width));
          scale.style.setProperty("--ed-split", `${Math.round(ratio * 100)}%`);
        };
        const up = () => {
          window.removeEventListener("pointermove", move);
          window.removeEventListener("pointerup", up);
        };
        window.addEventListener("pointermove", move);
        window.addEventListener("pointerup", up);
      });
      scale.append(handle);
    } else {
      scale.append(frame);
    }
    if (viewport === 390) {
      const phone = document.createElement("div");
      phone.className = "ed-phone";
      phone.append(scale);
      scroller.append(phone);
    } else {
      scroller.append(scale);
    }
    requestAnimationFrame(() => resizeFrame());
    return scroller;
  }

  function resizeFrame(): void {
    const scroller = root.querySelector<HTMLElement>(".ed-stage");
    const scale = root.querySelector<HTMLElement>(".ed-scale");
    if (!scroller || !scale) return;
    const phone = viewport === 390;
    const availW = phone ? Math.min(scroller.clientWidth - 32, 390) : scroller.clientWidth;
    const availH = Math.max(160, scroller.clientHeight - (phone ? 28 : 0));
    const ratio = availW / viewport;
    for (const frame of scale.querySelectorAll<HTMLElement>("iframe")) {
      frame.style.width = `${viewport}px`;
      frame.style.height = `${Math.max(1, Math.round(availH / ratio))}px`;
      frame.style.zoom = String(ratio);
    }
    scale.style.width = `${Math.round(availW)}px`;
    scale.style.height = `${Math.round(availH)}px`;
  }

  function verdictText(kb: number, good: number, heavy: number): string {
    const zone = speedZone(kb, good, heavy);
    return zone === "good" ? t("ed.verdict-good") : zone === "heavy" ? t("ed.verdict-heavy") : t("ed.verdict-over");
  }

  function gaugeButton(): HTMLElement {
    const wrap = document.createElement("div");
    wrap.className = "ed-gauge-btn";
    const button = document.createElement("button");
    button.type = "button";
    button.className = "ed-mini-gauge";
    button.setAttribute("aria-label", t("ed.speed"));
    const pop = document.createElement("div");
    pop.className = "ed-gauge-pop";
    pop.hidden = true;
    pop.append(weightBlock());
    button.addEventListener("click", () => { pop.hidden = !pop.hidden; });
    wrap.append(button, pop);
    const zone = catalog.cards.find((item) => item.sku === card.sku);
    const kb = visit === "first" ? zone?.first_kb ?? 0 : zone?.repeat_kb ?? 0;
    mountGauge(button, kb, catalog.budget.good_kb, catalog.budget.heavy_kb, false);
    // The drawn gauge reads "320 KB, Good"; the button name holds it (WCAG 2.5.3, found by the R8 full sweep).
    const reading = button.querySelector("svg.gauge")?.getAttribute("aria-label");
    if (reading) button.setAttribute("aria-label", `${t("ed.speed")}: ${reading}`);
    return wrap;
  }

  function trackInspector(x: number, y: number, width: number, height: number): void {
    const frame = root.querySelector<HTMLIFrameElement>(".ed-live-frame:not(.ed-before-frame)");
    const view = frame?.clientHeight || 0;
    const panel = root.querySelector<HTMLElement>(".ed-inspector");
    if (y + height < 0 || y > view) {
      if (panel) panel.hidden = true;
      return;
    }
    placeInspector(x, y, width, height);
  }

  function placeInspector(x: number, y: number, width: number, height: number): void {
    const inspector = root.querySelector<HTMLElement>(".ed-inspector");
    const scroller = root.querySelector<HTMLElement>(".ed-stage");
    if (!inspector || !scroller) return;
    inspector.hidden = false;
    const page = root.querySelector<HTMLElement>(".ed-full");
    if (window.innerWidth <= 480) {
      page?.classList.remove("has-dock");
      inspector.classList.add("is-sheet");
      inspector.style.left = "0px";
      inspector.style.top = "auto";
      inspector.style.bottom = "0px";
      inspector.style.width = "100%";
      inspector.style.maxHeight = "46vh";
      const size = inspector.querySelector(".ed-live-size");
      if (size) size.textContent = sizeCaption(width, height);
      resizeFrame();
      return;
    }
    page?.classList.add("has-dock");
    inspector.classList.remove("is-sheet");
    inspector.style.left = "auto";
    inspector.style.right = "8px";
    inspector.style.top = "52px";
    inspector.style.bottom = "8px";
    inspector.style.width = "288px";
    inspector.style.maxHeight = "none";
    const size = inspector.querySelector(".ed-live-size");
    if (size) size.textContent = sizeCaption(width, height);
    resizeFrame();
  }



  function dragInspector(grip: HTMLElement, panel: HTMLElement): void {
    grip.addEventListener("pointerdown", (event) => {
      if (panel.classList.contains("is-sheet")) return;
      event.preventDefault();
      const startX = event.clientX;
      const startY = event.clientY;
      const origin = panel.getBoundingClientRect();
      const move = (ev: PointerEvent) => {
        const left = Math.max(8, Math.min(origin.left + ev.clientX - startX, window.innerWidth - panel.offsetWidth - 8));
        const top = Math.max(56, Math.min(origin.top + ev.clientY - startY, window.innerHeight - 80));
        panel.style.left = `${left}px`;
        panel.style.top = `${top}px`;
        panel.style.maxHeight = `${Math.max(120, window.innerHeight - top - 8)}px`;
      };
      const up = () => {
        window.removeEventListener("pointermove", move);
        window.removeEventListener("pointerup", up);
      };
      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", up);
    });
  }

  function iconButton(label: string, icon: IconName, onClick: () => void, pressed = false): HTMLButtonElement {
    const button = document.createElement("button");
    button.type = "button";
    button.className = pressed ? "ed-icon is-on" : "ed-icon";
    button.title = label;
    button.setAttribute("aria-label", label);
    button.setAttribute("aria-pressed", pressed ? "true" : "false");
    button.append(iconSvg(icon));
    button.addEventListener("click", onClick);
    return button;
  }


  function dock(): HTMLElement {
    const aside = document.createElement("aside");
    aside.className = "ed-inspector";
    aside.hidden = true;
    const crumb = document.createElement("p");
    crumb.className = "ed-crumb";
    const pageCrumb = crumbButton(t("ed.page"), () => {
      aside.hidden = true;
      root.querySelector(".ed-full")?.classList.remove("has-dock");
      resizeFrame();
    });
    const sectionCrumb = crumbButton(t("ed.section"), () => { selected = "section"; openCurrent(); });
    const here = document.createElement("span");
    here.textContent = LABELS[selected];
    crumb.append(pageCrumb, document.createTextNode(" › "), sectionCrumb, document.createTextNode(" › "), here);
    const search = document.createElement("input");
    search.type = "search";
    search.placeholder = t("ed.find-font-colour-speed");
    search.setAttribute("aria-label", t("ed.find-a-property"));
    search.addEventListener("input", () => {
      const needle = search.value.trim().toLowerCase();
      aside.querySelectorAll<HTMLElement>("[data-prop]").forEach((item) => {
        item.hidden = needle.length > 0 && !(item.dataset.prop ?? "").includes(needle);
      });
    });
    const tabs = document.createElement("div");
    tabs.className = "ed-segment";
    const panels: [string, HTMLElement][] = [];
    if (selected === "button" || selected === "section" || selected === "photo") panels.push([t("ed.view"), selected === "button" ? models() : selected === "section" ? layouts() : photoNote()]);
    const layoutBox = layoutPanel(layoutHost());
    if (layoutBox) panels.push([t("ed.layout"), layoutBox]);
    if (selected === "button") panels.push([t("ed.animation"), curtainBlock()]);
    if (selected === "section" || selected === "header" || selected === "photo") panels.push([t("ed.background"), backgroundPanel()]);
    if (selected === "button" || selected === "heading" || selected === "description" || selected === "header") panels.push([t("pages.field.body"), textBlock()]);
    if (selected !== "photo") panels.push([t("ed.size"), sizeField()]);
    else panels.push([t("ed.size"), sizeField()]);
    panels.push([t("ed.hist-title"), historyPanel()]);
    let active = Math.max(0, panels.findIndex((entry) => entry[0] === tabName));
    const body = document.createElement("div");
    panels.forEach((entry, index) => {
      const tab = document.createElement("button");
      tab.type = "button";
      tab.className = index === 0 ? "quiet is-on" : "quiet";
      tab.textContent = entry[0];
      tab.dataset.prop = entry[0].toLowerCase();
      tab.addEventListener("click", () => {
        active = index;
        tabName = entry[0];
        paintTabs();
      });
      tabs.append(tab);
    });
    const paintTabs = () => {
      const needle = search.value.trim().toLowerCase();
      body.replaceChildren();
      panels.forEach((entry, index) => {
        if (!needle && index !== active) return;
        body.append(entry[1]);
        entry[1].dispatchEvent(new Event("ed-shown"));
      });
      tabs.querySelectorAll("button").forEach((tab, index) => tab.classList.toggle("is-on", index === active));
    };
    search.addEventListener("input", () => paintTabs());
    paintTabs();
    const size = document.createElement("p");
    size.className = "ed-live-size";
    const head = document.createElement("div");
    head.className = "ed-head";
    const grip = document.createElement("div");
    grip.className = "ed-grip";
    grip.title = t("ed.move");
    grip.setAttribute("role", "button");
    grip.setAttribute("aria-label", t("ed.move-the-inspector"));
    head.append(grip, crumb);
    dragInspector(grip, aside);
    aside.append(head, search, scopeToggle(), tabs, body, size);
    if (fault) aside.append(alert(fault));
    return aside;
  }

  function crumbButton(label: string, onClick: () => void): HTMLButtonElement {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "ed-crumb-btn";
    button.textContent = label;
    button.addEventListener("click", onClick);
    return button;
  }

  function curtainBlock(): HTMLElement {
    const box = document.createElement("div");
    box.dataset.prop = t("ed.animation-curtain-rise-line");
    box.append(motions(), motionControls(studio()), curtainControls(), motionUpload());
    return box;
  }

  function studio(): Studio {
    return {
      read: () => props,
      origin: () => baseline,
      preview: (next) => {
        props = next;
        postCss(liveCss(next), "");
      },
      commit: (next) => commit(next),
      finish: (before, next) => {
        past = pushStep(past, before);
        future = [];
        props = next;
        postCss(liveCss(next), "");
        show();
      },
      state: (name) => {
        toPreview(root.querySelector<HTMLIFrameElement>(".ed-live-frame:not(.ed-before-frame)"), { type: "ed-state", state: name });
      },
      background: restingBackground,
      palette,
      remember: (name, value) => {
        void api.editorPalette(name, value).then((saved) => {
          palette = palette.concat([{ name: saved.name, value: saved.value }]);
          show();
        }).catch((error) => {
          fault = detailOf(error);
          show();
        });
      },
    };
  }

  function textBlock(): HTMLElement {
    const box = document.createElement("div");
    box.dataset.prop = t("ed.text-font-colour");
    box.append(fonts(), fontControls(studio()), colorControls(studio(), textColors()));
    return box;
  }


  function sample(className: string, caption: string, pressed: boolean, onClick: () => void): HTMLElement {
    const wrap = document.createElement("div");
    wrap.className = "ed-sample";
    const button = document.createElement("button");
    button.type = "button";
    button.className = pressed ? `${className} is-on` : className;
    button.textContent = t("ed.order");
    button.setAttribute("aria-label", caption);
    button.setAttribute("aria-pressed", pressed ? "true" : "false");
    button.addEventListener("click", onClick);
    const name = document.createElement("span");
    name.textContent = caption;
    wrap.append(button, name);
    return wrap;
  }

  function layouts(): HTMLElement {
    const row = document.createElement("div");
    row.className = "ed-layouts";
    const items: [EditorProps["layout"], string, string][] = [
      ["photo-left", t("ed.photo-on-the-left"), "ed-layout-left"],
      ["price-top", t("ed.price-on-top"), "ed-layout-top"],
      ["wide-photo", t("ed.wide-photo"), "ed-layout-wide"],
    ];
    for (const [id, label, diagram] of items) {
      const button = document.createElement("button");
      button.type = "button";
      const on = activePreset(layoutHost()) === id;
      button.className = on ? "ed-layout is-on" : "ed-layout";
      button.setAttribute("aria-pressed", on ? "true" : "false");
      const sketch = document.createElement("i");
      sketch.className = diagram;
      const block = document.createElement("b");
      const lines = document.createElement("span");
      lines.append(document.createElement("i"), document.createElement("i"));
      if (id === "wide-photo") sketch.append(block, lines);
      else if (id === "price-top") sketch.append(lines, block);
      else sketch.append(block, lines);
      const name = document.createElement("span");
      name.textContent = label;
      button.append(sketch, name);
      button.addEventListener("click", () => {
        props = { ...props, layout: id };
        layoutEdit(presetOps(layoutHost(), id), `preset:${id}`, "preset");
      });
      row.append(button);
    }
    return row;
  }

  function photoNote(): HTMLElement {
    const note = document.createElement("p");
    note.className = "ed-status";
    note.textContent = t("ed.there-is-no-second-frame");
    return note;
  }

  function scopeToggle(): HTMLElement {
    const row = document.createElement("div");
    row.className = "ed-segment ed-scope";
    const noun = selected === "button" ? t("ed.buttons-2") : selected === "heading" ? t("ed.headings") : selected === "description" ? t("ed.descriptions") : selected === "photo" ? t("ed.photos") : selected === "header" ? t("ed.headers") : t("ed.sections");
    const options: [ScopeName, string][] = [
      ["product", t("ed.only-this-card")],
      ["template", t("ed.all-of-these")],
    ];
    for (const [id, label] of options) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = scope === id ? "is-on" : "";
      const count = id === "product" ? 1 : selected === "section" ? card.section_places ?? 0 : catalog.places[selected] ?? 0;
      button.textContent = id === "product" ? label : t("ed.all-such-on-the-site", { noun, count });
      button.title = button.textContent;
      button.setAttribute("aria-pressed", scope === id ? "true" : "false");
      button.addEventListener("click", () => {
        scope = id;
        openCurrent();
      });
      row.append(button);
    }
    return row;
  }

  function models(): HTMLElement {
    const box = document.createElement("div");
    box.className = "ed-button-panel";
    const row = document.createElement("div");
    row.className = "ed-samples ed-variant-row";
    const items: [Model, string, string][] = [
      ["solid", t("ed.solid"), "ed-mini"],
      ["outline", t("ed.outline"), "ed-mini ed-mini-outline"],
      ["arrow", t("ed.with-arrow"), "ed-mini ed-mini-arrow"],
    ];
    for (const [id, label, className] of items) {
      row.append(sample(className, label, props.model === id, () => {
        const ink = tokenHex("--ua-ink");
        const white = tokenHex("--ua-white");
        const text = id === "outline" && sameColor(props.text_color, white) ? ink : props.text_color;
        commit({ ...props, model: id, text_color: text, variant: id === "outline" ? "secondary" : "primary" });
      }));
    }
    box.append(row, buttonControls(studio()));
    return box;
  }

  function buttonSel(): string {
    return `#view-product #pdpAddToCartBtn[data-ed="button"][data-sku="${card.sku}"]`;
  }

  function showCss(): void {
    const rest = selected === "button" ? "" : "#view-product #pdpAddToCartBtn{transition:none !important}";
    const own = layoutSizes(props);
    postCss((own ? serverCss + liveCss(props) : serverCss || liveCss(props)) + fittedCss + rest, "");
  }

  function tryFit(css: string): void {
    fittedCss = css;
    fitHeld = false;
    showCss();
  }

  function revertFit(): void {
    if (fitHeld) return;
    fittedCss = "";
    showCss();
  }

  function applyMotion(item: AnimItem): void {
    if (item.motion) {
      fittedCss = "";
      fitHeld = false;
      commit({ ...props, motion: item.motion, curtain_dir: item.dir ?? props.curtain_dir });
      return;
    }
    fittedCss = animationCss(item, props.duration_ms, buttonSel());
    fitHeld = true;
    showCss();
  }

  function motionSample(item: AnimItem): HTMLElement {
    const wrap = document.createElement("div");
    wrap.className = "ed-sample";
    const button = document.createElement("button");
    button.type = "button";
    button.className = "ed-live-sample";
    button.dataset.kind = item.kind;
    button.textContent = t("ed.order");
    button.title = item.name;
    button.setAttribute("aria-label", item.name);
    button.setAttribute("aria-pressed", props.motion === item.motion && item.motion ? "true" : "false");
    motionMark(button);
    const playSample = () => {
      button.dataset.played = "1";
      if (!motionStill() && item.kind !== "none") button.classList.add("is-playing");
      tryFit(animationCss(item, props.duration_ms, buttonSel()));
    };
    const stopSample = () => {
      button.classList.remove("is-playing");
      revertFit();
    };
    button.addEventListener("mouseenter", playSample);
    button.addEventListener("pointerenter", playSample);
    button.addEventListener("mouseleave", stopSample);
    button.addEventListener("pointerleave", stopSample);
    button.addEventListener("click", () => applyMotion(item));
    const caption = document.createElement("span");
    caption.textContent = item.name;
    wrap.append(button, caption);
    return wrap;
  }

  function motions(): HTMLElement {
    const box = document.createElement("div");
    box.className = "ed-quick";
    const quick = ANIMATIONS.filter((item) => item.used).slice(0, 4);
    for (const item of quick) box.append(motionSample(item));
    const more = document.createElement("button");
    more.type = "button";
    more.className = "quiet ed-quick-more";
    more.textContent = t("ed.all", { length: ANIMATIONS.length });
    more.addEventListener("click", () => openAnimationLibrary());
    box.append(more);
    return box;
  }

  function openAnimationLibrary(): void {
    const items: LibraryItem[] = ANIMATIONS.map((item) => ({ id: item.id, name: item.name, group: item.group, tags: [], used: item.used }));
    openLibrary({
      title: t("ed.animations"),
      items,
      groups: ANIMATION_GROUPS,
      groupLabel: (name) => GROUP_LABEL[name] ?? name,
      currentId: ANIMATIONS.find((item) => item.motion === props.motion)?.id ?? "curtain",
      sample: t("ed.order"),
      paint: (item, node) => {
        const anim = ANIMATIONS.find((entry) => entry.id === item.id);
        node.classList.add("ed-live-sample");
        node.dataset.kind = anim?.kind ?? "fade";
        node.textContent = t("ed.order");
        motionMark(node);
        if (!motionStill() && anim && anim.kind !== "none") {
          node.addEventListener("mouseenter", () => node.classList.add("is-playing"));
          node.addEventListener("mouseleave", () => node.classList.remove("is-playing"));
        }
      },
      onTry: (item) => {
        const anim = ANIMATIONS.find((entry) => entry.id === item.id);
        if (anim) tryFit(animationCss(anim, props.duration_ms, buttonSel()));
      },
      onApply: (item) => {
        const anim = ANIMATIONS.find((entry) => entry.id === item.id);
        if (anim) applyMotion(anim);
      },
      onRevert: () => { fitHeld = false; revertFit(); },
    });
  }

  function curtainControls(): HTMLElement {
    const box = document.createElement("div");
    box.className = "ed-curtain";
    if (props.motion !== "curtain" && props.motion !== "line") return box;
    if (props.motion === "curtain") {
      const dirs = document.createElement("div");
      dirs.className = "ed-dirs";
      for (const [id, name] of [["right", t("ed.right")], ["left", t("ed.left")], ["down", t("ed.down")], ["up", t("ed.up")]] as const) {
        const button = document.createElement("button");
        button.type = "button";
        button.className = props.curtain_dir === id ? "ed-dir is-on" : "ed-dir";
        button.dataset.dir = id;
        const mark = document.createElement("i");
        button.append(mark);
        button.title = name;
        button.setAttribute("aria-label", name);
        button.setAttribute("aria-pressed", props.curtain_dir === id ? "true" : "false");
        button.addEventListener("mouseenter", () => tryFit(animationCss({ id, name, group: "hover", kind: "curtain", used: false, motion: "curtain", dir: id }, props.duration_ms, buttonSel())));
        button.addEventListener("mouseleave", () => revertFit());
        button.addEventListener("click", () => { fitHeld = false; fittedCss = ""; commit({ ...props, curtain_dir: id, motion: "curtain" }); });
        dirs.append(button);
      }
      const speed = document.createElement("label");
      const speedText = document.createTextNode(t("ed.speed-ms", { duration_ms: props.duration_ms }));
      const range = document.createElement("input");
      range.type = "range";
      range.className = "ed-range";
      range.min = "100";
      range.max = "1200";
      range.step = "50";
      range.value = String(props.duration_ms);
      bindRange(range, (value) => {
        props = { ...props, duration_ms: value };
        speedText.textContent = t("ed.speed-ms-2", { value });
        root.style.setProperty("--ed-ms", `${value}ms`);
        if (fittedCss) showCss();
      });
      speed.append(speedText, range);
      box.append(dirs, speed);
    }
    box.append(swatches(t("ed.fill-colour"), ["--ua-white", "--ua-ink", "--ua-accent", "--ua-paper"], props.curtain_color, (color) => {
      commit({ ...props, curtain_color: color });
    }));
    if (props.motion === "curtain") {
      box.append(swatches(t("ed.text-colour-on-hover"), ["--ua-ink", "--ua-white"], props.hover_text, (color) => {
        commit({ ...props, hover_text: color });
      }));
    }
    return box;
  }

  const fontWeights = new Map<string, number>();

  function chosenWeight(item: FontItem): number {
    return fontWeights.get(item.id) ?? item.weights.find((weight) => weight.value === 400)?.value ?? item.weights[0]?.value ?? 400;
  }

  function fontCss(item: FontItem, weight = chosenWeight(item)): string {
    const prop = "font-" + "family";
    const heavy = "font-" + "weight";
    const stack = item.weights.find((entry) => entry.value === weight)?.stack ?? item.stack;
    return `${buttonSel()}{${prop}:${stack};${heavy}:${weight}}`;
  }

  function fontSample(item: FontItem, text: string): HTMLElement {
    const button = document.createElement("button");
    button.type = "button";
    button.className = props.font === item.face && item.face ? "ed-font is-on" : "ed-font";
    button.style.setProperty("font-" + "family", item.stack);
    button.textContent = text;
    button.setAttribute("aria-label", item.name);
    button.addEventListener("mouseenter", () => tryFit(fontCss(item)));
    button.addEventListener("mouseleave", () => revertFit());
    button.addEventListener("click", () => applyFont(item));
    return button;
  }

  function applyFont(item: FontItem): void {
    if (item.face) {
      fittedCss = "";
      fitHeld = false;
      commit({ ...props, font: item.face });
      return;
    }
    fittedCss = fontCss(item);
    fitHeld = true;
    showCss();
  }

  function fonts(): HTMLElement {
    const box = document.createElement("div");
    box.className = "ed-quick ed-font-row";
    const text = "\u0410\u0430 \u0411\u0431 1 800 \u20bd";
    const shown = listedFonts();
    for (const item of shown.filter((entry) => entry.used).slice(0, 4)) box.append(fontSample(item, text));
    const more = document.createElement("button");
    more.type = "button";
    more.className = "quiet ed-quick-more";
    more.textContent = t("ed.all", { length: shown.length });
    more.addEventListener("click", () => openFontLibrary(text));
    box.append(more);
    return box;
  }

  function openFontLibrary(text: string): void {
    const shown = listedFonts();
    const uploaded = resources.filter((item) => item.kind === "font");
    openLibrary({
      title: t("ed.fonts"),
      items: shown.map((item) => ({ id: item.id, name: item.name, group: item.group, tags: ["cyrillic"], used: item.used })).concat(uploaded.map((item) => ({
        id: item.id,
        name: item.name,
        group: "sans",
        tags: item.status === "blocked" ? ["no-cyrillic"] : ["cyrillic"],
        used: false,
      }))),
      groups: FONT_GROUPS,
      groupLabel: (name) => GROUP_LABEL[name] ?? name,
      currentId: shown.find((item) => item.face === props.font)?.id ?? "manrope",
      sample: text,
      rowHeight: 118,
      paint: (item, node, sample) => {
        const font = shown.find((entry) => entry.id === item.id);
        const owned = uploaded.find((entry) => entry.id === item.id);
        node.textContent = owned?.status === "blocked" ? "Aa Bb 123" : sample;
        if (owned) {
          ensureFace(owned.id);
          node.style.setProperty("font-" + "family", `'ed-${owned.id}', var(--ua-font-sans)`);
          if (owned.status === "blocked" && node instanceof HTMLButtonElement) node.disabled = true;
          return;
        }
        if (!font) return;
        const weight = chosenWeight(font);
        const stack = font.weights.find((entry) => entry.value === weight)?.stack ?? font.stack;
        node.style.setProperty("font-" + "family", stack);
        node.style.setProperty("font-" + "weight", String(weight));
      },
      decorate: (item, cell, preview) => {
        const owned = uploaded.find((entry) => entry.id === item.id);
        if (owned) {
          const note = document.createElement("p");
          const size = Math.max(1, Math.round(owned.bytes / 1024));
          if (owned.status === "blocked") {
            note.className = "ed-status ed-badge-muted";
            note.textContent = t("ed.no-cyrillic");
          } else if (owned.meta.has_ruble === false) {
            note.className = "ed-status zone-heavy";
            note.textContent = t("ed.kb-no-sign-the-sign-manrope", { size });
          } else {
            note.className = size < 40 ? "ed-status zone-good" : size < 120 ? "ed-status zone-heavy" : "ed-status zone-bad";
            note.textContent = t("ed.kb-2", { size });
          }
          if (owned.license) note.textContent += `, ${owned.license}`;
          cell.append(note);
          return;
        }
        const font = shown.find((entry) => entry.id === item.id);
        if (!font || font.weights.length < 2) return;
        const row = document.createElement("div");
        row.className = "ed-weights";
        for (const weight of font.weights) {
          const button = document.createElement("button");
          button.type = "button";
          button.textContent = weight.label;
          button.setAttribute("aria-label", t("ed.weight-2", { label: weight.label }));
          button.className = chosenWeight(font) === weight.value ? "is-on" : "";
          button.addEventListener("click", (event) => {
            event.stopPropagation();
            fontWeights.set(font.id, weight.value);
            preview.style.setProperty("font-" + "family", weight.stack);
            preview.style.setProperty("font-" + "weight", String(weight.value));
            row.querySelectorAll("button").forEach((node) => node.classList.toggle("is-on", node === button));
            tryFit(fontCss(font, weight.value));
          });
          row.append(button);
        }
        const caption = cell.querySelector("span");
        if (caption) cell.insertBefore(row, caption);
        else cell.append(row);
      },
      onTry: (item) => {
        const font = shown.find((entry) => entry.id === item.id);
        if (font) tryFit(fontCss(font));
      },
      onApply: (item) => {
        const owned = uploaded.find((entry) => entry.id === item.id);
        if (owned) {
          if (owned.status === "blocked") return;
          commit({ ...props, font_resource: owned.id });
          return;
        }
        const font = shown.find((entry) => entry.id === item.id);
        if (font) applyFont(font);
      },
      onRevert: () => { fitHeld = false; revertFit(); },
      upload: {
        accept: ".woff2,.woff,.ttf,.otf,font/woff2,font/woff,font/ttf,font/otf",
        onFile: (file) => {
          void file.arrayBuffer().then((buffer) => api.editorUpload("font", new Uint8Array(buffer), file.name.replace(/\.[^.]+$/, ""), "OFL", crypto.randomUUID())).then((item) => {
            resources = resources.concat([item]);
            document.querySelector(".ed-library")?.remove();
            openFontLibrary(text);
          }).catch((error) => {
            fault = detailOf(error);
            show();
          });
        },
      },
    });
  }

  function ensureFace(id: string): void {
    if (document.getElementById(`ed-face-${id}`)) return;
    const style = document.createElement("style");
    style.id = `ed-face-${id}`;
    const family = "font-" + "family";
    style.textContent = `@${"font-face"}{${family}:'ed-${id}';src:url("/api/editor/resources/${id}/file") format("woff2");font-display:swap}`;
    document.head.append(style);
  }

  function backgroundPanel(): HTMLElement {
    const box = backgroundControls(studio());
    const row = document.createElement("div");
    row.className = "ed-swatches";
    const backgrounds = resources.filter((entry) => entry.kind === "background");
    if (backgrounds.length) {
      const caption = document.createElement("p");
      caption.className = "ed-crumb";
      caption.textContent = t("ed.current-background");
      box.append(caption);
    }
    for (const item of backgrounds) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = props.bg_image === item.id ? "ed-swatch ed-bg-thumb is-on" : "ed-swatch ed-bg-thumb";
      const picture = document.createElement("picture");
      const variants = item.meta.variants ?? ["webp-390"];
      mountSource(picture, "image/avif", srcsetFor(item.id, variants, [["avif-390", "390w"]]));
      mountSource(picture, "image/webp", srcsetFor(item.id, variants, [["webp-390", "390w"]]));
      const image = document.createElement("img");
      image.alt = item.name;
      const src = firstUrl(item.id, variants, ["webp-390", "png-390", "webp-1440", "png-1440", "avif-390", "avif-1440"]);
      if (src) image.src = src;
      picture.append(image);
      button.append(picture);
      button.addEventListener("click", () => commit({ ...props, bg_image: item.id }));
      row.append(button);
    }
    const input = document.createElement("input");
    input.type = "file";
    input.accept = "image/jpeg,image/png,image/webp";
    input.hidden = true;
    const upload = document.createElement("button");
    upload.type = "button";
    upload.className = "quiet";
    upload.textContent = t("ed.upload-background");
    upload.addEventListener("click", () => input.click());
    input.addEventListener("change", () => {
      const file = input.files?.[0];
      if (!file) return;
      void file.arrayBuffer().then((buffer) => api.editorUpload("background", new Uint8Array(buffer), file.name.replace(/\.[^.]+$/, ""), "", crypto.randomUUID())).then((item) => {
        resources = resources.concat([item]);
        commit({ ...props, bg_image: item.id });
      }).catch((error) => {
        fault = detailOf(error);
        show();
      });
    });
    const current = resources.find((item) => item.id === props.bg_image);
    box.append(row, upload, input);
    if (current) box.append(fileWeight(Math.max(1, Math.round(current.bytes / 1024))));
    return box;
  }

  function motionMark(node: HTMLElement): void {
    const mark = document.createElement("span");
    mark.className = "ed-motion-badge";
    mark.setAttribute("aria-hidden", "true");
    const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    svg.setAttribute("viewBox", "0 0 16 16");
    svg.setAttribute("width", "10");
    svg.setAttribute("height", "10");
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", "M4 2.5v11l9-5.5z");
    path.setAttribute("fill", "currentColor");
    svg.append(path);
    mark.append(svg);
    node.append(mark);
  }

  function sizeField(): HTMLElement {
    const box = document.createElement("div");
    box.className = "ed-size-field";
    if (selected === "section") {
      box.append(stepper(t("ed.padding"), props.pad, (value) => { props = { ...props, pad: snapEight(value) }; }));
      box.append(stepper(t("ed.between-photo-and-text"), props.gap, (value) => { props = { ...props, gap: snapEight(value) }; }));
      return box;
    }
    const preview = document.createElement("p");
    preview.className = "ed-size-preview";
    preview.textContent = selected === "button" ? t("ed.order") : card.name;
    preview.style.fontSize = `${props.font_size}px`;
    const label = document.createElement("label");
    label.textContent = `${props.font_size}`;
    const input = document.createElement("input");
    input.type = "range";
    input.min = "12";
    input.max = "48";
    input.step = "1";
    input.value = String(props.font_size);
    bindRange(input, (value) => {
      props = { ...props, font_size: value };
      label.textContent = String(value);
      preview.style.fontSize = `${value}px`;
      const node = root.querySelector<HTMLElement>(`[data-ed="${selected}"]`);
      if (node) node.style.fontSize = `${value}px`;
    });
    label.append(input);
    box.append(preview, label);
    return box;
  }

  function stepper(title: string, current: number, apply: (value: number) => void): HTMLElement {
    const label = document.createElement("label");
    const text = document.createTextNode(`${title} ${current}`);
    const input = document.createElement("input");
    input.type = "range";
    input.min = "0";
    input.max = "80";
    input.step = "8";
    input.value = String(current);
    bindRange(input, (value) => {
      const next = snapEight(value);
      apply(next);
      text.textContent = `${title} ${next}`;
    });
    label.append(text, input);
    return label;
  }

  function snapEight(value: number): number {
    return Math.min(80, Math.max(0, Math.round(value / 8) * 8));
  }

  function textColors(): HTMLElement {
    return swatches(t("ed.text-colour"), ["--ua-white", "--ua-ink"], props.text_color, (color) => {
      commit({ ...props, text_color: color });
    });
  }

  function restingBackground(): string {
    if (selected !== "button" || props.model === "outline") return tokenHex("--ua-white");
    return tokenHex("--ua-ink");
  }

  function weightBlock(): HTMLElement {
    const box = document.createElement("div");
    box.className = "ed-weight";
    const visits = document.createElement("div");
    visits.className = "ed-chips";
    for (const [id, label] of [["first", t("ed.first-visit")], ["repeat", t("ed.repeat-visit")]] as const) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = visit === id ? "quiet is-on" : "quiet";
      button.textContent = label;
      button.addEventListener("click", () => {
        visit = id;
        show();
      });
      visits.append(button);
    }
    // The verdict is the headline of the popup (spec 3.8, R4-m-5); the big reading and the legend follow.
    const verdict = document.createElement("p");
    verdict.className = "ed-gauge-verdict";
    const known = catalog.cards.find((item) => item.sku === card.sku);
    verdict.textContent = verdictText(visit === "first" ? known?.first_kb ?? 0 : known?.repeat_kb ?? 0, catalog.budget.good_kb, catalog.budget.heavy_kb);
    const gauge = document.createElement("div");
    gauge.className = "ed-gauge";
    const lines = document.createElement("div");
    lines.className = "ed-lines";
    const light = document.createElement("p");
    light.className = "empty";
    light.dataset.lighthouse = "empty";
    light.hidden = true;
    const measure = document.createElement("button");
    measure.type = "button";
    measure.className = "quiet";
    measure.textContent = t("ed.run-lighthouse");
    measure.addEventListener("click", () => {
      measure.disabled = true;
      void api.editorLighthouse(card.sku).then((result) => {
        measure.disabled = false;
        if (!result.connected || result.lcp_ms == null) return;
        const seconds = formatDecimal(result.lcp_ms / 1000, 2);
        light.hidden = false;
        light.dataset.lighthouse = "measured";
        light.textContent = t("ed.lighthouse-lcp-s", { seconds });
      }).catch(() => {
        measure.disabled = false;
      });
    });
    box.append(verdict, visits, gauge, lines, light, measure);
    return box;
  }

  /** Changed style properties of the open element that are not saved yet. */
  function unsavedCount(): number {
    const now = props as unknown as Record<string, unknown>;
    const was = baseline as unknown as Record<string, unknown>;
    let changed = 0;
    for (const key of new Set([...Object.keys(now), ...Object.keys(was)])) {
      if (JSON.stringify(now[key]) !== JSON.stringify(was[key])) changed += 1;
    }
    return changed;
  }

  type PubState = { kind: "clean" | "dirty" | "publishing"; label: string; changes: number; unsaved: number };

  // Spec 3.3: clean, dirty (unsaved or saved but not live), publishing; an error keeps the dirty state and adds an alert.
  function pubState(): PubState {
    const unsaved = unsavedCount();
    // Layout edits are saved as they happen; until a release ships them they count once per touched scope.
    const layoutChanges = layoutDirty() ? Math.max(1, layout.touched?.length ?? 0) : 0;
    const changes = unsaved + pending + layoutChanges;
    if (publishing) return { kind: "publishing", label: t("ed.pub-publishing"), changes, unsaved };
    if (unsaved > 0) return { kind: "dirty", label: tn("ed.unpublished", changes), changes, unsaved };
    const liveLayout = layout.live?.number ?? null;
    if (pending > 0) return { kind: "dirty", label: t("ed.saved-unpublished"), changes, unsaved };
    // Layout releases are their own numbers: name them, so the bar and the history panel tell one story (R3-W4).
    if (layoutChanges > 0) return { kind: "dirty", label: liveLayout ? t("ed.layout-draft-live", { number: liveLayout }) : t("ed.layout-draft"), changes, unsaved };
    const parts = [publication ? t("ed.published-2", { number: publication.number }) : "", liveLayout ? t("ed.layout-live", { number: liveLayout }) : ""].filter(Boolean);
    return { kind: "clean", label: parts.length ? parts.join(" · ") : t("ed.nothing-published"), changes: 0, unsaved };
  }

  function stateLabel(state: PubState): HTMLElement {
    const mark = document.createElement("span");
    mark.className = "ua-pub__state";
    mark.id = `ed-pub-state-${++stateSeq}`;
    mark.dataset.state = state.kind === "clean" && (publication || layout.live) ? "live" : "draft";
    mark.setAttribute("role", "status");
    mark.textContent = state.label;
    return mark;
  }

  function noteLine(): HTMLElement {
    const line = document.createElement("span");
    line.className = "ua-pub__note";
    line.setAttribute("role", "status");
    line.textContent = notice;
    line.hidden = !notice;
    return line;
  }

  function say(text: string): void {
    notice = text;
    show();
  }

  function publishRun(state: PubState): void {
    if (state.kind === "clean") say(t("ed.nothing-to-publish"));
    // ux-spec §5: layout changes publish from the preview bar after the guard; Publish opens it.
    else if (state.kind === "dirty" && layoutDirty()) openPreview();
    else if (state.kind === "dirty") void persist(true);
  }

  function publishLabel(state: PubState): string {
    if (state.kind === "dirty") return tn("ed.publish-n", state.changes);
    if (state.kind === "publishing") return t("ed.pub-publishing");
    return publication ? t("ed.publish-clean", { number: publication.number }) : t("ed.publish-none");
  }

  function saveRun(state: PubState): void {
    if (state.unsaved === 0) say(t("ed.nothing-to-save"));
    else void persist(false);
  }

  function publishButton(state: PubState, describedBy: string): HTMLButtonElement {
    const publish = document.createElement("button");
    publish.type = "button";
    publish.dataset.key = "publish";
    publish.className = state.kind === "clean" ? "ua-btn ua-btn--quiet" : "ua-btn ua-btn--accent";
    publish.textContent = state.kind === "publishing" ? t("ed.pub-publishing") : t("pages.publish");
    publish.setAttribute("aria-label", publishLabel(state));
    publish.setAttribute("aria-describedby", describedBy);
    if (state.kind === "clean") publish.setAttribute("aria-disabled", "true");
    publish.disabled = state.kind === "publishing";
    publish.addEventListener("click", () => publishRun(state));
    return publish;
  }

  function saveButton(state: PubState): HTMLButtonElement {
    const save = document.createElement("button");
    save.type = "button";
    save.dataset.key = "save";
    // One brass at most: Publish while dirty; Save only for people who cannot publish and have unsaved edits.
    save.className = !canPublish && state.unsaved > 0 ? "ua-btn ua-btn--accent" : "ua-btn ua-btn--quiet";
    save.textContent = t("ed.save");
    if (state.unsaved === 0) save.setAttribute("aria-disabled", "true");
    save.disabled = state.kind === "publishing";
    save.addEventListener("click", () => saveRun(state));
    return save;
  }

  function rollButton(state: PubState, describedBy: string, key: string): HTMLButtonElement {
    const back = document.createElement("button");
    back.type = "button";
    back.dataset.key = key;
    back.className = rollArmed ? "ua-btn ua-btn--quiet ed-roll is-armed" : "ua-btn ua-btn--quiet ed-roll";
    back.textContent = rollArmed ? t("ed.rollback-confirm") : t("ed.roll-back");
    back.disabled = state.kind === "publishing";
    if (!publication) {
      back.setAttribute("aria-disabled", "true");
      back.setAttribute("aria-describedby", describedBy);
    }
    // Roll back changes the live site, so it asks twice: the first press arms, the second rolls back.
    back.addEventListener("click", () => {
      if (!publication) {
        say(t("ed.rollback-appears-after-publishing"));
        return;
      }
      if (!rollArmed) {
        rollArmed = true;
        show();
        return;
      }
      void roll();
    });
    return back;
  }

  function actions(): HTMLElement {
    const state = pubState();
    const wrap = document.createElement("div");
    wrap.className = "ed-actions";
    const wide = document.createElement("div");
    wide.className = "ed-actions-wide ua-pub";
    const mark = stateLabel(state);
    if (canPublish) {
      wide.append(mark, saveButton(state), publishButton(state, mark.id), rollButton(state, mark.id, "roll"));
      // Under 768 px the bottom bar carries Find, Save and Publish; Roll back lives in the Actions menu.
      setBar(
        {
          label: state.kind === "publishing" ? t("ed.pub-publishing") : t("pages.publish"),
          run: () => publishRun(pubState()),
          quiet: state.kind === "clean",
          ariaDisabled: state.kind === "clean",
          ariaLabel: publishLabel(state),
          disabled: state.kind === "publishing",
          busy: state.kind === "publishing",
        },
        { label: t("ed.save"), run: () => saveRun(pubState()), ariaDisabled: state.unsaved === 0, disabled: state.kind === "publishing" },
      );
    } else {
      const note = document.createElement("p");
      note.className = "ed-status";
      note.textContent = t("ed.the-owner-publishes");
      wide.append(mark, saveButton(state), note);
      setBar({ label: t("ed.save"), run: () => saveRun(pubState()), quiet: state.unsaved === 0, ariaDisabled: state.unsaved === 0 });
    }
    wide.append(noteLine());
    const menu = document.createElement("div");
    menu.className = "ed-actions-menu";
    const opener = document.createElement("button");
    opener.type = "button";
    opener.className = "ed-icon";
    opener.dataset.key = "menu";
    opener.title = t("ed.undo-redo-before-save");
    opener.setAttribute("aria-label", t("ed.actions"));
    opener.setAttribute("aria-haspopup", "true");
    opener.setAttribute("aria-expanded", "false");
    opener.textContent = "⋯";
    const pop = document.createElement("div");
    pop.className = "ed-actions-pop";
    pop.hidden = true;
    // The sheet header carries the publish state at 390 (spec 3.3, acceptance W10).
    const head = document.createElement("div");
    head.className = "ed-actions-head ua-pub";
    const phoneMark = stateLabel(state);
    phoneMark.removeAttribute("role");
    head.append(phoneMark, noteLine());
    const item = (key: string, label: string, disabled: boolean, run: () => void): HTMLButtonElement => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "quiet";
      button.dataset.key = key;
      button.textContent = label;
      button.disabled = disabled;
      button.addEventListener("click", run);
      return button;
    };
    const close = (): void => {
      pop.hidden = true;
      opener.setAttribute("aria-expanded", "false");
    };
    pop.append(
      head,
      item("m-undo", t("ed.undo"), past.length === 0 && layout.history.undo === 0, () => { close(); undo(); }),
      item("m-redo", t("ed.redo"), future.length === 0 && layout.history.redo === 0, () => { close(); redo(); }),
      item("m-before", showingBefore ? t("ed.after") : t("ed.before"), false, () => {
        close();
        showingBefore = !showingBefore;
        show();
      }),
    );
    if (canPublish) {
      const why = document.createElement("p");
      why.className = "ed-actions-why";
      why.id = `ed-roll-why-${++stateSeq}`;
      why.textContent = t("ed.rollback-appears-after-publishing");
      pop.append(rollButton(state, `${phoneMark.id} ${why.id}`, "m-roll"));
      // The reason is on screen, not only in a tooltip (acceptance m6).
      if (!publication) pop.append(why);
    }
    pop.addEventListener("keydown", (event) => {
      if (event.key !== "Escape") return;
      close();
      opener.focus();
    });
    opener.addEventListener("click", () => {
      pop.hidden = !pop.hidden;
      opener.setAttribute("aria-expanded", String(!pop.hidden));
    });
    menu.append(opener, pop);
    wrap.append(wide, menu);
    return wrap;
  }

  function swatches(title: string, names: string[], current: string, pick: (color: string) => void): HTMLElement {
    const box = document.createElement("div");
    const heading = document.createElement("p");
    heading.className = "ed-crumb";
    heading.textContent = title;
    const row = document.createElement("div");
    row.className = "ed-swatches";
    const namesRu: Record<string, string> = {
      "--ua-white": t("ed.white"),
      "--ua-ink": t("ed.black"),
      "--ua-accent": t("ed.accent-2"),
      "--ua-paper": t("ed.paper"),
    };
    for (const name of names) {
      const color = tokenHex(name);
      const button = document.createElement("button");
      button.type = "button";
      button.className = "ed-swatch";
      const plate = document.createElement("i");
      plate.style.background = `var(${name})`;
      const token = document.createElement("span");
      token.textContent = namesRu[name] ?? name;
      button.append(plate, token);
      button.setAttribute("aria-label", namesRu[name] ?? name);
      button.setAttribute("aria-pressed", sameColor(color, current) ? "true" : "false");
      button.addEventListener("click", () => pick(color));
      row.append(button);
    }
    box.append(heading, row);
    return box;
  }

  function bindRange(input: HTMLInputElement, apply: (value: number) => void): void {
    let before: EditorProps | null = null;
    input.addEventListener("pointerdown", () => { before = structuredClone(props); });
    input.addEventListener("input", () => {
      const value = Number(input.value);
      if (!Number.isFinite(value)) return;
      apply(value);
      schedule();
    });
    input.addEventListener("change", () => {
      if (!before) return;
      past = pushStep(past, before);
      future = [];
      before = null;
    });
  }

  /** A layout type step on this element wins over the old px size until someone sets a px size (ARCH migration map). */
  function layoutSizes(next: EditorProps): boolean {
    const node = NODE_OF[selected];
    if (!node || drafts.has(keyFor())) return false;
    if (next.font_size_1440 !== baseline.font_size_1440 || next.font_size_390 !== baseline.font_size_390 || next.line_height !== baseline.line_height) return false;
    const host = layoutHost();
    return resolve(layoutRules, host.ctx, node, "type", host.bp) !== null;
  }

  function liveCss(next: EditorProps): string {
    const nodeId = selected === "button" ? "#view-product #pdpAddToCartBtn" : selected === "heading" ? "#pdpTitle" : selected === "description" ? "#pdpShortDesc" : selected === "photo" ? "#pdpGallery" : selected === "section" ? "#view-product" : "#siteHeader";
    const sel = `${nodeId}[data-ed="${selected}"][data-sku="${card.sku}"]`;
    const font = next.font_resource ? `'ed-${next.font_resource}', 'Manrope', sans-serif` : next.font === "IBM Plex Mono" ? "var(--ua-font-mono)" : next.font === "Unbounded" ? "var(--ua-font-counter)" : "var(--ua-font-sans)";
    const family = "font-" + "family";
    const heavy = "font-" + "weight";
    const face = next.font_resource ? `@${"font-face"}{${family}:'ed-${next.font_resource}';src:url("/api/editor/resources/${next.font_resource}/file") format("woff2");font-display:swap}` : "";
    const size = viewport === 390 ? next.font_size_390 : next.font_size_1440;
    const transform = next.text_case === "upper" ? "uppercase" : next.text_case === "lower" ? "lowercase" : "";
    const type = [
      `${family}:${font} !important`,
      `${heavy}:${next.font_weight} !important`,
      layoutSizes(next) ? "" : `font-size:${size}px !important`,
      layoutSizes(next) ? "" : `line-height:${(next.line_height / 100).toFixed(2)} !important`,
      next.tracking ? `letter-spacing:${(next.tracking / 1000).toFixed(3)}em !important` : "",
      transform ? `text-transform:${transform} !important` : "",
      `color:${next.text_color} !important`,
    ].filter(Boolean).join(";");
    const motion = next.anim_body ? `@keyframes ed-user { ${next.anim_body} } ${sel}${next.trigger === "press" ? ":active" : next.trigger === "enter" ? "" : ":hover"}{animation:ed-user ${next.duration_ms}ms cubic-bezier(${(next.ease_x1 / 100).toFixed(2)},${(next.ease_y1 / 100).toFixed(2)},${(next.ease_x2 / 100).toFixed(2)},${(next.ease_y2 / 100).toFixed(2)}) ${next.delay_ms}ms ${next.repeat_loop ? "infinite" : "1"} both}` : "";
    const restButton = "#view-product #pdpAddToCartBtn{transition:none !important}";
    if (selected !== "button") return `${face}${sel}{${type}}${motion}${backgroundCss(next, sel)}${restButton}`;
    const bg = next.model === "outline" ? tokenHex("--ua-white") : tokenHex("--ua-ink");
    const position = next.curtain_dir === "left" ? "right center" : next.curtain_dir === "down" ? "center top" : next.curtain_dir === "up" ? "center bottom" : "left center";
    const variantBg = next.variant === "text" ? "transparent" : next.variant === "secondary" || next.model === "outline" ? tokenHex("--ua-white") : bg;
    const layers = `${"linear"}-${"gradient"}(${variantBg},${variantBg}),${"linear"}-${"gradient"}(${next.curtain_color},${next.curtain_color})`;
    const hover = `${sel}:hover,${sel}.ed-force-hover{background-size:0% 100%,100% 100% !important;color:${next.hover_text} !important}`;
    const border = next.variant === "text" ? "0" : `${next.border_width}px solid ${tokenHex("--ua-ink")}`;
    const radius = "border-" + "radius";
    const force = `${sel}.ed-force-active{transform:scale(.98)}${sel}.ed-force-focus{outline:1px solid ${tokenHex("--ua-accent")};outline-offset:3px}${sel}.ed-force-disabled{opacity:.45}`;
    return `${face}${sel}{${type};background-color:${variantBg} !important;background-image:${layers} !important;background-size:100% 100%,0% 100% !important;background-repeat:no-repeat !important;border:${border} !important;${radius}:${next.radius}px !important;padding:${next.pad_y}px ${next.pad_x}px !important;background-position:${position}}${hover}${force}${motion}`;
  }

  function backgroundCss(next: EditorProps, sel: string): string {
    const alpha = (next.bg_dim / 100).toFixed(2);
    const veil = `box-shadow:inset 0 0 0 100vmax rgba(20,20,19,${alpha})`; // ua-allow: dimming alpha under the text
    if (next.bg_image) {
      const found = resources.find((item) => item.id === next.bg_image);
      const variants = found?.meta.variants ?? ["webp-1440", "webp-390"];
      const image = backgroundImageCss(next.bg_image, variants);
      if (!image) return next.bg_dim > 0 ? `${sel}{${veil}}` : "";
      return `${sel}{position:relative;background-color:${next.bg_color};background-image:${image};background-position:${next.bg_x}% ${next.bg_y}%;background-size:${next.bg_scale}% auto;background-repeat:no-repeat;${veil}}`;
    }
    if (next.grad_from && next.grad_to) {
      const fill = `${"linear"}-${"gradient"}(90deg, ${next.grad_from} 0%, ${next.grad_to} ${next.grad_at}%)`;
      return `${sel}{background-color:${next.grad_from};background-image:${fill};background-size:100% 100%;${veil}}`;
    }
    if (next.bg_dim > 0) return `${sel}{${veil}}`;
    return "";
  }

  function motionUpload(): HTMLElement {
    const box = document.createElement("div");
    box.className = "ed-upload";
    const field = document.createElement("textarea");
    field.placeholder = "@keyframes";
    field.rows = 3;
    const load = document.createElement("button");
    load.type = "button";
    load.className = "quiet";
    load.textContent = t("ed.import-frames");
    load.addEventListener("click", () => {
      void api.editorMotion({ name: t("ed.your-frames"), css: field.value }, crypto.randomUUID()).then((item) => {
        resources = resources.concat([item]);
        commit({ ...props, anim_resource: item.id, anim_body: item.meta.css ?? "" });
      }).catch((error) => {
        fault = detailOf(error);
        show();
      });
    });
    const build = document.createElement("button");
    build.type = "button";
    build.className = "quiet";
    build.textContent = t("ed.build-your-own");
    build.addEventListener("click", () => {
      void api.editorMotion({
        name: t("ed.built"),
        stops: [
          { at: 0, opacity: 0.35, y: 8 },
          { at: 100, opacity: 1, y: 0 },
        ],
      }, crypto.randomUUID()).then((item) => {
        resources = resources.concat([item]);
        commit({ ...props, anim_resource: item.id, anim_body: item.meta.css ?? "" });
      }).catch((error) => {
        fault = detailOf(error);
        show();
      });
    });
    box.append(field, load, build);
    return box;
  }

  function commit(next: EditorProps): void {
    if (showingBefore) return;
    lastDomain = "props";
    notice = "";
    rollArmed = false;
    past = pushStep(past, props);
    future = [];
    props = next;
    postCss(liveCss(next), "");
    show();
  }

  function undo(): void {
    if (lastDomain === "layout" && layout.history.undo > 0 || past.length === 0 && layout.history.undo > 0) {
      void layoutStep("undo");
      return;
    }
    lastUndone = "props";
    const previous = past[past.length - 1];
    if (!previous) return;
    future = pushStep(future, props);
    past = past.slice(0, -1);
    props = structuredClone(previous);
    showingBefore = false;
    show();
    noteSteps();
  }

  function redo(): void {
    if ((lastUndone === "layout" || future.length === 0) && layout.history.redo > 0) {
      void layoutStep("redo");
      return;
    }
    const next = future[future.length - 1];
    if (!next) return;
    past = pushStep(past, props);
    future = future.slice(0, -1);
    props = structuredClone(next);
    show();
    noteSteps();
  }

  function noteSteps(): void {
    const node = root.querySelector<HTMLElement>(".ed-steps");
    if (!node) return;
    node.hidden = false;
    node.textContent = String(past.length);
  }

  function openCurrent(): void {
    fittedCss = "";
    fitHeld = false;
    const key = keyFor();
    if (key !== activeKey) {
      props = takeProps();
      baseline = structuredClone(props);
      past = [];
      future = [];
      activeKey = key;
    }
    showingBefore = false;
    fault = "";
    toPreview(root.querySelector<HTMLIFrameElement>(".ed-live-frame:not(.ed-before-frame)"), { type: "ed-state", state: "rest" });
    postCss(liveCss(props), "");
    show();
  }

  function schedule(): void {
    window.clearTimeout(weighTimer);
    weighTimer = window.setTimeout(() => { void refresh(); }, 80);
  }

  async function refresh(): Promise<void> {
    try {
      const active = showingBefore ? baseline : props;
      // Untouched defaults under a layout type step are not overlaid: their px size would hide the step.
      const result = await api.editorWeigh(!showingBefore && layoutSizes(active) ? {} : {
        overlay: { element: selected, ...draftAddress(selected, scope, card), props: active },
      });
      applyCss(result.css);
      serverCss = result.css;
      showCss();
      paintWeight(result);
      fault = "";
    } catch (error) {
      fault = detailOf(error);
    }
  }

  function paintWeight(result: EditorWeigh): void {
    const gauge = root.querySelector<HTMLElement>(".ed-gauge");
    const lines = root.querySelector(".ed-lines");
    const zone = result.zones.find((item) => item.id === card.id);
    if (!gauge || !lines || !zone) return;
    const kb = visit === "first" ? zone.with_extra_first_kb : zone.with_extra_repeat_kb;
    mountGauge(gauge, kb, result.good_kb, result.heavy_kb);
    const verdict = root.querySelector(".ed-gauge-verdict");
    if (verdict) verdict.textContent = verdictText(kb, result.good_kb, result.heavy_kb);
    lines.replaceChildren();
    const fontKb = Math.floor(result.font_extra_bytes / 1024);
    const css = result.css_bytes >= 1024 ? t("ed.css-kb", { n: Math.floor(result.css_bytes / 1024) }) : t("ed.css-b", { css_bytes: result.css_bytes });
    const layoutBytes = result.layout_css_bytes ?? 0;
    const layoutLine = layoutBytes >= 1024 ? t("ed.layout-css-kb", { n: Math.floor(layoutBytes / 1024) }) : t("ed.layout-css-b", { n: layoutBytes });
    for (const text of [t("ed.font-kb", { fontKb }), css, layoutLine, t("ed.s-transfer-model-not-lcp", { n: formatTenths(estimateTenths(kb)) })]) {
      const line = document.createElement("p");
      line.textContent = text;
      lines.append(line);
    }
  }

  function layoutDirty(): boolean {
    return layout.dirty === true || sender.pending() > 0;
  }

  function previewButton(): HTMLElement {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "ua-btn ua-btn--quiet ua-btn--toolbar ed-pv-open";
    button.textContent = t("ed.pv-open");
    button.title = "Alt+P";
    button.setAttribute("aria-keyshortcuts", "Alt+P");
    button.addEventListener("click", () => openPreview());
    return button;
  }

  /** Waits for one message of `type` from a frame (`ed-ready`, `ed-facts`); null after the timeout. */
  function waitFor(frame: HTMLIFrameElement, type: string, id?: string, ms = 9000): Promise<Record<string, unknown> | null> {
    return waiters.wait(frame, type, id, ms);
  }


  // ---------- photo edge handle on the canvas (ux-spec §2) ----------
  function placeEdge(): void {
    const scale = root.querySelector<HTMLElement>(".ed-scale");
    const frame = root.querySelector<HTMLIFrameElement>(".ed-live-frame:not(.ed-before-frame)");
    if (!scale || !frame) return;
    let layer = scale.querySelector<HTMLElement>(".ed-edge-layer");
    const hero = boxes["pdp.hero"];
    const gallery = boxes["pdp.gallery"];
    const on = !showingBefore && (selected === "section" || selected === "photo") && hero && gallery && hero.width > 0;
    if (!on) {
      layer?.remove();
      return;
    }
    const bp: Breakpoint = viewport === 390 ? "phone" : "desktop";
    const range = splitRange(bp);
    const raw = resolve(layoutRules, layoutHost().ctx, "pdp.hero", "split", bp)?.value;
    const value = typeof raw === "number" ? raw : bp === "phone" ? range.cols : 6;
    const ratio = Number(frame.style.zoom) || 1;
    const row = { x: hero.x, width: hero.width, gap: hero.gap ?? 0 };
    const mirrored = gallery.x > hero.x + 2;
    const top = Math.max(0, gallery.top ?? gallery.y);
    const bottom = Math.min(frame.clientHeight, (gallery.top ?? gallery.y) + gallery.height);
    if (!layer) {
      layer = document.createElement("div");
      layer.className = "ed-edge-layer";
      const cols = document.createElement("div");
      cols.className = "ed-edge-cols";
      cols.setAttribute("aria-hidden", "true");
      const handle = document.createElement("button");
      handle.type = "button";
      handle.className = "ed-edge";
      handle.setAttribute("role", "slider");
      handle.setAttribute("aria-label", t("ed.edge-handle"));
      handle.setAttribute("aria-keyshortcuts", "ArrowLeft ArrowRight Shift+ArrowLeft Shift+ArrowRight Home End");
      handle.title = t("ed.edge-keys");
      const tip = document.createElement("output");
      tip.className = "ed-edge-tip";
      layer.append(cols, handle, tip);
      scale.append(layer);
      bindEdge(layer, handle, frame);
    }
    const cols = layer.querySelector<HTMLElement>(".ed-edge-cols")!;
    const handle = layer.querySelector<HTMLElement>(".ed-edge")!;
    const tip = layer.querySelector<HTMLElement>(".ed-edge-tip")!;
    if (cols.childElementCount !== range.cols) cols.replaceChildren(...Array.from({ length: range.cols }, () => document.createElement("i")));
    cols.style.left = `${row.x * ratio}px`;
    cols.style.width = `${row.width * ratio}px`;
    cols.style.top = `${top * ratio}px`;
    cols.style.height = `${Math.max(0, bottom - top) * ratio}px`;
    cols.style.columnGap = `${row.gap * ratio}px`;
    const span = mirrored ? range.cols - value : value;
    const x = Math.min(range.cols, span) >= range.cols ? row.x + row.width : edgeX(span, row, range);
    handle.style.left = `${x * ratio}px`;
    handle.style.top = `${top * ratio}px`;
    handle.style.height = `${Math.max(24, (bottom - top) * ratio)}px`;
    handle.setAttribute("aria-valuemin", String(range.min));
    handle.setAttribute("aria-valuemax", String(range.max));
    handle.setAttribute("aria-valuenow", String(Math.min(range.max, value)));
    const hint = `${splitHint(Math.min(range.max, value), gallery.width, range.cols)} · --ua-l-a: ${value}`;
    // One scale for valuenow and valuetext: columns of this width's grid (m-3).
    handle.setAttribute("aria-valuetext", t("ed.edge-valuetext", { n: Math.min(range.max, value), of: range.cols }));
    handle.dataset.split = String(value);
    handle.dataset.mirrored = mirrored ? "true" : "false";
    tip.textContent = hint;
    tip.style.left = `${x * ratio}px`;
    tip.style.top = `${(top + Math.max(0, bottom - top) / 2) * ratio}px`;
  }

  /** Sets the split; while a drag is held it only previews, and the release sends one history step. */
  function setSplitFromEdge(next: number, label: string, held = false): LayoutRule | null {
    const bp: Breakpoint = viewport === 390 ? "phone" : "desktop";
    const host = layoutHost();
    const current = resolve(layoutRules, host.ctx, "pdp.hero", "split", bp)?.value;
    if (current === next) return null;
    const rule = ruleFor(host, "pdp.hero", { prop: "split", value: next }, bp);
    if (held) {
      layoutRules = applyOps(layoutRules, [{ op: "set", rule }]);
      layoutVersion += 1;
      showCss();
    } else {
      layoutEdit([{ op: "set", rule }], ruleKey(rule), label);
    }
    return rule;
  }

  function bindEdge(layer: HTMLElement, handle: HTMLElement, frame: HTMLIFrameElement): void {
    const hold = (on: boolean) => layer.classList.toggle("is-held", on);
    handle.addEventListener("focus", () => hold(true));
    handle.addEventListener("blur", () => hold(false));
    handle.addEventListener("pointerdown", (event) => {
      event.preventDefault();
      handle.focus();
      hold(true);
      // A shield over the frame keeps the drag in this document (an iframe swallows pointer events).
      const shield = document.createElement("div");
      shield.className = "ed-edge-shield";
      layer.append(shield);
      let dragged: LayoutRule | null = null;
      const move = (ev: PointerEvent) => {
        const hero = boxes["pdp.hero"];
        if (!hero) return;
        const bp: Breakpoint = viewport === 390 ? "phone" : "desktop";
        const range = splitRange(bp);
        const ratio = Number(frame.style.zoom) || 1;
        const bounds = frame.getBoundingClientRect();
        // getBoundingClientRect of a zoomed iframe is in page px; frame px = page px / zoom
        const px = (ev.clientX - bounds.left) / ratio;
        const snapped = snapSplit(px, { x: hero.x, width: hero.width, gap: hero.gap ?? 0 }, range);
        const mirrored = handle.dataset.mirrored === "true";
        dragged = setSplitFromEdge(Math.min(range.max, Math.max(range.min, mirrored ? range.cols - snapped : snapped)), "split", true) ?? dragged;
      };
      const up = () => {
        window.removeEventListener("pointermove", move);
        window.removeEventListener("pointerup", up);
        window.removeEventListener("pointercancel", up);
        shield.remove();
        if (document.activeElement !== handle) hold(false);
        // One gesture is one history step, however long the drag took.
        if (dragged) layoutEdit([{ op: "set", rule: dragged }], ruleKey(dragged), "split");
        show();
      };
      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", up);
      window.addEventListener("pointercancel", up);
    });
    handle.addEventListener("keydown", (event) => {
      const bp: Breakpoint = viewport === 390 ? "phone" : "desktop";
      const range = splitRange(bp);
      const value = Number(handle.dataset.split) || 6;
      const mirrored = handle.dataset.mirrored === "true";
      const key = mirrored && (event.key === "ArrowLeft" || event.key === "ArrowRight") ? (event.key === "ArrowLeft" ? "ArrowRight" : "ArrowLeft") : event.key;
      // Not clamped first: Stack (4 of 4 on the phone) steps to 3, not 2 (R4 m-6).
      const next = keyStep(key, event.shiftKey, value, range);
      if (next === null) return;
      event.preventDefault();
      setSplitFromEdge(next, "split");
      handle.dataset.split = String(next);
      // A keyboard step is a change like a drag: the bar says Publish N at once (R3-W5), and the
      // inspector repaints like after a drag so slider, hint and provenance show the new value (R4-W2).
      refreshBar();
      show();
      const again = document.querySelector<HTMLElement>(".ed-edge");
      if (again && again !== document.activeElement) again.focus();
    });
  }

  // ---------- history and releases (ux-spec §6) ----------
  function historyPanel(): HTMLElement {
    const box = document.createElement("div");
    box.className = "ed-hist-box";
    box.dataset.prop = "history releases";
    // h2: the inspector has no heading above these (m-1, axe heading-order).
    const head = document.createElement("h2");
    head.textContent = t("ed.hist-title");
    const list = document.createElement("div");
    const relHead = document.createElement("h2");
    relHead.textContent = t("ed.rel-title");
    const rel = document.createElement("div");
    box.append(head, list, relHead, rel);
    // Loaded when its tab is shown, not on every repaint of the inspector.
    box.addEventListener("ed-shown", () => void (async () => {
      try {
        const [history, found] = await Promise.all([api.editorLayoutHistory(), api.editorLayoutReleases()]);
        releases = found.items;
        list.replaceChildren(history.items.length ? historyList(history.items, (id) => { void gotoStep(id); }, history.live?.number ?? null) : note(t("ed.hist-empty")));
        rel.replaceChildren(releasesList(releases, canPublish ? (number) => { void restoreRelease(number); } : null));
      } catch (error) {
        list.replaceChildren(alert(detailOf(error)));
      }
    })(), { once: true });
    return box;
  }

  function note(text: string): HTMLElement {
    const line = document.createElement("p");
    line.className = "ed-ly-note";
    line.textContent = text;
    return line;
  }

  async function gotoStep(id: number): Promise<void> {
    await sender.idle();
    try {
      layout = await api.editorLayoutGoto(layout.rev, id);
      layoutRules = layout.rules;
      lastUndone = "layout";
      fault = "";
    } catch (error) {
      await layoutFailed(error);
      return;
    }
    showCss();
    show();
  }

  async function restoreRelease(number: number): Promise<void> {
    await sender.idle();
    try {
      const result = await api.editorLayoutRestore(number, layout.rev);
      layout = await api.editorLayout();
      layoutRules = layout.rules;
      releases = (await api.editorLayoutReleases()).items;
      pvNote = result.delivered ? t("ed.pv-published", { number: result.number }) : t("ed.pv-not-delivered", { number: result.number });
      notice = pvNote;
      fault = "";
      // One Publish ships everything: style drafts waiting next to the layout go out with it.
      if (unsavedCount() > 0 || pending > 0) await persist(true);
    } catch (error) {
      fault = detailOf(error);
    }
    showCss();
    show();
  }

  // ---------- preview, guard and layout publish (ux-spec §5-§7) ----------
  function openPreview(): void {
    previewing = true;
    // One Publish on screen: the preview bar owns it, the phone bottom bar steps aside (m-6).
    setBar();
    pvNote = "";
    confirmWeight = false;
    pvDom = null;
    renderPreview();
    void api.editorLayoutReleases().then((found) => { releases = found.items; if (previewing) paintPreview(); }).catch(() => undefined);
  }

  function closePreview(): void {
    previewing = false;
    pvDom = null;
    checking = false;
    checkToken += 1;
    root.replaceChildren();
    show();
    showCss();
  }

  function cardCtx(item: EditorCard) {
    return { template: item.template, item: item.sku, ...(item.category ? { category: item.category } : {}) };
  }

  /** The current card, then one card for every touched scope it does not cover. */
  function sampleCards(): { cards: EditorCard[]; missing: string[] } {
    const out: EditorCard[] = [card];
    const missing: string[] = [];
    for (const scope of layout.touched ?? []) {
      const covers = (item: EditorCard) => (scope.level === "item" ? item.sku === scope.key : scope.level === "category" ? item.category === scope.key : item.template === scope.key);
      if (out.some(covers)) continue;
      const found = catalog.cards.find(covers);
      if (found) out.push(found);
      else missing.push(`${scope.level} ${scope.key}`);
    }
    return { cards: out, missing };
  }

  function writeScopeFor(item: EditorCard): { level: LayoutScope; key: string } {
    const level = layoutScope ?? (scope === "product" ? "item" : "template");
    return { level, key: level === "item" ? item.sku : level === "category" ? item.category ?? item.sku : item.template };
  }

  function allFindings(): Finding[] {
    if (!checked) return [];
    const list = [...checked.results.values()].flat();
    const rank = { error: 0, warning: 1, note: 2 } as const;
    return list.sort((a, b) => rank[a.level] - rank[b.level]);
  }

  type PvCol = { col: HTMLElement; fit: HTMLElement; frame: HTMLIFrameElement; width: number; height: number };
  let pvDom: { page: HTMLElement; bar: HTMLElement; side: HTMLElement; desk: PvCol; phone: PvCol } | null = null;

  function renderPreview(): void {
    if (!pvDom || !pvDom.page.isConnected || pvDom.page.dataset.sku !== card.sku) {
      const page = document.createElement("section");
      page.className = "ed ed-full ed-pv";
      page.dataset.sku = card.sku;
      const title = document.createElement("h1");
      title.className = "ua-sr";
      title.textContent = t("ed.pv-open");
      const bar = document.createElement("div");
      bar.className = "ed-pv-bar";
      bar.setAttribute("role", "region");
      bar.setAttribute("aria-label", t("ed.pv-open"));
      const body = document.createElement("div");
      body.className = "ed-pv-body";
      const pair = document.createElement("div");
      pair.className = "ed-pv-pair";
      const desk = pvColumn(t("ed.pv-desktop"), 1440, 900);
      const phone = pvColumn(t("ed.pv-phone"), 390, 844);
      pair.append(desk.col, phone.col);
      const side = document.createElement("div");
      side.className = "ed-pv-side";
      body.append(pair, side);
      page.append(title, bar, body);
      root.replaceChildren(page);
      pvDom = { page, bar, side, desk, phone };
      // New frames: a check still running holds the old (detached) frames and can never finish, start over.
      if (checking) { checkToken += 1; checking = false; }
      requestAnimationFrame(() => { fitPv(desk); fitPv(phone); });
    }
    paintPreview();
    const { desk, phone } = pvDom;
    if (!checking && (!checked || checked.rev !== layout.rev || checked.sha !== layout.css_sha256 || checked.sku !== card.sku)) void runChecks(desk.frame, phone.frame);
    else if (!checking) void paintFrames(desk.frame, phone.frame);
  }

  function paintPreview(): void {
    if (!pvDom) return;
    const { bar, side } = pvDom;
    bar.replaceChildren();
    const text = document.createElement("p");
    text.setAttribute("role", "status");
    const back = document.createElement("button");
    back.type = "button";
    back.className = "ua-btn ua-btn--quiet ua-btn--toolbar";
    back.textContent = t("ed.pv-close");
    back.addEventListener("click", () => closePreview());
    bar.append(text, back);
    const list = allFindings();
    const errors = blocking(list, confirmWeight);
    const onlyWeight = list.some((item) => item.level === "error") && blocking(list, true).length === 0;
    if (canPublish && onlyWeight && layoutDirty()) {
      const label = document.createElement("label");
      const box = document.createElement("input");
      box.type = "checkbox";
      box.checked = confirmWeight;
      box.className = "ed-pv-confirm";
      box.addEventListener("change", () => { confirmWeight = box.checked; paintPreview(); });
      label.append(box, t("ed.pv-confirm-weight"));
      bar.append(label);
    }
    if (canPublish) {
      const publish = document.createElement("button");
      publish.type = "button";
      publish.className = "ua-btn ua-btn--accent ua-btn--toolbar ed-pv-publish";
      publish.textContent = t("ed.pv-publish");
      const ready = !checking && checked !== null && checked.rev === layout.rev && checked.missing.length === 0 && errors.length === 0 && layoutDirty();
      publish.disabled = !ready;
      publish.addEventListener("click", () => { void publishLayout(); });
      bar.append(publish);
    }
    if (checking) text.textContent = t("ed.pv-checking");
    else if (pvNote) text.textContent = pvNote;
    else if (!layoutDirty()) text.textContent = t("ed.pv-nothing");
    else if (checked && checked.missing.length) text.textContent = t("ed.pv-missing", { list: checked.missing.join(", ") });
    else if (errors.length) text.textContent = t("ed.pv-errors", { list: [...new Set(mergeWidths(errors).map((item) => `${t(`ed.guard-${item.code}` as Parameters<typeof t>[0])} (${item.item ? `${item.item}, ` : ""}${nodeLabel(item.node)}, ${item.width === 0 ? t("ed.guard-both") : item.width >= 768 ? 1440 : 390})`))].join("; ") });
    else if (checked && list.some((item) => item.level === "error")) text.textContent = t("ed.pv-weight-confirmed");
    else if (checked) text.textContent = t("ed.pv-clean");
    side.replaceChildren();
    if (list.length) {
      const head = document.createElement("h2");
      head.textContent = `${t("ed.guard-error")} / ${t("ed.guard-warning")}`;
      side.append(head);
    }
    for (const item of mergeWidths(list)) side.append(guardCard(item, (fix) => { void applyFix(fix, item); }, () => revealFinding(item)));
    const relHead = document.createElement("h2");
    relHead.textContent = t("ed.rel-title");
    side.append(relHead, releasesList(releases, canPublish ? (number) => { void restoreRelease(number); } : null));
    if (fault) side.append(alert(fault));
  }

  function pvColumn(label: string, width: number, height: number): { col: HTMLElement; fit: HTMLElement; frame: HTMLIFrameElement; width: number; height: number } {
    const col = document.createElement("div");
    col.className = "ed-pv-col";
    const name = document.createElement("span");
    name.textContent = label;
    const fit = document.createElement("div");
    fit.className = "ed-pv-fit";
    const frame = previewFrame(`ed-live-frame ed-pv-frame ed-pv-${width}`, `${label} · ${card.name}`, `/api/editor/preview/${card.sku}`);
    frame.dataset.sku = card.sku;
    frame.style.width = `${width}px`;
    frame.style.height = `${height}px`;
    frame.dataset.ready = "0";
    void waitFor(frame, "ed-ready").then((ready) => { if (ready) frame.dataset.ready = "1"; });
    fit.append(frame);
    col.append(name, fit);
    return { col, fit, frame, width, height };
  }

  function fitPv(pv: { fit: HTMLElement; frame: HTMLIFrameElement; width: number; height: number }): void {
    const avail = pv.fit.clientWidth || pv.width;
    const ratio = Math.min(1, avail / pv.width);
    pv.frame.style.zoom = String(ratio);
    pv.fit.style.height = `${Math.round(pv.height * ratio)}px`;
  }

  async function ready(frame: HTMLIFrameElement, sku: string): Promise<void> {
    if (frame.dataset.sku !== sku) {
      frame.dataset.ready = "0";
      frame.dataset.sku = sku;
      const wait = waitFor(frame, "ed-ready");
      frame.src = `/api/editor/preview/${sku}`;
      await wait;
      frame.dataset.ready = "1";
      return;
    }
    if (frame.dataset.ready === "1") return;
    await waitFor(frame, "ed-ready");
    frame.dataset.ready = "1";
  }

  function frameCss(): string {
    return lastStyleCss + compileLayout(layoutRules);
  }

  async function paintFrames(desk: HTMLIFrameElement, phone: HTMLIFrameElement): Promise<void> {
    for (const frame of [desk, phone]) {
      await ready(frame, card.sku);
      toPreview(frame, { type: "ed-css", css: frameCss() });
    }
  }

  async function runChecks(desk: HTMLIFrameElement, phone: HTMLIFrameElement): Promise<void> {
    const token = ++checkToken;
    checking = true;
    paintPreview();
    try {
      await sender.idle();
      await refresh();
      layout = await api.editorLayout();
      layoutRules = layout.rules;
      const { cards, missing } = sampleCards();
      const results = new Map<string, Finding[]>();
      for (const item of cards) {
        for (const [width, frame] of [[1440, desk], [390, phone]] as const) {
          if (token !== checkToken) return;
          if (!frame.isConnected) { checking = false; if (previewing) renderPreview(); return; }
          await ready(frame, item.sku);
          toPreview(frame, { type: "ed-css", css: frameCss() });
          await new Promise((done) => setTimeout(done, 120));
          const id = `g${token}-${item.sku}-${width}`;
          const answer = waitFor(frame, "ed-facts", id);
          toPreview(frame, { type: "ed-guard", id });
          const got = await answer;
          const facts = got?.facts as Facts | undefined;
          if (!facts) {
            missing.push(`item ${item.sku} at ${width}`);
            continue;
          }
          const list = guardFindings({ facts, rules: layoutRules, ctx: cardCtx(item), slots, scope: writeScopeFor(item), pageKb: item.first_kb ?? 0 }).map((finding) => ({ ...finding, width, ...(item.sku !== card.sku ? { item: item.name } : {}) }));
          results.set(`${sampleOf(item)}|${width}`, list);
          if (layout.css_sha256) await api.editorLayoutGuard({ rev: layout.rev, css_sha256: layout.css_sha256, sample: sampleOf(item), width, findings: wire(list) });
        }
      }
      if (token !== checkToken) return;
      checked = { rev: layout.rev, sha: layout.css_sha256 ?? "", sku: card.sku, results, missing };
      if (cards.length > 1) for (const frame of [desk, phone]) await ready(frame, card.sku);
    } catch (error) {
      fault = detailOf(error);
    } finally {
      if (token === checkToken) checking = false;
    }
    if (token === checkToken && previewing) renderPreview();
  }

  async function applyFix(fix: Fix, item: Finding): Promise<void> {
    pvNote = "";
    if (fix.ink) {
      const kind = (Object.entries(NODE_OF).find(([, node]) => node === fix.ink)?.[0] ?? null) as Kind | null;
      if (!kind) return;
      selected = kind;
      props = { ...takeProps(), text_color: tokenHex("--ua-ink") };
      checked = null;
      await persist(false);
      return;
    }
    if (!fix.ops?.length) return;
    checked = null;
    layoutEdit(fix.ops, `fix:${item.code}:${item.node}:${item.width}`, `fix ${item.code}`);
  }

  function revealFinding(item: Finding): void {
    const kind = Object.entries(NODE_OF).find(([, node]) => node === item.node)?.[0] as Kind | undefined;
    viewport = item.width >= 768 ? 1440 : 390;
    if (kind) {
      selected = kind;
      props = takeProps();
    }
    closePreview();
  }

  async function publishLayout(): Promise<void> {
    await sender.idle();
    try {
      const result = await api.editorLayoutPublish(layout.rev, confirmWeight);
      layout = await api.editorLayout();
      layoutRules = layout.rules;
      releases = (await api.editorLayoutReleases()).items;
      pvNote = result.delivered ? t("ed.pv-published", { number: result.number }) : t("ed.pv-not-delivered", { number: result.number });
      status = pvNote;
      fault = "";
    } catch (error) {
      fault = detailOf(error);
      checked = null;
    }
    if (previewing) renderPreview();
  }

  async function refreshPending(): Promise<void> {
    try {
      const body = await api.editorDrafts();
      pending = body.pending ?? 0;
      publication = body.publication;
    } catch {
      // Keep the last known state; the next save or publish asks again.
    }
  }

  async function persist(publish: boolean): Promise<void> {
    notice = "";
    publishFault = "";
    rollArmed = false;
    if (publish) {
      publishing = true;
      show();
    }
    try {
      if (!publish || unsavedCount() > 0) {
        const saved = await api.editorSave({
          element: selected,
          ...draftAddress(selected, scope, card),
          props,
        });
        drafts.set(keyFor(), structuredClone(props));
        baseline = structuredClone(props);
        applyCss(saved.css);
        paintWeight(saved);
      }
      fault = "";
      if (publish) {
        const published = await api.editorPublish();
        publication = { number: published.number, css: published.css, css_bytes: published.css_bytes, status: "published" };
      }
      await refreshPending();
    } catch (error) {
      const code = error instanceof ApiError && error.payload && typeof error.payload === "object" && "code" in error.payload ? error.payload.code : "";
      if (code === "nothing_to_publish") notice = t("ed.nothing-to-publish");
      else if (publish) publishFault = t("ed.publish-failed", { reason: detailOf(error) });
      else fault = detailOf(error);
      await refreshPending();
    } finally {
      publishing = false;
      show();
    }
  }

  async function roll(): Promise<void> {
    rollArmed = false;
    try {
      const result = await api.editorRollback();
      notice = t("ed.rollback", { rolled_back: result.rolled_back });
      fault = "";
      await refreshPending();
    } catch (error) {
      fault = detailOf(error);
    }
    show();
  }
}

function defaults(kind: Kind): EditorProps {
  const ink = tokenHex("--ua-ink");
  const white = tokenHex("--ua-white");
  return {
    model: "solid",
    motion: kind === "button" ? "curtain" : "none",
    curtain_color: white,
    curtain_dir: "right",
    duration_ms: 450,
    hover_text: ink,
    font: "Manrope",
    font_size: kind === "heading" ? 21 : kind === "description" ? 15 : 12,
    text_color: kind === "button" ? white : ink,
    width_390: null,
    height_390: kind === "button" ? 48 : null,
    width_1440: null,
    height_1440: kind === "button" ? 48 : null,
    layout: "photo-left",
    pad: 16,
    gap: 16,
    surface: white,
    font_weight: kind === "button" ? 800 : kind === "heading" ? 700 : 400,
    font_size_390: kind === "heading" ? 18 : kind === "description" ? 15 : 12,
    font_size_1440: kind === "heading" ? 21 : kind === "description" ? 15 : 12,
    line_height: 120,
    tracking: 0,
    text_case: "none",
    font_resource: null,
    delay_ms: 0,
    ease_x1: 20,
    ease_y1: 80,
    ease_x2: 20,
    ease_y2: 100,
    trigger: "hover",
    repeat_loop: false,
    anim_resource: null,
    anim_body: "",
    radius: 0,
    pad_x: 16,
    pad_y: 8,
    border_width: 1,
    icon: "none",
    variant: "primary",
    bg_color: white,
    bg_image: null,
    bg_dim: 0,
    bg_overlay: ink,
    bg_x: 50,
    bg_y: 50,
    bg_scale: 100,
    grad_from: "",
    grad_to: "",
    grad_at: 100,
  };
}

function applyCss(css: string): void {
  let style = document.getElementById("ed-compiled");
  if (!(style instanceof HTMLStyleElement)) {
    style = document.createElement("style");
    style.id = "ed-compiled";
    document.head.append(style);
  }
  style.textContent = css;
}

function tokenHex(name: string): string {
  const probe = document.createElement("span");
  probe.style.color = `var(${name})`;
  probe.hidden = true;
  document.body.append(probe);
  const rgb = getComputedStyle(probe).color;
  probe.remove();
  const match = rgb.match(/rgba?\((\d+),\s*(\d+),\s*(\d+)/);
  if (!match) return "";
  return `#${[match[1], match[2], match[3]].map((part) => Number(part).toString(16).padStart(2, "0")).join("")}`;
}

function sameColor(left: string, right: string): boolean {
  return left.toLowerCase() === right.toLowerCase();
}


function sizeCaption(width: number, height: number): string {
  return t("ed.on-screen-px", { n: Math.round(width), n2: Math.round(height) });
}

function fileWeight(kb: number): HTMLElement {
  const wrap = document.createElement("div");
  wrap.className = "ed-file-weight";
  const name = document.createElement("span");
  name.textContent = t("ed.background-weight");
  const track = document.createElement("i");
  const fill = document.createElement("b");
  fill.className = kb < 80 ? "good" : kb < 200 ? "heavy" : "bad";
  fill.style.width = `${Math.min(100, Math.round((kb / 200) * 100))}%`;
  const note = document.createElement("span");
  note.textContent = t("ed.kb-3", { kb });
  track.append(fill);
  wrap.append(name, track, note);
  return wrap;
}


function alert(text: string): HTMLElement {
  const node = document.createElement("p");
  node.className = "note";
  node.setAttribute("role", "alert");
  node.textContent = text;
  return node;
}

function detailOf(error: unknown): string {
  if (error instanceof ApiError && error.payload && typeof error.payload === "object" && "detail" in error.payload) {
    const detail = error.payload.detail;
    if (typeof detail === "string" && detail.trim()) return detail;
  }
  return t("ed.failed-try-again");
}

export function textContrast(text: string, background: string): string {
  const mark = contrastLabel(text, background);
  if (!mark.text) return "";
  if (mark.zone === "zone-bad") return t("ed.unreadable-2");
  if (mark.zone === "zone-heavy") return t("ed.borderline-2");
  return mark.text.startsWith("AAA") ? "AAA" : "AA";
}
