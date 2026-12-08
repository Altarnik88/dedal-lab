// Journal editor (layout stage 3, ARCH §8): articles in `document/v3` are laid out on the
// editorial grid with the same rules, history, guard and releases as the product page (draft
// "journal"). The frames show the storefront's own render of the article draft, at 1440 and 390
// side by side; edits preview at once and go to the server as one history step per gesture.
import { t, type MessageKey } from "../i18n.ts";
import { setBar } from "../chrome/bar.ts";
import { Api, ApiError, type JournalBlock, type JournalDocument, type LayoutDraft, type LayoutHistoryRow, type LayoutRelease, type PageDoc, type Session } from "../api.ts";
import { fromPreview, previewFrame, toPreview } from "./preview-frame.ts";
import { applyOps, compile, ruleKey, type Breakpoint, type LayoutOp, type LayoutRule, type NodeKind, type Slots } from "./layout/model.ts";
import { createSender, type LayoutHost, type LayoutScope } from "./layout/inspector.ts";
import { blocking, wire, type Facts, type Finding, type Fix, type GuardLevel, type LegibilityFact } from "./layout/guard.ts";
import { journalFindings } from "./layout/journal-guard.ts";
import { blockLabel, journalPanel, type JournalTarget } from "./layout/journal-panel.ts";
import { guardCard, historyList, mergeWidths, releasesList, setNodeNames } from "./layout/panels.ts";

interface Article { id: string; title: string; slug: string; revision: number; status: string; doc: JournalDocument | null; legacy: PageDoc["document"] | null }
interface Node { id: string; type: string; kind: NodeKind; depth: number; inRun: boolean; inRow: boolean; media?: string }

const WIDTHS = { desktop: 1440, phone: 390 } as const;

/** Layout nodes of a v3 article in document order (mirror of `adapter_protocol::v3_nodes`). */
export function articleNodes(doc: JournalDocument): Node[] {
  const out: Node[] = [];
  const kindOf = (type: string): NodeKind => (type === "hero" ? "hero" : type === "heading" ? "text" : type === "run" ? "run" : type === "figure" ? "media" : type === "row" ? "row" : "block");
  const walk = (block: JournalBlock, depth: number, inRun: boolean, inRow: boolean) => {
    out.push({ id: block.id, type: block.type, kind: kindOf(block.type), depth, inRun, inRow, ...(typeof block.media_id === "string" ? { media: block.media_id } : {}) });
    for (const figure of block.figures ?? []) walk(figure, depth + 1, true, false);
    for (const child of block.children ?? []) walk(child, depth + 1, false, true);
  };
  for (const block of doc.blocks) walk(block, 0, false, false);
  return out;
}

/** The first words of a block ("Short days change..."), so the outline and inspector never show raw ids (R5 n-3). */
export function blockWords(block: JournalBlock | Record<string, unknown> | undefined, max = 4): string {
  if (!block) return "";
  const plain = (value: unknown): string => {
    if (typeof value === "string") return value;
    if (Array.isArray(value)) return value.map(plain).join(" ");
    if (value && typeof value === "object") {
      const item = value as Record<string, unknown>;
      return plain(item.text ?? item.runs ?? item.title ?? "");
    }
    return "";
  };
  const item = block as Record<string, unknown>;
  const items = Array.isArray(item.items) ? (item.items as Record<string, unknown>[]) : [];
  const text = [item.title, item.text, item.quote, item.paragraphs, item.runs, item.caption, item.alt, items[0]?.title, items[0]?.alt, item.children]
    .map((value) => plain(value).replace(/\s+/g, " ").trim())
    .find((value) => value !== "") ?? "";
  const words = text.split(" ");
  return words.length > max ? `${words.slice(0, max).join(" ")}…` : text;
}

/** Every block of a document by id, nested figures and row children included. */
export function blocksById(doc: JournalDocument): Map<string, JournalBlock> {
  const out = new Map<string, JournalBlock>();
  const walk = (block: JournalBlock) => {
    out.set(block.id, block);
    for (const child of [...(block.figures ?? []), ...(block.children ?? [])]) walk(child);
  };
  for (const block of doc.blocks) walk(block);
  return out;
}

/** Sample key of an article for the guard report: `preset|rubric|article`. */
export const articleSample = (doc: JournalDocument, id: string): string => `${doc.preset ?? "blank"}|${doc.rubric ?? ""}|${id}`;

/** Human name of each picture: the first alt text an article gives it (v3 figures and items, v2 images). */
export function mediaTitles(docs: readonly (JournalDocument | PageDoc["document"] | null)[]): Map<string, string> {
  const out = new Map<string, string>();
  const take = (id: unknown, alt: unknown) => { if (typeof id === "string" && typeof alt === "string" && alt.trim() && !out.has(id)) out.set(id, alt.trim()); };
  const walk = (block: Record<string, unknown>) => {
    take(block.media_id, block.alt);
    for (const item of (block.items as Record<string, unknown>[] | undefined) ?? []) take(item.media_id, item.alt);
    for (const child of [...((block.figures as Record<string, unknown>[] | undefined) ?? []), ...((block.children as Record<string, unknown>[] | undefined) ?? [])]) walk(child);
  };
  for (const doc of docs) for (const block of doc?.blocks ?? []) walk(block as Record<string, unknown>);
  return out;
}

function mediaOf(doc: JournalDocument): string[] {
  const out = new Set<string>();
  const walk = (block: JournalBlock) => {
    if (typeof block.media_id === "string") out.add(block.media_id);
    for (const item of block.items ?? []) if (typeof item.media_id === "string") out.add(item.media_id);
    for (const child of [...(block.figures ?? []), ...(block.children ?? [])]) walk(child);
  };
  doc.blocks.forEach(walk);
  return [...out];
}

