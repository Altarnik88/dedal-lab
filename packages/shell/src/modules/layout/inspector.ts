// "Layout" panel of the visual editor inspector: split, gap, type and photo shape as steps.
// Edits apply to the local rule set at once (instant preview) and go to the server through a
// coalescing sender: one slider drag is one request stream with one group key, so it is one
// history step on the server.
import { t, tn } from "../../i18n.ts";
import { ASPECTS, TYPE_STEPS, resolve, ruleKey, type Breakpoint, type Context, type LayoutOp, type LayoutRule, type LayoutValue, type PropName, type ScopeLevel } from "./model.ts";

export type EditorKind = "button" | "heading" | "description" | "photo" | "section" | "header";
export type LayoutScope = ScopeLevel;

export interface LayoutBody { rev: number; group: string; label: string; ops: LayoutOp[] }

export interface Sender { send(group: string, label: string, ops: LayoutOp[]): void; idle(): Promise<void>; pending(): number }

/** Sends queued op groups one request at a time; quick input of one group merges into one request. */
export function createSender(post: (body: LayoutBody) => Promise<void>, rev: () => number, wait = 90): Sender {
  const queue: { group: string; label: string; ops: LayoutOp[] }[] = [];
  let busy: Promise<void> | null = null;
  let timer: ReturnType<typeof setTimeout> | null = null;
  const pump = (): Promise<void> => {
    timer = null;
    if (busy) return busy;
    busy = (async () => {
      while (queue.length) {
        const next = queue.shift()!;
        try { await post({ rev: rev(), ...next }); } catch { /* the host reloads on failure */ }
      }
      busy = null;
    })();
    return busy;
  };
  return {
    send(group, label, ops) {
      const last = queue[queue.length - 1];
      if (last && last.group === group) { last.ops = mergeOps(last.ops, ops); last.label = label; }
      else queue.push({ group, label, ops });
      if (timer) clearTimeout(timer);
      timer = setTimeout(() => void pump(), wait);
    },
    pending() {
      return queue.length;
    },
    async idle() {
      if (timer) { clearTimeout(timer); await pump(); }
      while (busy) await busy;
    },
  };
}

function mergeOps(old: LayoutOp[], next: LayoutOp[]): LayoutOp[] {
  const out = [...old];
  for (const op of next) {
    const key = op.op === "set" ? ruleKey(op.rule) : op.key;
    const at = out.findIndex((item) => (item.op === "set" ? ruleKey(item.rule) : item.key) === key);
    if (at >= 0) out[at] = op;
    else out.push(op);
  }
  return out;
}

export interface LayoutHost {
  kind: EditorKind;
  ctx: Context;
  scope: LayoutScope;
  bp: Breakpoint;
  rules(): LayoutRule[];
  /** Apply locally and preview at once; `group` names the history step on the server. */
  edit(ops: LayoutOp[], group: string, label: string): void;
  /** Pages each scope reaches (item is always 1); null when the page has no such scope. */
  counts?: Partial<Record<LayoutScope, number | null>>;
  setScope?(scope: LayoutScope): void;
  /** Measured width of a slot in the preview frame, if known. */
  width?(node: string): number | null;
  /** Repaint the panel after a drag ends (provenance and Reset follow the new value). */
  refresh?(): void;
  /** Whether a narrower scope lies inside the current one (unknown pages count as inside). */
  member?(level: ScopeLevel, key: string): boolean;
  /** How an item scope key reads in notes ("SKU 10" on products, the article title in the Journal). */
  itemLabel?(key: string): string;
}

export interface Override { key: string; level: ScopeLevel; scopeKey: string }

const RANK: Record<ScopeLevel, number> = { template: 0, category: 1, item: 2 };

