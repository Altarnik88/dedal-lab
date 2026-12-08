// Publish guard of the layout editor (ux-spec §7, ARCH §6). The preview frames report what they
// rendered (`ed-facts` from the bridge); this module turns facts plus rules into findings with
// one-click fixes. Pure: no DOM, so the thresholds are unit-tested.
import { ASPECTS, TYPE_SCALE, TYPE_STEPS, resolve, ruleKey, type Breakpoint, type Context, type LayoutOp, type LayoutRule, type LayoutValue, type ScopeLevel, type Slots } from "./model.ts";

export type GuardCode = "contrast" | "target" | "overflow" | "primary" | "measure" | "weight" | "conflict" | "legibility" | "motion";
export type GuardLevel = "error" | "warning" | "note";

export interface TextFact { tag: string; text: string; size: number; weight: number; color: string; bg: string; word: string; longest: number; width: number; chars: number }
export interface TargetFact { tag: string; w: number; h: number; text: string }
export interface MediaFact { w: number; h: number; nw: number; nh: number }
/** Journal hero: needed scrim from the picture's luma steps, applied scrim as rendered (journal bridge). */
export interface LegibilityFact { known: boolean; need: number | null; applied: number; chosen: "auto" | "soft" | "strong"; align: string }
export interface NodeFact { node: string; x: number; y: number; w: number; h: number; shown: boolean; animated: boolean; texts: TextFact[]; targets: TargetFact[]; media: MediaFact[]; legibility?: LegibilityFact | null }
export interface Facts { width: number; scroll: number; fold: number; nodes: NodeFact[] }

/** A fix is layout ops, or the style-track ink colour for a node (text colour lives there). */
export interface Fix { label: string; ops?: LayoutOp[]; ink?: string; /** A host action instead of ops: `measure` re-measures a picture's brightness. */ act?: "measure"; media?: string }
export interface Finding { code: GuardCode; level: GuardLevel; node: string; width: number; detail: string; fixes: Fix[]; /** Another product of the same release (its name), when the check covered more than the open one. */ item?: string }

export interface GuardInput {
  facts: Facts;
  rules: readonly LayoutRule[];
  ctx: Context;
  slots: Slots;
  /** Where fixes write: the scope the editor writes to right now. */
  scope: { level: ScopeLevel; key: string };
  /** First-visit page weight of the sample at base layout (KB, from the weigh model). */
  pageKb: number;
}

export const WARN_KB = 350;
export const ERROR_KB = 700;
const MEASURE = [35, 90] as const;
const MAX_ABOVE_FOLD = 6;

export function bpOf(width: number): Breakpoint {
  return width <= 767 ? "phone" : "desktop";
}

function rgb(text: string): [number, number, number, number] | null {
  const m = text.match(/[\d.]+/g);
  if (!m || m.length < 3) return null;
  return [Number(m[0]), Number(m[1]), Number(m[2]), m.length > 3 ? Number(m[3]) : 1];
}

