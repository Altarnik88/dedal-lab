// Inspector of the journal editor: the placements of the designer proto (bleed / inset / wide,
// wrap left or right, pull quote type, drop cap, 2-3 columns, sidebar split, sticky story,
// gallery) as rule steps on the selected block. Phone values ARCH forbids (columns > 1, wrap,
// sticky) stay visible but disabled, with the reason in the title and the live region (ux-spec §3).
import { t } from "../../i18n.ts";
import { field, provenance, ruleFor, scopeSwitch, steps, unset, type LayoutHost } from "./inspector.ts";
import { ASPECTS, TYPE_STEPS, ruleKey, type LayoutValue, type NodeKind, type PropName } from "./model.ts";
import type { LegibilityFact } from "./guard.ts";

export interface JournalTarget {
  node: string;
  kind: NodeKind;
  /** Block type in the document (`hero`, `run`, `figure`, `quote`, `gallery`, `aside`, `steps`, `row`, `heading`). */
  type: string;
  inRun: boolean;
  inRow: boolean;
}

const PLACES = ["text", "inset", "wide", "full"] as const;

function setter<P extends PropName>(host: LayoutHost, node: string, prop: P, label: string) {
  return (value: Extract<LayoutValue, { prop: P }>["value"]) => {
    const rule = ruleFor(host, node, { prop, value } as LayoutValue);
    host.edit([{ op: "set", rule }], ruleKey(rule), label);
  };
}

/** Segment buttons where some values are forbidden on this breakpoint: struck through, and the reason
 *  as a visible note under the row (R4-m-9), not a tooltip. */
function limited<T extends string | number | boolean>(values: readonly T[], current: unknown, text: (value: T) => string, pick: (value: T) => void, label: string, forbidden: (value: T) => string | null): HTMLElement {
  const row = steps(values, current, text, pick, label);
  const reasons = new Set<string>();
  const note = document.createElement("p");
  note.className = "jr-note";
  note.id = `jr-note-${++noteSeq}`;
  row.querySelectorAll("button").forEach((button, index) => {
    const value = values[index];
    if (value === undefined) return;
    const why = forbidden(value);
    if (!why) return;
    button.disabled = true;
    button.classList.add("is-forbidden");
    button.setAttribute("aria-describedby", note.id);
    reasons.add(why);
  });
  if (reasons.size === 0) return row;
  note.textContent = [...reasons].join(" ");
  const box = document.createElement("div");
  box.className = "jr-limited";
  box.append(row, note);
  return box;
}

let noteSeq = 0;

function placeField(host: LayoutHost, node: string): HTMLElement {
  const from = provenance(host, node, "place");
  const control = steps(PLACES, from.value, (value) => t(`jr.place-${value}`), setter(host, node, "place", "place"), t("jr.place"));
  return field(t("jr.place"), from, control, from.own ? unset(host, node, "place") : null, host, { node, prop: "place", bp: host.bp });
}

function wrapField(host: LayoutHost, node: string): HTMLElement {
  const from = provenance(host, node, "wrap");
  const phone = host.bp === "phone";
  const control = limited(["start", "none", "end"] as const, from.value ?? "none", (value) => t(`jr.wrap-${value}`), setter(host, node, "wrap", "wrap"), t("jr.wrap"), (value) => (phone && value !== "none" ? t("jr.phone-no-wrap") : null));
  return field(t("jr.wrap"), from, control, from.own ? unset(host, node, "wrap") : null, host, { node, prop: "wrap", bp: host.bp });
}

function stickyField(host: LayoutHost, node: string): HTMLElement {
  const from = provenance(host, node, "sticky");
  const phone = host.bp === "phone";
  const control = limited([false, true] as const, from.value ?? false, (value) => (value ? t("jr.sticky-on") : t("jr.sticky-off")), setter(host, node, "sticky", "sticky"), t("jr.sticky"), (value) => (phone && value ? t("jr.phone-no-sticky") : null));
  return field(t("jr.sticky"), from, control, from.own ? unset(host, node, "sticky") : null, host, { node, prop: "sticky", bp: host.bp });
}

function columnsField(host: LayoutHost, node: string): HTMLElement {
  const from = provenance(host, node, "columns");
  const phone = host.bp === "phone";
  const control = limited([1, 2, 3] as const, from.value ?? 1, (value) => String(value), setter(host, node, "columns", "columns"), t("jr.columns"), (value) => (phone && value > 1 ? t("jr.phone-one-column") : null));
  return field(t("jr.columns"), from, control, from.own ? unset(host, node, "columns") : null, host, { node, prop: "columns", bp: host.bp });
}

function dropCapField(host: LayoutHost, node: string): HTMLElement {
  const from = provenance(host, node, "dropCap");
  const phone = host.bp === "phone";
  const control = limited([0, 2, 3] as const, from.value ?? 0, (value) => (value === 0 ? t("jr.cap-off") : t("jr.cap-lines", { n: value })), setter(host, node, "dropCap", "drop cap"), t("jr.cap"), (value) => (phone && value === 3 ? t("jr.phone-cap-two") : null));
  return field(t("jr.cap"), from, control, from.own ? unset(host, node, "dropCap") : null, host, { node, prop: "dropCap", bp: host.bp });
}