/** Narrower rules for this node, prop and bp inside the current scope: pages that keep their own value (ux-spec §4). */
export function overrides(host: LayoutHost, node: string, prop: PropName, bp: Breakpoint = host.bp): Override[] {
  return host.rules()
    .filter((rule) => rule.node === node && rule.set.prop === prop && rule.bp === bp && RANK[rule.scope.level] > RANK[host.scope])
    .filter((rule) => host.member?.(rule.scope.level, rule.scope.key) ?? true)
    .map((rule) => ({ key: ruleKey(rule), level: rule.scope.level, scopeKey: rule.scope.key }));
}

/** "2 pages keep their own value (SKU 10, 11)" and the one-step reset of all of them. */
function keepNote(host: LayoutHost, node: string, prop: PropName, bp: Breakpoint): HTMLElement | null {
  const list = overrides(host, node, prop, bp);
  if (!list.length) return null;
  const row = document.createElement("p");
  row.className = "ed-ly-keep";
  const names = list.map((item) => (item.level === "item" ? (host.itemLabel ? host.itemLabel(item.scopeKey) : `SKU ${item.scopeKey}`) : item.scopeKey)).join(", ");
  const text = document.createElement("span");
  text.textContent = tn("ed.layout-keep", list.length, { list: names });
  const reset = document.createElement("button");
  reset.type = "button";
  reset.className = "quiet ed-ly-keep-reset";
  reset.textContent = t("ed.layout-reset-them");
  reset.addEventListener("click", () => host.edit(list.map((item) => ({ op: "unset", key: item.key })), `reset-overrides:${node}|${prop}|${bp}`, "reset overrides"));
  row.append(text, " · ", reset);
  return row;
}

/** Which slot of the product page an inspector selection edits. */
export const NODE_OF: Partial<Record<EditorKind, string>> = { section: "pdp.hero", photo: "pdp.gallery", heading: "pdp.title", description: "pdp.desc", button: "pdp.buy" };

const LEVEL_LABEL: Record<ScopeLevel, string> = { item: t("ed.layout-level-item"), category: t("ed.layout-level-category"), template: t("ed.layout-level-template") };
const BP_LABEL: Record<Breakpoint, string> = { desktop: t("ed.layout-bp-desktop"), phone: t("ed.layout-bp-phone") };
export const SPACE_PX: Record<string, number> = { none: 0, "2xs": 4, xs: 8, s: 12, m: 16, l: 24, xl: 32, "2xl": 48, "3xl": 80 };
const SPACE_TOKEN_NAME: Record<string, string> = { none: "0", "2xs": "--ua-space-1", xs: "--ua-space-3", s: "--ua-space-5", m: "--ua-space-7", l: "--ua-space-10", xl: "--ua-space-12", "2xl": "--ua-space-14", "3xl": "--ua-space-16" };

function scopeKey(host: LayoutHost, scope: LayoutScope = host.scope): string {
  return scope === "item" ? host.ctx.item ?? "" : scope === "category" ? host.ctx.category ?? "" : host.ctx.template;
}

export function ruleFor(host: LayoutHost, node: string, set: LayoutValue, bp: Breakpoint = host.bp): LayoutRule {
  return { node, scope: { level: host.scope, key: scopeKey(host) }, bp, set };
}

export interface Provenance { text: string; own: boolean; value: unknown; hidden: boolean }

/** "set here · item · desktop", "from template · desktop" or "from base CSS", as in ux-spec §1. */
export function provenance(host: LayoutHost, node: string, prop: PropName, bp: Breakpoint = host.bp): Provenance {
  const hit = resolve(host.rules(), host.ctx, node, prop, bp);
  if (!hit) return { text: t("ed.layout-from-base"), own: false, value: undefined, hidden: false };
  const own = hit.level === host.scope && hit.from === bp;
  const where = `${LEVEL_LABEL[hit.level]} · ${BP_LABEL[hit.from]}`;
  const rank: Record<ScopeLevel, number> = { template: 0, category: 1, item: 2 };
  return { text: own ? t("ed.layout-set-here", { where }) : t("ed.layout-from", { where }), own, value: hit.value, hidden: rank[hit.level] > rank[host.scope] };
}