function luminance([r, g, b]: [number, number, number, number]): number {
  const lin = (v: number) => {
    const c = v / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}

export function ratio(fg: string, bg: string): number {
  const f = rgb(fg);
  const b = rgb(bg);
  if (!f || !b) return 21;
  // a translucent text colour is blended over its background first
  const a = f[3];
  const mixed: [number, number, number, number] = [f[0] * a + b[0] * (1 - a), f[1] * a + b[1] * (1 - a), f[2] * a + b[2] * (1 - a), 1];
  const [hi, lo] = [luminance(mixed), luminance(b)].sort((x, y) => y - x) as [number, number];
  return (hi + 0.05) / (lo + 0.05);
}

/** Pixel size of a type step at a container width (the fluid steps are `clamp(min, a + b cqi, max)`). */
export function stepPx(step: number, container: number): number {
  const row = TYPE_SCALE[step + 1];
  if (!row) return 16;
  const size = row[1];
  const fluid = size.match(/^clamp\((\d+)px,calc\((\d+)px \+ ([\d.]+)cqi\),(\d+)px\)$/);
  if (!fluid) return Number.parseFloat(size);
  const [min, base, per, max] = fluid.slice(1).map(Number) as [number, number, number, number];
  return Math.min(max, Math.max(min, base + (per * container) / 100));
}

function setOp(input: GuardInput, node: string, set: LayoutValue, bp: Breakpoint): LayoutOp {
  const rule: LayoutRule = { node, scope: { ...input.scope }, bp, set };
  return { op: "set", rule };
}

/** Photo transfer estimate: rendered area at 2x density, about 0.1 byte per device pixel. */
export function photoKb(w: number, h: number): number {
  return (w * h * 4 * 0.1) / 1024;
}

const ASPECT_RATIO: Record<string, number> = { "1:1": 1, "4:5": 0.8, "3:4": 0.75, "3:2": 1.5, "16:9": 16 / 9, "21:9": 21 / 9 };

/** Page weight at this frame (ux-spec §7 model): the base weight of the sample, plus or minus the photo area against its base box. */
export function pageWeight(input: GuardInput, gallery: NodeFact | undefined, bp: Breakpoint, aspect?: string): number {
  const media = gallery?.media[0];
  if (!media || !gallery) return input.pageKb;
  const split = resolve(input.rules, input.ctx, "pdp.hero", "split", bp)?.value;
  const cols = bp === "phone" ? 4 : 12;
  const span = typeof split === "number" ? split : bp === "phone" ? 4 : 6;
  const baseSpan = bp === "phone" ? 4 : 6;
  const natural = media.nw > 0 && media.nh > 0 ? media.nw / media.nh : media.w / Math.max(1, media.h);
  const baseW = (media.w * baseSpan) / Math.min(cols, span);
  const baseH = baseW / natural;
  const shape = aspect && ASPECT_RATIO[aspect] ? ASPECT_RATIO[aspect]! : media.w / Math.max(1, media.h);
  const nowH = media.w / shape;
  return Math.round(input.pageKb + photoKb(media.w, nowH) - photoKb(baseW, baseH));
}

export function findings(input: GuardInput): Finding[] {
  const { facts, rules, ctx, slots } = input;
  const width = facts.width;
  const bp = bpOf(width);
  const out: Finding[] = [];
  const push = (code: GuardCode, level: GuardLevel, node: string, detail: string, fixes: Fix[] = []) => out.push({ code, level, node, width, detail, fixes });
  const container = facts.nodes.find((item) => item.node === "pdp.hero")?.w ?? width;

  // primary: the buy button is never hidden (rule or rendered)
  for (const [node, kind] of Object.entries(slots)) {
    if (kind !== "action") continue;
    const visible = resolve(rules, ctx, node, "visible", bp);
    const fact = facts.nodes.find((item) => item.node === node);
    if (visible?.value === false || (fact && !fact.shown)) {
      const fixes: Fix[] = [];
      if (visible?.value === false) {
        const key = ruleKey({ node, scope: { level: visible.level, key: keyOf(ctx, visible.level) }, bp: visible.from, set: { prop: "visible" } });
        fixes.push({ label: "show", ops: [{ op: "unset", key }] });
      }
      push("primary", "error", node, `hidden at ${width}`, fixes);
    }
    const motion = resolve(rules, ctx, node, "motion", bp)?.value as { preset?: string } | undefined;
    if (motion && motion.preset && motion.preset !== "none") push("motion", "error", node, "the primary action never moves", [{ label: "motion-none", ops: [setOp(input, node, { prop: "motion", value: { preset: "none", speed: "normal", delay: 0, trigger: "enter" } }, bp)] }]);
  }

  // overflow: the page never scrolls sideways; a title word fits its column
  if (facts.scroll > width + 1) {
    // The slot reaching furthest right makes the page wide: offer its own way back (R4-W1, R3-W8).
    const wide = facts.nodes.filter((item) => item.shown && item.node !== "page" && item.x + item.w > width + 1).sort((a, b) => b.x + b.w - (a.x + a.w))[0];
    const fixes: Fix[] = [];
    const split = resolve(rules, ctx, "pdp.hero", "split", bp);
    if (slots["pdp.hero"] === "row" && bp === "phone" && split && split.value !== "stack") fixes.push({ label: "stack", ops: [setOp(input, "pdp.hero", { prop: "split", value: "stack" }, bp)] });
    if (wide) {
      const keys = rules.filter((rule) => rule.node === wide.node && rule.bp === bp && rule.scope.key === keyOf(ctx, rule.scope.level)).map((rule) => ruleKey(rule));
      if (keys.length && !(wide.node === "pdp.hero" && fixes.length)) fixes.push({ label: "reset-slot", ops: keys.map((key) => ({ op: "unset", key })) });
    }
    push("overflow", "error", wide?.node ?? "page", `page is ${facts.scroll} px wide in a ${width} px frame`, fixes.slice(0, 2));
  }
  for (const fact of facts.nodes) {
    if (!fact.shown) continue;
    const kind = slots[fact.node];
    for (const text of fact.texts) {
      if (text.longest > text.width + 1 && text.size >= 18) {
        const fixes: Fix[] = [];
        if (kind === "text" || kind === "hero" || kind === "action") {
          const scale = text.longest / text.size;
          const fits = [...TYPE_STEPS].reverse().find((step) => scale * stepPx(step, container) <= text.width);
          // The largest step that fits; when none does, the smallest step still helps and narrows the gap (R3-W8).
          const step = fits ?? TYPE_STEPS[0];
          const now = resolve(rules, ctx, fact.node, "type", bp)?.value;
          if (now !== step) fixes.push({ label: `title ${step}`, ops: [setOp(input, fact.node, { prop: "type", value: step }, bp)] });
        }
        // Beside the photo on desktop, a narrower photo gives the text column room.
        const split = resolve(rules, ctx, "pdp.hero", "split", bp)?.value;
        const span = typeof split === "number" ? split : 6;
        if (slots["pdp.hero"] === "row" && bp === "desktop" && fact.node !== "pdp.hero" && fact.node !== "pdp.gallery" && span > 3) fixes.push({ label: "split", ops: [setOp(input, "pdp.hero", { prop: "split", value: span - 1 }, bp)] });
        push("overflow", "error", fact.node, `"${text.word}" ${text.longest} px in ${text.width} px`, fixes);
        break;
      }
    }
  }

  // contrast: AA, 3:1 for large text
  for (const fact of facts.nodes) {
    if (!fact.shown) continue;
    for (const text of fact.texts) {
      const need = text.size >= 24 || (text.weight >= 700 && text.size >= 18.66) ? 3 : 4.5;
      const value = ratio(text.color, text.bg);
      if (value + 0.005 < need) {
        push("contrast", "error", fact.node, `${value.toFixed(2)}:1, needs ${need}:1`, [{ label: "ink", ink: fact.node }]);
        break;
      }
    }
  }

  // target: 44 px on phone, 24 px on desktop, only inside slots
  const min = bp === "phone" ? 44 : 24;
  for (const fact of facts.nodes) {
    if (!fact.shown) continue;
    const small = fact.targets.find((target) => target.h < min || target.w < min);
    if (!small) continue;
    const kind = slots[fact.node];
    const fixes: Fix[] = kind === "action" || kind === "text" ? [{ label: "type 0", ops: [setOp(input, fact.node, { prop: "type", value: 0 }, bp)] }] : [];
    push("target", "error", fact.node, `${small.w} × ${small.h} px, needs ${min}`, fixes);
  }

  // measure: 35 to 90 characters per line
  for (const fact of facts.nodes) {
    if (!fact.shown) continue;
    const long = fact.texts.find((text) => text.chars > 0 && (text.chars < MEASURE[0] || text.chars > MEASURE[1]));
    if (!long) continue;
    const fixes: Fix[] = [];
    const columns = resolve(rules, ctx, fact.node, "columns", bp)?.value;
    if (typeof columns === "number" && columns > 1 && long.chars < MEASURE[0]) fixes.push({ label: "columns", ops: [setOp(input, fact.node, { prop: "columns", value: columns - 1 }, bp)] });
    const split = resolve(rules, ctx, "pdp.hero", "split", bp)?.value;
    if (slots["pdp.hero"] === "row" && bp === "desktop" && long.chars < MEASURE[0] && typeof split === "number" && split > 3) fixes.push({ label: "split", ops: [setOp(input, "pdp.hero", { prop: "split", value: split - 1 }, bp)] });
    push("measure", "warning", fact.node, `${long.chars} characters per line`, fixes);
  }

  // weight: warning above 350 KB, error above 700 KB (the owner may confirm)
  const gallery = facts.nodes.find((item) => item.node === "pdp.gallery");
  if (gallery && input.pageKb > 0) {
    const kb = pageWeight(input, gallery, bp);
    if (kb > WARN_KB) {
      const level: GuardLevel = kb > ERROR_KB ? "error" : "warning";
      const limit = level === "error" ? ERROR_KB : WARN_KB;
      const media = gallery.media[0];
      const nowShape = media ? media.w / Math.max(1, media.h) : 1;
      const flatter = ASPECTS.filter((aspect) => aspect !== "auto" && ASPECT_RATIO[aspect]! > nowShape + 0.01);
      // errors get the flattest shape when none fits; a warning only gets a fix that clears it
      const fit = flatter.find((aspect) => pageWeight(input, gallery, bp, aspect) <= limit) ?? (level === "error" ? flatter[flatter.length - 1] : undefined);
      const fixes: Fix[] = fit ? [{ label: `aspect ${fit}`, ops: [setOp(input, "pdp.gallery", { prop: "aspect", value: fit }, "desktop")] }] : [];
      push("weight", level, "pdp.gallery", `${kb} KB first visit`, fixes);
    }
  }

  // motion: at most six animated nodes above the fold
  const moving = facts.nodes.filter((fact) => {
    const preset = (resolve(rules, ctx, fact.node, "motion", bp)?.value as { preset?: string } | undefined)?.preset;
    return fact.shown && fact.y < facts.fold && preset && preset !== "none";
  });
  if (moving.length > MAX_ABOVE_FOLD) push("motion", "error", moving[0]!.node, `${moving.length} animated blocks above the fold`);

  // conflict: sticky + parallax-lite on one node
  for (const node of Object.keys(slots)) {
    const sticky = resolve(rules, ctx, node, "sticky", bp)?.value === true;
    const preset = (resolve(rules, ctx, node, "motion", bp)?.value as { preset?: string } | undefined)?.preset;
    if (sticky && preset === "parallax-lite") push("conflict", "error", node, "sticky and parallax-lite", [
      { label: "sticky-off", ops: [setOp(input, node, { prop: "sticky", value: false }, bp)] },
      { label: "motion-none", ops: [setOp(input, node, { prop: "motion", value: { preset: "none", speed: "normal", delay: 0, trigger: "enter" } }, bp)] },
    ]);
  }
  return out;
}

function keyOf(ctx: Context, level: ScopeLevel): string {
  return level === "item" ? ctx.item ?? "" : level === "category" ? ctx.category ?? "" : ctx.template;
}

export const blocking = (list: readonly Finding[], confirmWeight = false): Finding[] => list.filter((item) => item.level === "error" && !(confirmWeight && item.code === "weight"));

/** The wire form of a finding for `POST /api/editor/layout/guard` (fixes stay in the shell). */
export const wire = (list: readonly Finding[]) => list.map(({ code, level, node, detail }) => ({ code, level, node, detail }));

/** Sample key of a card for the guard report: `template|category|sku`. */
export const sampleOf = (card: { template: string; category?: string | undefined; sku: string }, scopeKey: (value: string) => string = (value) => value) => `${card.template}|${card.category ? scopeKey(card.category) : ""}|${card.sku}`;