function presetSvg(preset: string): SVGSVGElement {
  // Own schematic drawings of each preset: grey blocks are text, dark ones pictures, the accent a quote.
  const shapes: Record<string, [number, number, number, number, string][]> = {
    longread: [[0, 0, 120, 26, "k"], [18, 32, 84, 3, ""], [18, 38, 56, 3, ""], [76, 38, 26, 18, "k"], [18, 44, 56, 3, ""], [18, 50, 56, 3, ""], [28, 60, 64, 4, "a"], [10, 70, 100, 14, "k"]],
    guide: [[18, 4, 70, 7, ""], [18, 14, 50, 3, ""], [10, 24, 46, 52, "k"], [62, 24, 48, 3, ""], [62, 30, 40, 3, ""], [62, 44, 48, 3, ""], [62, 50, 36, 3, ""], [28, 82, 64, 4, "a"]],
    photo: [[0, 0, 120, 30, "k"], [18, 36, 64, 6, ""], [10, 48, 66, 3, ""], [10, 54, 60, 3, ""], [82, 46, 28, 18, ""], [10, 70, 50, 18, "k"], [64, 70, 22, 18, "k"], [90, 70, 20, 18, "k"]],
    review: [[18, 4, 70, 7, ""], [28, 16, 64, 30, "k"], [18, 52, 30, 18, "k"], [52, 52, 50, 3, ""], [52, 58, 50, 3, ""], [52, 64, 40, 3, ""], [28, 76, 64, 12, ""]],
    // Blank (R5 n-6): an empty page in a dashed frame with a plus, visible next to the filled sketches.
    blank: [[4, 3, 112, 84, "o"], [18, 14, 84, 3, "t"], [18, 20, 70, 3, "t"], [18, 26, 78, 3, "t"], [58, 46, 4, 24, "t"], [48, 56, 24, 4, "t"]],
  };
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 120 90");
  svg.setAttribute("aria-hidden", "true");
  for (const [x, y, w, h, cls] of shapes[preset] ?? shapes.blank!) {
    const rect = document.createElementNS(ns, "rect");
    rect.setAttribute("x", String(x));
    rect.setAttribute("y", String(y));
    rect.setAttribute("width", String(w));
    rect.setAttribute("height", String(h));
    if (cls) rect.setAttribute("class", cls);
    svg.append(rect);
  }
  return svg;
}

function button(label: string, onClick: () => void, className = "ua-btn ua-btn--quiet ua-btn--sm"): HTMLButtonElement {
  const el = document.createElement("button");
  el.type = "button";
  el.className = className;
  el.textContent = label;
  el.addEventListener("click", onClick);
  return el;
}

function detailOf(error: unknown): string {
  if (error instanceof ApiError) {
    const body = error.payload as { detail?: string; title?: string } | undefined;
    return body?.detail ?? body?.title ?? `HTTP ${error.status}`;
  }
  return String(error);
}

let listener: AbortController | null = null;