export function field(label: string, from: Provenance, control: HTMLElement, reset: (() => void) | null, host: LayoutHost, at?: { node: string; prop: PropName; bp: Breakpoint }): HTMLElement {
  const box = document.createElement("div");
  box.className = "ed-ly-field";
  const head = document.createElement("div");
  head.className = "ed-ly-head";
  const name = document.createElement("span");
  name.textContent = label;
  const note = document.createElement("small");
  note.className = from.own ? "ed-ly-from is-own" : "ed-ly-from";
  note.textContent = from.text;
  head.append(name, note);
  if (reset) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "quiet ed-ly-reset";
    button.textContent = t("ed.layout-reset");
    button.addEventListener("click", reset);
    head.append(button);
  }
  box.append(head, control);
  if (from.hidden) {
    const warn = document.createElement("p");
    warn.className = "ed-ly-note";
    warn.textContent = t("ed.layout-hidden-by-narrower", { level: LEVEL_LABEL[host.scope] });
    box.append(warn);
  }
  const keep = at ? keepNote(host, at.node, at.prop, at.bp) : null;
  if (keep) box.append(keep);
  return box;
}

export function steps<T extends string | number | boolean>(values: readonly T[], current: unknown, text: (value: T) => string, pick: (value: T) => void, label: string, title?: (value: T) => string): HTMLElement {
  const row = document.createElement("div");
  row.className = "ed-segment ed-ly-steps";
  row.setAttribute("role", "group");
  row.setAttribute("aria-label", label);
  for (const value of values) {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = text(value);
    if (title) button.title = title(value);
    button.className = current === value ? "is-on" : "";
    button.setAttribute("aria-pressed", current === value ? "true" : "false");
    button.addEventListener("click", () => pick(value));
    row.append(button);
  }
  return row;
}

export function unset(host: LayoutHost, node: string, prop: PropName, bp: Breakpoint = host.bp): () => void {
  const key = ruleKey(ruleFor(host, node, { prop, value: 0 } as LayoutValue, bp));
  return () => host.edit([{ op: "unset", key }], key, "reset");
}

/** Hint of the split handle: `split 8 · --ua-l-a: 8 · 745 px` (px once the preview measured it). */
/** The words for a split, the same under the steps and on the edge tip (m-2): "6 of 12 columns · 462 px". */
export function splitHint(value: number, px: number | null, cols = 12): string {
  const words = t("ed.edge-valuetext", { n: value, of: cols });
  return px === null ? words : `${words} · ${Math.round(px)} px`;
}

function splitField(host: LayoutHost): HTMLElement {
  const node = "pdp.hero";
  const bp: Breakpoint = "desktop";
  const from = provenance(host, node, "split", bp);
  let current = typeof from.value === "number" ? from.value : 6;
  const wrap = document.createElement("div");
  wrap.className = "ed-ly-split";
  const bar = document.createElement("i");
  bar.className = "ed-ly-bar";
  bar.style.setProperty("--a", String(current));
  bar.append(document.createElement("b"), document.createElement("span"));
  const range = document.createElement("input");
  range.type = "range";
  range.min = "3";
  range.max = "9";
  range.step = "1";
  range.value = String(current);
  range.setAttribute("aria-label", t("ed.layout-photo-width"));
  const hint = document.createElement("output");
  hint.className = "ed-ly-hint";
  hint.dataset.node = "pdp.gallery";
  hint.dataset.split = String(current);
  hint.textContent = splitHint(current, host.width?.("pdp.gallery") ?? null);
  const set = (value: number, label = "split") => {
    current = Math.min(9, Math.max(3, Math.round(value)));
    range.value = String(current);
    range.setAttribute("aria-valuetext", t("ed.layout-columns", { a: current }));
    bar.style.setProperty("--a", String(current));
    hint.dataset.split = String(current);
    hint.textContent = splitHint(current, null);
    minus.disabled = current <= 3;
    plus.disabled = current >= 9;
    const rule = ruleFor(host, node, { prop: "split", value: current }, bp);
    host.edit([{ op: "set", rule }], ruleKey(rule), label);
  };
  const stepper = (label: string, sign: string, delta: number) => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "quiet ed-ly-step";
    button.textContent = sign;
    button.setAttribute("aria-label", label);
    button.addEventListener("click", () => set(current + delta, "split-step"));
    return button;
  };
  const minus = stepper(t("ed.layout-narrower"), "−", -1);
  const plus = stepper(t("ed.layout-wider"), "+", 1);
  minus.disabled = current <= 3;
  plus.disabled = current >= 9;
  range.addEventListener("input", () => set(Number(range.value)));
  range.addEventListener("change", () => host.refresh?.());
  wrap.append(bar, minus, range, plus, hint);
  return field(t("ed.layout-photo-width"), from, wrap, from.own ? unset(host, node, "split", bp) : null, host, { node, prop: "split", bp });
}