function aspectField(host: LayoutHost, node: string): HTMLElement {
  const from = provenance(host, node, "aspect");
  const control = steps(ASPECTS.filter((value) => value !== "auto"), from.value, (value) => value, setter(host, node, "aspect", "aspect"), t("ed.layout-aspect"));
  return field(t("ed.layout-aspect"), from, control, from.own ? unset(host, node, "aspect") : null, host, { node, prop: "aspect", bp: host.bp });
}

function typeField(host: LayoutHost, node: string): HTMLElement {
  const from = provenance(host, node, "type");
  const control = steps(TYPE_STEPS, from.value, (value) => (value < 0 ? "−1" : String(value)), setter(host, node, "type", "type"), t("ed.layout-type"));
  return field(t("ed.layout-type"), from, control, from.own ? unset(host, node, "type") : null, host, { node, prop: "type", bp: host.bp });
}

function alignField(host: LayoutHost, node: string): HTMLElement {
  const from = provenance(host, node, "align");
  const control = steps(["start", "center", "end"] as const, from.value ?? "end", (value) => t(`jr.align-${value}`), setter(host, node, "align", "align"), t("jr.align"));
  return field(t("jr.align"), from, control, from.own ? unset(host, node, "align") : null, host, { node, prop: "align", bp: host.bp });
}

function splitField(host: LayoutHost, node: string): HTMLElement {
  const from = provenance(host, node, "split");
  const values = host.bp === "desktop" ? ([3, 4, 5, 6, 7, 8, 9] as const) : ([1, 2, 3, "stack"] as const);
  const total = host.bp === "desktop" ? 12 : 4;
  const control = steps<number | string>(values, from.value ?? (host.bp === "desktop" ? 6 : "stack"), (value) => (value === "stack" ? t("ed.layout-stack") : `${value}/${total}`), (value) => setter(host, node, "split", "split")(value as number | "stack"), t("jr.split"));
  return field(t("jr.split"), from, control, from.own ? unset(host, node, "split") : null, host, { node, prop: "split", bp: host.bp });
}

function scrimField(host: LayoutHost, node: string, legib: LegibilityFact | null | undefined): HTMLElement {
  const from = provenance(host, node, "scrim");
  const control = steps(["auto", "soft", "strong"] as const, from.value ?? "auto", (value) => t(`jr.scrim-${value}`), setter(host, node, "scrim", "scrim"), t("jr.scrim"));
  const box = field(t("jr.scrim"), from, control, from.own ? unset(host, node, "scrim") : null, host, { node, prop: "scrim", bp: host.bp });
  const list = document.createElement("dl");
  list.className = "jr-legib";
  list.setAttribute("aria-live", "polite");
  const row = (term: string, value: string) => {
    const dt = document.createElement("dt");
    dt.textContent = term;
    const dd = document.createElement("dd");
    dd.textContent = value;
    list.append(dt, dd);
  };
  if (!legib) row(t("jr.legib-needed"), t("jr.legib-measuring"));
  else if (!legib.known || legib.need === null) row(t("jr.legib-needed"), t("jr.legib-unknown"));
  else {
    row(t("jr.legib-needed"), `${legib.need.toFixed(2)} · 4.5:1`);
    row(t("jr.legib-applied"), legib.applied.toFixed(2) + (legib.chosen !== "auto" && legib.applied > (legib.chosen === "soft" ? 0.38 : 0.72) + 0.005 ? ` (${t("jr.legib-raised", { from: t(`jr.scrim-${legib.chosen}`) })})` : ""));
  }
  box.append(list);
  return box;
}

const KIND_LABEL: Record<string, string> = {};

export function blockLabel(type: string): string {
  return KIND_LABEL[type] ?? t(`jr.block-${type}` as Parameters<typeof t>[0]);
}

/** Fields for the selected block (ux-spec §3): scope switch first, then what this block can do. */
export function journalPanel(host: LayoutHost, target: JournalTarget, legib?: LegibilityFact | null): HTMLElement {
  const box = document.createElement("div");
  box.className = "ed-ly jr-panel";
  box.append(scopeSwitch(host, { item: t("jr.level-item"), category: t("jr.level-category"), template: t("jr.level-template") }));
  const { node, kind, type } = target;
  if (kind === "row") box.append(splitField(host, node));
  if ((kind === "block" || kind === "run" || kind === "hero" || kind === "row" || (kind === "media" && !target.inRun && !target.inRow)) && !target.inRow) box.append(placeField(host, node));
  if (kind === "media" && target.inRun) box.append(wrapField(host, node));
  if (kind === "media" && target.inRow) box.append(stickyField(host, node));
  if (kind === "run") box.append(columnsField(host, node), dropCapField(host, node));
  if (kind === "media" || kind === "hero") box.append(aspectField(host, node));
  if (kind === "hero") box.append(alignField(host, node), scrimField(host, node, legib));
  if (kind === "text" || kind === "run" || kind === "hero" || type === "quote") box.append(typeField(host, node));
  return box;
}