export async function mount(root: HTMLElement, api: Api, session: Session): Promise<void> {
  listener?.abort();
  listener = new AbortController();
  const signal = listener.signal;
  let articles: Article[] = [];
  let layout: LayoutDraft = { rev: 0, rules: [], css: "", history: { undo: 0, redo: 0 } };
  let rules: LayoutRule[] = [];
  let slots: Slots = {};
  let current: Article | null = null;
  // Phone first (R5 n-2): under 768 px the editor opens on the Phone 390 frame.
  let bp: Breakpoint = window.matchMedia("(max-width: 767px)").matches ? "phone" : "desktop";
  let scope: LayoutScope = "item";
  let selected: string | null = null;
  let findings: Finding[] = [];
  // Every article checked at a layout revision: the release gate needs one per touched scope (R4-W5).
  const checks = new Map<string, { rev: number; blocking: number; preset: string; rubric: string }>();
  let missing: string[] = [];
  let legib: Record<string, Record<Breakpoint, LegibilityFact | null>> = {};
  let notice = "";
  let showHistory = false;
  let history: LayoutHistoryRow[] = [];
  let releases: LayoutRelease[] = [];
  let busy = false;
  let version = 0;

  const loadArticles = async () => {
    const list = (await api.pages()).pages;
    const out: Article[] = [];
    for (const page of list) {
      let full: PageDoc = page;
      try { full = await api.page(page.id); } catch { continue; }
      const doc = full.document;
      if (!doc || (doc.schema !== "document/v3" && doc.schema !== "document/v2")) continue;
      out.push({ id: full.id, title: full.title, slug: full.slug, revision: full.revision, status: full.status, doc: doc.schema === "document/v3" ? (doc as unknown as JournalDocument) : null, legacy: doc.schema === "document/v2" ? doc : null });
    }
    articles = out;
  };

  try {
    await loadArticles();
    layout = await api.journalLayout();
    rules = layout.rules;
    slots = (await api.journalSlots()).slots;
  } catch (error) {
    const alert = document.createElement("p");
    alert.className = "alert";
    alert.textContent = detailOf(error);
    root.replaceChildren(alert);
    return;
  }

  const sender = createSender(async (body) => {
    const mine = version;
    try {
      const next = await api.journalOps(body);
      layout = next;
      if (mine === version && sender.pending() === 0) rules = next.rules;
      // touched and dirty came back with the write: the Publish gate text follows them.
      if (!busy && !openNew) paintBar();
    } catch (error) {
      notice = detailOf(error);
      layout = await api.journalLayout();
      rules = layout.rules;
      paint();
    }
  }, () => layout.rev);

  const shell = document.createElement("section");
  shell.className = "jr-shell";
  const bar = document.createElement("div");
  bar.className = "jr-bar";
  const stage = document.createElement("div");
  stage.className = "jr-stage";
  const side = document.createElement("section");
  side.className = "jr-side";
  side.setAttribute("aria-label", t("jr.inspector"));
  const status = document.createElement("p");
  status.className = "jr-status";
  status.setAttribute("role", "status");
  // The page heading (axe page-has-heading-one, R4-m-7): the tabs and frames already show where you are.
  const heading = document.createElement("h1");
  heading.className = "visually-hidden";
  heading.id = "jr-h1";
  heading.textContent = t("jr.heading");
  shell.setAttribute("aria-labelledby", heading.id);
  // Phone (R5 WF-5): the result of Check and Publish layout and the reason a Publish is quiet stay
  // on screen in one line above the bottom bar; the inspector's role=status line announces them.
  const phoneStatus = document.createElement("p");
  phoneStatus.className = "jr-phone-status";
  phoneStatus.setAttribute("aria-hidden", "true");
  phoneStatus.hidden = true;
  shell.append(heading, bar, stage, side, phoneStatus);
  root.replaceChildren(shell);
  // Under 768 px the editor shows one frame at a time, the tools go to the Actions sheet and Check and
  // Publish layout to the bottom bar, like the product editor (R4-W4).
  const narrowQuery = window.matchMedia("(max-width: 767px)");
  const narrow = () => narrowQuery.matches;
  // Blocks by their type and first words; the id only as a tooltip (R5 n-3).
  const nodeName = (id: string): string => {
    const block = current?.doc ? blocksById(current.doc).get(id) : undefined;
    if (!block) return id;
    const words = blockWords(block);
    return words ? `${blockLabel(block.type)} · ${words}` : blockLabel(block.type);
  };
  setNodeNames(nodeName);
  signal.addEventListener("abort", () => setNodeNames(null));

  const frames: Record<Breakpoint, HTMLIFrameElement | null> = { desktop: null, phone: null };
  const ready: Record<Breakpoint, boolean> = { desktop: false, phone: false };
  const waiting = new Map<string, (facts: Facts) => void>();

  const ctx = () => ({ template: current?.doc?.preset ?? "blank", ...(current?.doc?.rubric ? { category: current.doc.rubric } : {}), ...(current ? { item: current.id } : {}) });
  const css = () => compile(rules);
  const pushCss = () => {
    for (const at of ["desktop", "phone"] as const) toPreview(frames[at], { type: "ed-css", css: css() });
  };

  const host = (): LayoutHost => ({
    kind: "section",
    ctx: ctx(),
    scope,
    bp,
    rules: () => rules,
    edit(ops: LayoutOp[], group: string, label: string) {
      version += 1;
      rules = applyOps(rules, ops);
      pushCss();
      sender.send(group, label, ops);
      paint();
      refreshLegibility();
    },
    counts: {
      item: 1,
      category: current?.doc?.rubric ? articles.filter((item) => item.doc?.rubric === current?.doc?.rubric).length : null,
      template: articles.filter((item) => (item.doc?.preset ?? "blank") === (current?.doc?.preset ?? "blank") && item.doc).length,
    },
    setScope(next) { scope = next; paint(); },
    member: (level, key) => (level === "item" ? articles.some((item) => item.id === key && (item.doc?.preset ?? "") === (current?.doc?.preset ?? "")) : true),
    itemLabel: (key) => articles.find((item) => item.id === key)?.title ?? key,
  });

  const loadFrames = () => {
    stage.replaceChildren();
    frames.desktop = null;
    frames.phone = null;
    ready.desktop = ready.phone = false;
    if (!current) return;
    if (!current.doc) {
      stage.append(legacyCard(current));
      return;
    }
    for (const at of ["desktop", "phone"] as const) {
      const wrap = document.createElement("div");
      wrap.className = "jr-frame";
      wrap.dataset.bp = at;
      if (at === bp) wrap.classList.add("is-active");
      const label = button(at === "desktop" ? t("jr.bp-desktop") : t("jr.bp-phone"), () => { bp = at; paint(); }, "jr-frame-label");
      const scaler = document.createElement("div");
      scaler.className = "jr-scale";
      const frame = previewFrame("jr-view", `${current.title} · ${WIDTHS[at]}`, `/api/editor/journal/preview/${encodeURIComponent(current.id)}`);
      frame.width = String(WIDTHS[at]);
      frame.dataset.bp = at;
      scaler.append(frame);
      wrap.append(label, scaler);
      stage.append(wrap);
      frames[at] = frame;
    }
    fit();
  };

  const fit = () => {
    const desktop = stage.querySelector<HTMLElement>('.jr-frame[data-bp="desktop"] .jr-scale');
    const phone = stage.querySelector<HTMLElement>('.jr-frame[data-bp="phone"] .jr-scale');
    if (narrow()) {
      // One frame at a time: whichever is shown takes the stage width.
      const room = Math.max(240, stage.clientWidth - 24);
      if (desktop) desktop.style.setProperty("--jr-scale", String(Math.min(1, room / WIDTHS.desktop)));
      if (phone) phone.style.setProperty("--jr-scale", String(Math.min(1, room / WIDTHS.phone)));
      return;
    }
    const room = Math.max(320, stage.clientWidth - 390 - 48);
    const scale = Math.min(1, room / WIDTHS.desktop);
    if (desktop) desktop.style.setProperty("--jr-scale", String(scale));
    if (phone) phone.style.setProperty("--jr-scale", "1");
  };
  window.addEventListener("resize", fit, { signal });
  narrowQuery.addEventListener("change", () => { fit(); paintBar(); }, { signal });
  document.addEventListener("keydown", (event) => { if (event.key === "Escape" && openNew) closeNew(); }, { signal });

  window.addEventListener("message", (event: MessageEvent) => {
    const list = [frames.desktop, frames.phone].filter((frame): frame is HTMLIFrameElement => !!frame);
    if (!fromPreview(event, list)) return;
    const data = event.data as { type?: string; node?: string; id?: string; facts?: Facts };
    const at: Breakpoint = event.source === frames.phone?.contentWindow ? "phone" : "desktop";
    if (data.type === "ed-ready") {
      ready[at] = true;
      toPreview(frames[at], { type: "ed-css", css: css() });
      if (selected) toPreview(frames[at], { type: "jr-pick", node: selected });
      void gather(at).then((facts) => { noteLegibility(at, facts); paint(); });
    }
    if (data.type === "jr-select" && typeof data.node === "string") {
      selected = data.node;
      bp = at;
      paint();
    }
    if (data.type === "ed-facts" && data.id && data.facts) {
      waiting.get(data.id)?.(data.facts);
      waiting.delete(data.id);
    }
  }, { signal });

  const gather = (at: Breakpoint): Promise<Facts> => new Promise((resolve, reject) => {
    const id = `${at}-${Math.random().toString(36).slice(2)}`;
    const timer = setTimeout(() => { waiting.delete(id); reject(new Error("frame did not answer")); }, 8000);
    waiting.set(id, (facts) => { clearTimeout(timer); resolve(facts); });
    toPreview(frames[at], { type: "ed-guard", id });
  });

  const noteLegibility = (at: Breakpoint, facts: Facts) => {
    for (const fact of facts.nodes) {
      if (!fact.legibility) continue;
      legib[fact.node] = { ...(legib[fact.node] ?? { desktop: null, phone: null }), [at]: fact.legibility };
    }
  };

  // After an edit the panel's needed/applied rows follow the new CSS (scrim = max(chosen, needed)),
  // not the last Check: re-read the frames once the stylesheet has landed.
  let legibTimer: ReturnType<typeof setTimeout> | undefined;
  const refreshLegibility = () => {
    clearTimeout(legibTimer);
    legibTimer = setTimeout(() => {
      void (async () => {
        for (const at of ["desktop", "phone"] as const) {
          try { noteLegibility(at, await gather(at)); } catch { /* a frame that is reloading answers at the next edit or Check */ }
        }
        if (!busy) paint();
      })();
    }, 250);
  };

  const heroMedia = (): Record<string, string> => {
    const out: Record<string, string> = {};
    for (const block of current?.doc?.blocks ?? []) if (block.type === "hero" && typeof block.media_id === "string") out[block.id] = block.media_id;
    return out;
  };

  // "template review at 390" from the release gate, in the editor's words: "Preset Review · 390, 1440".
  const missingText = (list: string[]) => {
    const groups = new Map<string, number[]>();
    for (const item of list) {
      const m = /^(template|category|item) (\S+) at (\d+)$/.exec(item);
      const name = !m ? item : m[1] === "template" ? `${t("jr.level-template")} ${t(`jr.preset-${m[2]}` as MessageKey)}` : m[1] === "category" ? `${t("jr.level-category")} ${m[2]}` : (articles.find((a) => a.id === m[2])?.title ?? m[2] ?? item);
      groups.set(name, [...(groups.get(name) ?? []), ...(m ? [Number(m[3])] : [])]);
    }
    return [...groups].map(([name, widths]) => (widths.length ? `${name} · ${widths.sort((a, b) => b - a).join(", ")}` : name)).join("; ");
  };

  // The same list the release gate uses: every touched scope needs an article checked at this revision.
  // An article scope is just its title: "Check first: The wide lid, Preset Review" (R6 n-9).
  const scopeName = (level: string, key: string) => (level === "template" ? `${t("jr.level-template")} ${t(`jr.preset-${key}` as MessageKey)}` : level === "category" ? `${t("jr.level-category")} ${key}` : (articles.find((a) => a.id === key)?.title ?? key));
  const publishGate = (): string => {
    const touched = layout.touched ?? [];
    if (layout.dirty === false || !touched.length) return t("jr.publish-nothing");
    const valid = [...checks].filter(([, c]) => c.rev === layout.rev);
    const open = touched.filter((s) => !valid.some(([id, c]) => (s.level === "item" ? id === s.key : s.level === "category" ? c.rubric === s.key : c.preset === s.key)));
    if (open.length) return t("jr.publish-check-first", { list: open.map((s) => scopeName(s.level, s.key)).join(", ") });
    if (valid.some(([, c]) => c.blocking > 0)) return t("jr.publish-blocked");
    return "";
  };

  const check = async () => {
    if (!current?.doc || busy) return;
    busy = true;
    notice = t("jr.checking");
    paint();
    try {
      await sender.idle();
      layout = await api.journalLayout();
      rules = layout.rules;
      pushCss();
      const all: Finding[] = [];
      for (const at of ["desktop", "phone"] as const) {
        const facts = await gather(at);
        noteLegibility(at, facts);
        const list = journalFindings({ facts, rules, ctx: ctx(), slots, scope: { level: scope, key: scope === "item" ? current.id : scope === "category" ? current.doc.rubric ?? "" : current.doc.preset ?? "blank" }, pageKb: 0, heroMedia: heroMedia() });
        all.push(...list);
        await api.journalGuard({ rev: layout.rev, css_sha256: layout.css_sha256 ?? "", sample: articleSample(current.doc, current.id), width: WIDTHS[at], findings: wire(list) });
      }
      findings = all;
      checks.set(current.id, { rev: layout.rev, blocking: blocking(all).length, preset: current.doc.preset ?? "blank", rubric: current.doc.rubric ?? "" });
      missing = [];
      notice = blocking(all).length ? t("jr.check-blocked", { n: blocking(all).length }) : t("jr.check-clean");
    } catch (error) {
      notice = detailOf(error);
    }
    busy = false;
    paint();
  };

  const publish = async () => {
    if (busy) return;
    busy = true;
    try {
      await sender.idle();
      const done = await api.journalPublish(layout.rev, false);
      notice = t("jr.published", { n: done.number });
      releases = (await api.journalReleases()).items;
      layout = await api.journalLayout();
    } catch (error) {
      const body = error instanceof ApiError ? (error.payload as { missing?: string[]; blocking?: unknown[] } | undefined) : undefined;
      missing = body?.missing ?? [];
      notice = missing.length ? t("jr.publish-missing", { list: missingText(missing) }) : detailOf(error);
    }
    busy = false;
    paint();
  };

  const saveDoc = async (article: Article, doc: JournalDocument) => {
    const saved = await api.update(article.id, { title: article.title, slug: article.slug, body: "", document: doc, expected_revision: article.revision }, crypto.randomUUID());
    article.revision = saved.revision;
    const fresh = await api.page(article.id);
    article.revision = fresh.revision;
    article.doc = fresh.document as unknown as JournalDocument;
    article.legacy = null;
  };

  const runFix = async (fix: Fix) => {
    if (fix.act === "measure" && fix.media && current?.doc) {
      busy = true;
      notice = t("jr.measuring");
      paint();
      try {
        await api.measureMedia(fix.media, crypto.randomUUID());
        await saveDoc(current, current.doc);
        legib = {};
        notice = t("jr.measured");
        loadFrames();
      } catch (error) {
        notice = detailOf(error);
      }
      busy = false;
      findings = [];
      paint();
      return;
    }
    if (fix.ops?.length) host().edit(fix.ops, `fix:${fix.label}:${fix.ops.map((op) => (op.op === "set" ? ruleKey(op.rule) : op.key)).join(",")}`, `fix ${fix.label}`);
  };

  const publishArticle = async () => {
    if (!current?.doc || busy) return;
    busy = true;
    try {
      for (const media of mediaOf(current.doc)) {
        try { await api.measureMedia(media, `jr-content-${media}`); } catch { /* not a raster: publish reports it */ }
      }
      const done = await api.publish(current.id, current.revision, crypto.randomUUID());
      current.revision = done.revision;
      current.status = done.status;
      notice = t("jr.article-published", { slug: current.slug });
    } catch (error) {
      notice = detailOf(error);
    }
    busy = false;
    paint();
  };

  const upgrade = async (article: Article) => {
    if (!article.legacy || busy) return;
    busy = true;
    try {
      // Upgrade what is stored now: a publish or an edit elsewhere since the list loaded would make the
      // write a revision conflict, or upgrade stale text.
      const fresh = await api.page(article.id);
      article.revision = fresh.revision;
      const source = (fresh as { document?: unknown }).document ?? article.legacy;
      const proposal = await api.journalUpgrade(source, "blank");
      await saveDoc(article, proposal.document);
      slots = (await api.journalSlots()).slots;
      layout = await api.journalLayout();
      rules = layout.rules;
      if (proposal.rules.length) {
        const ops: LayoutOp[] = proposal.rules.map((rule) => ({ op: "set", rule: { node: rule.node, scope: { level: "item", key: article.id }, bp: "desktop", set: { prop: "place", value: rule.value } } }));
        layout = await api.journalOps({ rev: layout.rev, group: `upgrade:${article.id}`, label: "upgrade to v3", ops });
        rules = layout.rules;
      }
      notice = t("jr.upgraded");
      current = article;
      loadFrames();
    } catch (error) {
      notice = detailOf(error);
    }
    busy = false;
    paint();
  };

  const legacyCard = (article: Article): HTMLElement => {
    const card = document.createElement("div");
    card.className = "jr-legacy";
    const head = document.createElement("h2");
    head.textContent = article.title;
    const text = document.createElement("p");
    text.textContent = t("jr.legacy-text", { n: article.legacy?.blocks.length ?? 0 });
    card.append(head, text, button(t("jr.upgrade"), () => void upgrade(article), "ua-btn ua-btn--accent"));
    return card;
  };

  // Thumbnails of the media library, fetched once per editor (the stored original is an image for rasters).
  const thumbUrls = new Map<string, Promise<string | null>>();
  const thumb = (id: string): HTMLElement => {
    const box = document.createElement("i");
    box.className = "jr-thumb";
    if (!id) return box;
    if (!thumbUrls.has(id)) {
      thumbUrls.set(id, fetch(`/api/media/${id}`, { credentials: "same-origin" }).then(async (response) => {
        if (!response.ok || !(response.headers.get("content-type") ?? "").startsWith("image/")) return null;
        return URL.createObjectURL(await response.blob());
      }).catch(() => null));
    }
    void thumbUrls.get(id)?.then((url) => {
      if (!url) return;
      const img = document.createElement("img");
      img.alt = "";
      img.src = url;
      box.append(img);
    });
    return box;
  };
  const newArticle = (): HTMLElement => {
    const pop = document.createElement("div");
    pop.className = "jr-new";
    pop.setAttribute("role", "dialog");
    pop.setAttribute("aria-label", t("jr.new"));
    let preset = "longread";
    const field = (label: string, control: HTMLElement): HTMLLabelElement => {
      const wrap = document.createElement("label");
      wrap.className = "jr-field";
      const name = document.createElement("span");
      name.textContent = label;
      wrap.append(name, control);
      return wrap;
    };
    const group = (label: string, body: HTMLElement): HTMLFieldSetElement => {
      const set = document.createElement("fieldset");
      set.className = "jr-field";
      const legend = document.createElement("legend");
      legend.textContent = label;
      set.append(legend, body);
      return set;
    };
    const title = document.createElement("input");
    title.type = "text";
    title.value = t("jr.new-title");
    const rubric = document.createElement("input");
    rubric.type = "text";
    rubric.value = "home";
    const palette = document.createElement("div");
    palette.className = "jr-palette";
    const pictures = document.createElement("div");
    pictures.className = "jr-pictures";
    let media: { id: string; width: number; height: number }[] = [];
    const presets: { id: string; label: string; pictures: number }[] = [];
    const names = mediaTitles(articles.flatMap((item) => [item.doc, item.legacy]));
    const nameOf = (item: { id: string; width: number; height: number }) => names.get(item.id) ?? t("jr.picture-untitled", { w: item.width, h: item.height });
    let chosen: string[] = [];
    let active = 0;
    const draw = () => {
      palette.replaceChildren();
      for (const item of presets) {
        const choice = document.createElement("button");
        choice.type = "button";
        choice.setAttribute("aria-pressed", item.id === preset ? "true" : "false");
        choice.append(presetSvg(item.id));
        const name = document.createElement("b");
        name.textContent = t(`jr.preset-${item.id}` as MessageKey);
        const need = document.createElement("small");
        need.textContent = t("jr.preset-pictures", { n: item.pictures });
        choice.append(name, need);
        choice.addEventListener("click", () => { preset = item.id; draw(); });
        palette.append(choice);
      }
      pictures.replaceChildren();
      const need = presets.find((item) => item.id === preset)?.pictures ?? 0;
      pictures.hidden = need === 0;
      chosen = Array.from({ length: need }, (_, i) => chosen[i] ?? media[Math.min(i, media.length - 1)]?.id ?? "");
      active = Math.min(active, Math.max(0, need - 1));
      // Slots: which picture goes where; the pressed one takes the next pick from the library below.
      const slotRow = document.createElement("div");
      slotRow.className = "jr-slots";
      for (let i = 0; i < need; i += 1) {
        const slot = document.createElement("button");
        slot.type = "button";
        slot.className = "jr-slot";
        slot.setAttribute("aria-pressed", i === active ? "true" : "false");
        const pick = media.find((item) => item.id === chosen[i]);
        slot.append(thumb(chosen[i] ?? ""));
        const label = document.createElement("span");
        label.textContent = t("jr.picture-n", { n: i + 1 });
        slot.append(label);
        slot.setAttribute("aria-label", `${t("jr.picture-n", { n: i + 1 })}: ${pick ? nameOf(pick) : t("jr.picture-none")}`);
        slot.addEventListener("click", () => { active = i; draw(); });
        slotRow.append(slot);
      }
      const library = document.createElement("div");
      library.className = "jr-library";
      library.setAttribute("role", "listbox");
      library.setAttribute("aria-label", t("jr.picture-for", { n: active + 1 }));
      for (const item of media) {
        const option = document.createElement("button");
        option.type = "button";
        option.className = "jr-media";
        option.setAttribute("role", "option");
        option.dataset.media = item.id;
        const at = chosen.flatMap((id, i) => (id === item.id ? [i + 1] : []));
        option.setAttribute("aria-selected", chosen[active] === item.id ? "true" : "false");
        option.append(thumb(item.id));
        const text = document.createElement("span");
        const name = document.createElement("b");
        name.textContent = nameOf(item);
        name.title = nameOf(item);
        const size = document.createElement("small");
        size.textContent = `${item.width}×${item.height}`;
        text.append(name, size);
        option.append(text);
        if (at.length) {
          const badge = document.createElement("i");
          badge.className = "jr-media-at";
          badge.textContent = at.join(" ");
          option.append(badge);
        }
        option.addEventListener("click", () => { chosen[active] = item.id; active = need > 0 ? (active + 1) % need : 0; draw(); });
        library.append(option);
      }
      pictures.append(slotRow, library);
    };
    void Promise.all([api.journalPresets(), api.media()]).then(([list, library]) => {
      presets.push(...list.presets);
      media = library.media.filter((item) => item.status === "stored" && item.mime !== "image/gif");
      draw();
    }).catch((error) => { notice = detailOf(error); paint(); });
    const create = button(t("jr.create"), async () => {
      try {
        const picked = chosen.filter((id) => id !== "");
        // A document may only point at media with a stored full-frame derivative: make it first (idempotent per picture).
        for (const id of new Set(picked)) {
          try { await api.measureMedia(id, `jr-content-${id}`); } catch { /* not a raster: the write below reports it */ }
        }
        const { document: doc } = await api.journalSkeleton(preset, title.value.trim() || t("jr.new-title"), rubric.value.trim(), picked);
        const slug = `${(title.value || "article").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 40) || "article"}-${Date.now().toString(36)}`;
        const page = await api.create({ title: title.value.trim() || t("jr.new-title"), slug, body: "", document: doc }, crypto.randomUUID());
        await loadArticles();
        slots = (await api.journalSlots()).slots;
        current = articles.find((item) => item.id === page.id) ?? null;
        selected = null;
        legib = {};
        openNew = false;
        loadFrames();
        paint();
      } catch (error) {
        notice = detailOf(error);
        paint();
      }
    }, "ua-btn ua-btn--accent ua-btn--sm");
    // A way out without creating (R5 WF-1): Cancel next to Create, and Escape anywhere in the form.
    const cancel = button(t("jr.cancel"), () => closeNew(), "ua-btn ua-btn--quiet ua-btn--sm");
    const actions = document.createElement("div");
    actions.className = "jr-new-actions";
    actions.append(create, cancel);
    pop.addEventListener("keydown", (event) => { if (event.key === "Escape") { event.preventDefault(); closeNew(); } });
    if (narrow()) pop.setAttribute("aria-modal", "true");
    pop.append(field(t("jr.new-title-label"), title), field(t("jr.new-rubric"), rubric), group(t("jr.new-preset"), palette), group(t("jr.pictures"), pictures), actions);
    return pop;
  };
  let openNew = false;
  let focusNew = false;
  // Open from the toolbar (desktop) or the Actions sheet (phone); focus goes into the form, and back to that opener on close.
  const toggleNew = () => { openNew = !openNew; focusNew = openNew; paint(); if (!openNew) focusOpener(); };
  const focusOpener = () => document.querySelector<HTMLElement>(narrow() ? ".jr-actions-open" : ".jr-new-open")?.focus();
  const closeNew = () => { if (!openNew) return; openNew = false; paint(); focusOpener(); };

  const paintBar = () => {
    bar.replaceChildren();
    const tabs = document.createElement("div");
    tabs.className = "jr-tabs";
    tabs.setAttribute("role", "group");
    tabs.setAttribute("aria-label", t("jr.articles"));
    for (const article of articles) {
      const tab = document.createElement("button");
      tab.type = "button";
      tab.setAttribute("aria-pressed", article === current ? "true" : "false");
      const name = document.createElement("span");
      name.textContent = article.title;
      const meta = document.createElement("small");
      meta.textContent = article.doc ? [t(`jr.preset-${article.doc.preset ?? "blank"}` as MessageKey), article.doc.rubric?.trim()].filter(Boolean).join(" · ") : "document/v2";
      tab.append(name, meta);
      tab.addEventListener("click", () => {
        current = article;
        selected = null;
        legib = {};
        findings = [];
        loadFrames();
        paint();
      });
      tabs.append(tab);
    }
    const add = button(t("jr.new"), () => toggleNew());
    add.classList.add("jr-new-open");
    add.setAttribute("aria-expanded", openNew ? "true" : "false");
    const bps = document.createElement("div");
    bps.className = "ed-segment";
    bps.setAttribute("role", "group");
    bps.setAttribute("aria-label", t("jr.bp"));
    for (const at of ["desktop", "phone"] as const) {
      const b = button(at === "desktop" ? t("jr.bp-desktop") : t("jr.bp-phone"), () => { bp = at; paint(); }, at === bp ? "is-on" : "");
      b.setAttribute("aria-pressed", at === bp ? "true" : "false");
      bps.append(b);
    }
    const step = (direction: "undo" | "redo") => async () => {
      await sender.idle();
      try {
        layout = await api.journalStep(direction, layout.rev);
        version += 1;
        rules = layout.rules;
        pushCss();
      } catch (error) { notice = detailOf(error); }
      paint();
    };
    const undo = button(t("jr.undo"), () => void step("undo")());
    undo.disabled = layout.history.undo === 0;
    const redo = button(t("jr.redo"), () => void step("redo")());
    redo.disabled = layout.history.redo === 0;
    const hist = button(t("jr.history"), async () => {
      showHistory = !showHistory;
      if (showHistory) {
        try {
          history = (await api.journalHistory()).items;
          releases = (await api.journalReleases()).items;
        } catch (error) { notice = detailOf(error); }
      }
      paint();
    });
    hist.setAttribute("aria-expanded", showHistory ? "true" : "false");
    const checkBtn = button(t("jr.check"), () => void check());
    const gate = publishGate();
    // Brass only when the release gate will take it (spec 3.3), never while New article is open (m-8);
    // a disabled Publish says why in text, not in a tooltip.
    const ready = !busy && !openNew && gate === "";
    const pub = button(t("jr.publish-layout"), () => void publish(), ready ? "ua-btn ua-btn--accent ua-btn--sm" : "ua-btn ua-btn--quiet ua-btn--sm");
    pub.disabled = !ready;
    const why = document.createElement("small");
    why.className = "jr-why";
    why.id = "jr-why";
    if (!ready && !busy && gate) {
      why.textContent = gate;
      pub.setAttribute("aria-describedby", why.id);
    }
    const pubArticle = button(t("jr.publish-article"), () => void publishArticle());
    pubArticle.disabled = busy || !current?.doc;
    // Wide tools stay in the row from 768 px; under it they live in the Actions sheet.
    for (const wide of [add, undo, redo, hist, pubArticle]) wide.classList.add("jr-wide");
    checkBtn.classList.add("ua-bar-dup");
    pub.classList.add("ua-bar-dup");
    const menu = document.createElement("div");
    menu.className = "jr-actions-menu";
    const opener = document.createElement("button");
    opener.type = "button";
    opener.className = "ua-btn ua-btn--quiet ua-btn--sm jr-actions-open";
    opener.textContent = t("ed.actions");
    opener.setAttribute("aria-haspopup", "true");
    opener.setAttribute("aria-expanded", "false");
    opener.setAttribute("aria-controls", "jr-actions-pop");
    const pop = document.createElement("div");
    pop.className = "jr-actions-pop";
    pop.id = "jr-actions-pop";
    pop.hidden = true;
    const close = () => { pop.hidden = true; opener.setAttribute("aria-expanded", "false"); };
    const sheetItem = (label: string, disabled: boolean, run: () => void, expanded?: boolean): HTMLButtonElement => {
      const item = button(label, () => { close(); run(); }, "ua-btn ua-btn--quiet ua-btn--sm");
      item.disabled = disabled;
      if (expanded !== undefined) item.setAttribute("aria-expanded", expanded ? "true" : "false");
      return item;
    };
    const sheetHead = document.createElement("p");
    sheetHead.className = "jr-actions-head";
    sheetHead.textContent = gate || (layout.dirty ? t("jr.sheet-ready") : t("jr.publish-nothing"));
    pop.append(
      sheetHead,
      sheetItem(t("jr.new"), false, () => toggleNew(), openNew),
      sheetItem(t("jr.undo"), layout.history.undo === 0, () => void step("undo")()),
      sheetItem(t("jr.redo"), layout.history.redo === 0, () => void step("redo")()),
      sheetItem(t("jr.history"), false, () => hist.click(), showHistory),
      sheetItem(t("jr.publish-article"), busy || !current?.doc, () => void publishArticle()),
    );
    pop.addEventListener("keydown", (event) => { if (event.key === "Escape") { close(); opener.focus(); } });
    opener.addEventListener("click", () => {
      pop.hidden = !pop.hidden;
      opener.setAttribute("aria-expanded", String(!pop.hidden));
      if (!pop.hidden) pop.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus();
    });
    menu.append(opener, pop);
    const tools = document.createElement("div");
    tools.className = "jr-tools";
    tools.append(add, bps, undo, redo, hist, checkBtn, pub, pubArticle, menu);
    if (why.textContent) tools.append(why);
    bar.append(tabs, tools);
    // The active article tab is in view in the scrolling strip (R5 n-5); only the strip scrolls, never the page.
    requestAnimationFrame(() => {
      const on = tabs.querySelector<HTMLElement>('[aria-pressed="true"]');
      if (!on) return;
      const left = on.offsetLeft - tabs.offsetLeft;
      if (left < tabs.scrollLeft) tabs.scrollLeft = left;
      else if (left + on.offsetWidth > tabs.scrollLeft + tabs.clientWidth) tabs.scrollLeft = left + on.offsetWidth - tabs.clientWidth;
    });
    setBar(
      {
        label: t("jr.publish-layout"),
        short: t("pages.publish"),
        run: () => { if (ready) void publish(); },
        quiet: !ready,
        ariaDisabled: !ready,
        ...(gate ? { ariaLabel: `${t("jr.publish-layout")}: ${gate}` } : {}),
        disabled: busy,
        busy,
      },
      { label: t("jr.check"), run: () => void check(), disabled: busy || !current?.doc },
    );
    // The last result and, next to a quiet Publish layout, the reason it is quiet.
    const line = [...new Set([notice, !ready && !busy ? gate : ""].filter(Boolean))].join(" · ");
    phoneStatus.textContent = line;
    phoneStatus.hidden = line === "";
    if (openNew) {
      bar.append(newArticle());
      if (focusNew) { focusNew = false; requestAnimationFrame(() => bar.querySelector<HTMLInputElement>(".jr-new input")?.focus()); }
    }
  };

  const paintSide = () => {
    side.replaceChildren();
    status.textContent = notice;
    if (!current) {
      const empty = document.createElement("p");
      empty.textContent = t("jr.pick");
      side.append(empty, status);
      return;
    }
    if (current.doc) {
      const outline = document.createElement("ol");
      outline.className = "jr-outline";
      outline.setAttribute("aria-label", t("jr.blocks"));
      for (const node of articleNodes(current.doc)) {
        const item = document.createElement("li");
        item.style.setProperty("--depth", String(node.depth));
        const b = button(nodeName(node.id), () => {
          selected = node.id;
          for (const at of ["desktop", "phone"] as const) toPreview(frames[at], { type: "jr-pick", node: node.id });
          paint();
        }, node.id === selected ? "jr-node is-on" : "jr-node");
        b.setAttribute("aria-current", node.id === selected ? "true" : "false");
        b.title = node.id;
        item.append(b);
        outline.append(item);
      }
      side.append(outline);
      const node = articleNodes(current.doc).find((item) => item.id === selected);
      if (node) {
        const crumb = document.createElement("p");
        crumb.className = "ed-crumb";
        crumb.textContent = `${nodeName(node.id)} · ${bp === "desktop" ? t("jr.bp-desktop") : t("jr.bp-phone")}`;
        crumb.title = node.id;
        const target: JournalTarget = { node: node.id, kind: slots[node.id] ?? node.kind, type: node.type, inRun: node.inRun, inRow: node.inRow };
        side.append(crumb, journalPanel(host(), target, legib[node.id]?.[bp] ?? null));
      }
    }
    side.append(status);
    if (findings.length) {
      const list = document.createElement("div");
      list.className = "jr-guard";
      // One card per problem across both widths, errors before warnings.
      const rank: Record<GuardLevel, number> = { error: 0, warning: 1, note: 2 };
      const merged = mergeWidths(findings).sort((a, b) => rank[a.level] - rank[b.level]);
      for (const item of merged) list.append(guardCard(item, (fix) => void runFix(fix), item.node !== "page" ? () => { selected = item.node; bp = item.width !== 0 && item.width <= 767 ? "phone" : "desktop"; for (const at of ["desktop", "phone"] as const) toPreview(frames[at], { type: "jr-pick", node: item.node }); paint(); } : null));
      side.append(list);
    }
    if (showHistory) {
      side.append(historyList(history, async (id) => {
        await sender.idle();
        try {
          layout = await api.journalGoto(layout.rev, id);
          version += 1;
          rules = layout.rules;
          pushCss();
          history = (await api.journalHistory()).items;
        } catch (error) { notice = detailOf(error); }
        paint();
      }, layout.live?.number ?? null));
      side.append(releasesList(releases, null));
    }
  };

  const paint = () => {
    paintBar();
    paintSide();
    stage.querySelectorAll<HTMLElement>(".jr-frame").forEach((frame) => frame.classList.toggle("is-active", frame.dataset.bp === bp));
  };

  current = articles.find((item) => item.doc) ?? articles[0] ?? null;
  loadFrames();
  paint();
  void session;
}