/** Phone split (ux-spec §2): 1-3 of 4 columns or stacked. A desktop value never shows on phone. */
function phoneSplitField(host: LayoutHost): HTMLElement {
  const node = "pdp.hero";
  const bp: Breakpoint = "phone";
  const from = provenance(host, node, "split", bp);
  const values = [1, 2, 3, "stack"] as const;
  const control = steps(values, from.value ?? "stack", (value) => (value === "stack" ? t("ed.layout-stack") : `${value}/4`), (value) => {
    const rule = ruleFor(host, node, { prop: "split", value }, bp);
    host.edit([{ op: "set", rule }], ruleKey(rule), "split-phone");
  }, t("ed.layout-photo-width"), (value) => (value === "stack" ? "split stack · --ua-l-a: 4" : splitHint(value, null)));
  return field(t("ed.layout-photo-width"), from, control, from.own ? unset(host, node, "split", bp) : null, host, { node, prop: "split", bp });
}

/** "Show on this breakpoint": the slot stays in the document, only this bp hides it. */
function visibleField(host: LayoutHost, node: string): HTMLElement {
  const from = provenance(host, node, "visible");
  const shown = from.value !== false;
  const control = steps([true, false] as const, shown, (value) => (value ? t("ed.layout-shown") : t("ed.layout-hidden")), (value) => {
    const rule = ruleFor(host, node, { prop: "visible", value });
    host.edit([{ op: "set", rule }], ruleKey(rule), "visible");
  }, t("ed.layout-show-on-bp"));
  return field(t("ed.layout-show-on-bp"), from, control, from.own ? unset(host, node, "visible") : null, host, { node, prop: "visible", bp: host.bp });
}

function gapField(host: LayoutHost): HTMLElement {
  const node = "pdp.hero";
  const from = provenance(host, node, "gap");
  const shown = ["xs", "s", "m", "l", "xl", "2xl"] as const;
  const control = steps(shown, from.value, (value) => value.toUpperCase(), (value) => {
    const rule = ruleFor(host, node, { prop: "gap", value });
    host.edit([{ op: "set", rule }], ruleKey(rule), "gap");
  }, t("ed.layout-gap"), (value) => `gap ${value} · ${SPACE_TOKEN_NAME[value]} · ${SPACE_PX[value]} px`);
  return field(t("ed.layout-gap"), from, control, from.own ? unset(host, node, "gap") : null, host, { node, prop: "gap", bp: host.bp });
}

function typeField(host: LayoutHost, node: string): HTMLElement {
  const from = provenance(host, node, "type");
  const control = steps(TYPE_STEPS, from.value, (value) => (value < 0 ? "−1" : String(value)), (value) => {
    const rule = ruleFor(host, node, { prop: "type", value });
    host.edit([{ op: "set", rule }], ruleKey(rule), "type");
  }, t("ed.layout-type"), (value) => `type ${value} · --ua-type-${value < 0 ? "m1" : value}`);
  return field(t("ed.layout-type"), from, control, from.own ? unset(host, node, "type") : null, host, { node, prop: "type", bp: host.bp });
}

function aspectField(host: LayoutHost): HTMLElement {
  const node = "pdp.gallery";
  const from = provenance(host, node, "aspect");
  const control = steps(ASPECTS, from.value, (value) => (value === "auto" ? t("ed.layout-aspect-auto") : value), (value) => {
    const rule = ruleFor(host, node, { prop: "aspect", value });
    host.edit([{ op: "set", rule }], ruleKey(rule), "aspect");
  }, t("ed.layout-aspect"));
  return field(t("ed.layout-aspect"), from, control, from.own ? unset(host, node, "aspect") : null, host, { node, prop: "aspect", bp: host.bp });
}

/** "Edits write to" Item / Category / Template, each with the number of pages it reaches. */
export function scopeSwitch(host: LayoutHost, labels?: Partial<Record<LayoutScope, string>>): HTMLElement {
  const box = document.createElement("div");
  box.className = "ed-ly-scope";
  const title = document.createElement("span");
  title.textContent = t("ed.layout-writes-to");
  const row = document.createElement("div");
  row.className = "ed-segment";
  row.setAttribute("role", "group");
  row.setAttribute("aria-label", t("ed.layout-writes-to"));
  for (const level of ["item", "category", "template"] as const) {
    const count = level === "item" ? 1 : host.counts?.[level] ?? null;
    const available = level === "item" || (scopeKey(host, level) !== "" && count !== null);
    const button = document.createElement("button");
    button.type = "button";
    button.className = host.scope === level ? "is-on" : "";
    button.setAttribute("aria-pressed", host.scope === level ? "true" : "false");
    const name = labels?.[level] ?? LEVEL_LABEL[level];
    button.textContent = count === null ? name : `${name} ${count}`;
    button.title = t("ed.layout-pages", { count: count ?? 0 });
    button.disabled = !available;
    button.addEventListener("click", () => host.setScope?.(level));
    row.append(button);
  }
  box.append(title, row);
  return box;
}

/** The panel for the selected element, or null when the element has no layout slot. */
export function layoutPanel(host: LayoutHost): HTMLElement | null {
  const node = NODE_OF[host.kind];
  if (!node) return null;
  const box = document.createElement("div");
  box.className = "ed-ly";
  box.dataset.prop = t("ed.layout-search");
  box.append(scopeSwitch(host));
  if ((host.kind === "section" || host.kind === "photo") && host.bp === "desktop") box.append(splitField(host));
  if ((host.kind === "section" || host.kind === "photo") && host.bp === "phone") box.append(phoneSplitField(host));
  if (host.kind === "section") box.append(gapField(host));
  if (host.kind === "photo") box.append(aspectField(host));
  if (host.kind === "heading" || host.kind === "description" || host.kind === "button") box.append(typeField(host, node));
  if (host.kind !== "section" && host.kind !== "header") box.append(visibleField(host, node));
  return box;
}

export type Preset = "photo-left" | "price-top" | "wide-photo";

/** The three section presets of the inspector as rule edits (they used to change nothing). */
export function presetOps(host: LayoutHost, preset: Preset): LayoutOp[] {
  const split = (value: number): LayoutOp => ({ op: "set", rule: ruleFor(host, "pdp.hero", { prop: "split", value }, "desktop") });
  const order = (bp: Breakpoint, value: number): LayoutOp => ({ op: "set", rule: ruleFor(host, "pdp.info", { prop: "order", value }, bp) });
  if (preset === "wide-photo") return [split(8), order("desktop", 0), order("phone", 0)];
  if (preset === "price-top") return [split(6), order("desktop", -1), order("phone", -1)];
  return [split(6), order("desktop", 0), order("phone", 0)];
}

export function activePreset(host: LayoutHost): Preset | null {
  const split = resolve(host.rules(), host.ctx, "pdp.hero", "split", "desktop")?.value;
  const order = resolve(host.rules(), host.ctx, "pdp.info", "order", "desktop")?.value ?? 0;
  if (order === -1) return "price-top";
  if (split === 8) return "wide-photo";
  if (split === undefined || split === 6) return "photo-left";
  return null;
}
