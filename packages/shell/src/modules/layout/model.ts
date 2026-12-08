// Layout rules of the visual editor. Mirror of crates/admin-bff/src/layout/{model,compile,resolve}.rs:
// the shell compiles locally for an instant preview, the server validates, stores and compiles the
// same bytes (fixtures/layout/golden.json keeps both sides equal).

export type Breakpoint = "desktop" | "phone";
export const BREAKPOINTS: readonly Breakpoint[] = ["desktop", "phone"];
export const PHONE_MAX = 767;

export type ScopeLevel = "template" | "category" | "item";
export const SCOPE_ORDER: readonly ScopeLevel[] = ["template", "category", "item"];
export interface Scope { level: ScopeLevel; key: string }

export type NodeKind = "row" | "stack" | "section" | "text" | "media" | "action" | "block" | "run" | "hero";
export type Slots = Record<string, NodeKind>;

export const SPACE = ["none", "2xs", "xs", "s", "m", "l", "xl", "2xl", "3xl"] as const;
export type SpaceStep = (typeof SPACE)[number];
const SPACE_TOKEN: readonly [string, string][] = [["0", "0px"], ["1", "4px"], ["3", "8px"], ["5", "12px"], ["7", "16px"], ["10", "24px"], ["12", "32px"], ["14", "48px"], ["16", "80px"]];
export const TYPE_STEPS = [-1, 0, 1, 2, 3, 4, 5, 6] as const;
export type TypeStep = (typeof TYPE_STEPS)[number];
export const TYPE_SCALE: readonly [string, string, string][] = [
  ["m1", "13px", "1.5"], ["0", "16px", "1.5"], ["1", "18px", "1.45"], ["2", "20px", "1.4"], ["3", "24px", "1.3"],
  ["4", "clamp(24px,calc(20px + 1.2cqi),30px)", "1.25"], ["5", "clamp(28px,calc(22px + 1.8cqi),38px)", "1.18"], ["6", "clamp(32px,calc(24px + 2.6cqi),48px)", "1.1"],
];
export const ASPECTS = ["auto", "1:1", "4:5", "3:4", "3:2", "16:9", "21:9"] as const;
const ALIGN = ["start", "center", "end", "stretch"] as const;
const PLACES = ["text", "inset", "wide", "full"] as const;
const WRAP = ["none", "start", "end"] as const;
const SCRIM = ["auto", "soft", "strong"] as const;
const MOTION = ["none", "fade", "rise", "reveal", "parallax-lite"] as const;
const SPEED = ["fast", "normal", "slow"] as const;
const TRIGGER = ["enter", "load"] as const;

export interface Motion { preset: (typeof MOTION)[number]; speed: (typeof SPEED)[number]; delay: number; trigger: (typeof TRIGGER)[number] }
export type LayoutValue =
  | { prop: "split"; value: number | "stack" }
  | { prop: "gap"; value: SpaceStep }
  | { prop: "padBlock"; value: SpaceStep }
  | { prop: "type"; value: TypeStep }
  | { prop: "typePx"; value: number }
  | { prop: "aspect"; value: (typeof ASPECTS)[number] }
  | { prop: "order"; value: number }
  | { prop: "visible"; value: boolean }
  | { prop: "align"; value: (typeof ALIGN)[number] }
  | { prop: "place"; value: (typeof PLACES)[number] }
  | { prop: "columns"; value: number }
  | { prop: "dropCap"; value: number }
  | { prop: "wrap"; value: (typeof WRAP)[number] }
  | { prop: "scrim"; value: (typeof SCRIM)[number] }
  | { prop: "sticky"; value: boolean }
  | { prop: "motion"; value: Motion };
export type PropName = LayoutValue["prop"];

export interface LayoutRule { node: string; scope: Scope; bp: Breakpoint; set: LayoutValue; advanced?: boolean }
export type LayoutOp = { op: "set"; rule: LayoutRule } | { op: "unset"; key: string };
export interface Problem { code: string; node: string; detail: string }

type Inherit = "cascade" | "bp-local";
const ORDER_KINDS: readonly NodeKind[] = ["text", "media", "action", "block", "section", "stack"];
const KINDS: Record<PropName, readonly NodeKind[]> = {
  split: ["row"], gap: ["row", "stack", "section", "run"], padBlock: ["section", "hero"], type: ["text", "run", "hero", "action", "block"],
  typePx: ["text", "hero"], aspect: ["media", "hero"], order: ORDER_KINDS, visible: ORDER_KINDS, align: ["row", "stack", "text", "hero"],
  place: ["block", "media", "run", "hero", "row"], columns: ["run"], dropCap: ["run"], wrap: ["media"], scrim: ["hero"], sticky: ["media"],
  motion: ["text", "media", "action", "block", "section", "hero", "run"],
};
const BP_LOCAL: ReadonlySet<PropName> = new Set(["split", "order", "place", "columns", "wrap", "sticky"]);
export const inheritOf = (prop: PropName): Inherit => (BP_LOCAL.has(prop) ? "bp-local" : "cascade");
export const PROP_NAMES = Object.keys(KINDS) as PropName[];

const NODE_ID = /^[a-z][a-z0-9_.-]{0,47}$/;
const SCOPE_KEY = /^[A-Za-z0-9_-]{1,48}$/;
const isInt = (v: unknown, lo: number, hi: number): v is number => Number.isInteger(v) && (v as number) >= lo && (v as number) <= hi;
const inList = (list: readonly unknown[], v: unknown) => list.includes(v);
const onlyKeys = (o: object, keys: readonly string[]) => Object.keys(o).every((k) => keys.includes(k));

function validValue(prop: PropName, v: unknown, bp: Breakpoint, advanced: boolean): boolean {
  const desktop = bp === "desktop";
  switch (prop) {
    case "split": return v === "stack" || (desktop ? isInt(v, 3, 9) : isInt(v, 1, 3));
    case "gap": case "padBlock": return inList(SPACE, v);
    case "type": return isInt(v, -1, 6);
    case "typePx": return advanced && isInt(v, 12, 96);
    case "aspect": return inList(ASPECTS, v);
    case "order": return isInt(v, -1, 9);
    case "visible": return typeof v === "boolean";
    case "align": return inList(ALIGN, v);
    case "place": return inList(PLACES, v);
    case "columns": return isInt(v, 1, desktop ? 3 : 1);
    case "dropCap": return isInt(v, 0, 3) && v !== 1;
    case "wrap": return inList(WRAP, v) && (desktop || v === "none");
    case "scrim": return inList(SCRIM, v);
    case "sticky": return typeof v === "boolean" && (desktop || v === false);
    case "motion": {
      if (!v || typeof v !== "object") return false;
      const m = v as Record<string, unknown>;
      return Object.keys(m).length === 4 && onlyKeys(m, ["preset", "speed", "delay", "trigger"]) && inList(MOTION, m.preset) && inList(SPEED, m.speed) && isInt(m.delay, 0, 4) && inList(TRIGGER, m.trigger);
    }
  }
}

/** Same checks and codes as `model::parse_rule` on the server. */
export function validateRule(raw: unknown, slots: Slots): Problem | null {
  if (!raw || typeof raw !== "object") return { code: "shape", node: "?", detail: "rule is not an object" };
  const rule = raw as Partial<LayoutRule> & Record<string, unknown>;
  const at = typeof rule.node === "string" ? rule.node : "?";
  if (!onlyKeys(rule, ["node", "scope", "bp", "set", "advanced"])) return { code: "shape", node: at, detail: "rule has unknown fields" };
  if (!NODE_ID.test(at)) return { code: "node", node: at, detail: "node id is not a slot id" };
  const kind = Object.hasOwn(slots, at) ? slots[at] : undefined;
  if (!kind) return { code: "node", node: at, detail: "node is not in the template" };
  const scope = rule.scope as Scope | undefined;
  if (!scope || typeof scope !== "object" || !onlyKeys(scope, ["level", "key"]) || !SCOPE_ORDER.includes(scope.level) || typeof scope.key !== "string" || !SCOPE_KEY.test(scope.key)) return { code: "scope", node: at, detail: "scope is not allowed" };
  if (!BREAKPOINTS.includes(rule.bp as Breakpoint)) return { code: "bp", node: at, detail: "unknown breakpoint" };
  if (rule.advanced !== undefined && typeof rule.advanced !== "boolean") return { code: "shape", node: at, detail: "advanced is not a flag" };
  const set = rule.set as Record<string, unknown> | undefined;
  if (!set || typeof set !== "object" || !onlyKeys(set, ["prop", "value"])) return { code: "shape", node: at, detail: "set is not an object" };
  const prop = set.prop as PropName;
  if (typeof prop !== "string" || !Object.hasOwn(KINDS, prop)) return { code: "prop", node: at, detail: "property is not in the allowlist" };
  if (!KINDS[prop].includes(kind)) return { code: "kind", node: at, detail: `${prop} does not apply to ${kind}` };
  if (!validValue(prop, set.value, rule.bp as Breakpoint, rule.advanced === true)) return { code: "value", node: at, detail: `${prop} value is not a step` };
  return null;
}

export const ruleKey = (r: Pick<LayoutRule, "node" | "scope" | "bp"> & { set: { prop: string } }): string => `${r.node}|${r.set.prop}|${r.scope.level}:${r.scope.key}|${r.bp}`;
export const opKey = (op: LayoutOp): string => (op.op === "set" ? ruleKey(op.rule) : op.key);

function space(step: SpaceStep): string {
  const [token, px] = SPACE_TOKEN[SPACE.indexOf(step)] ?? ["0", "0px"];
  return token === "0" ? px : `var(--ua-space-${token},${px})`;
}

function placeCols(bp: Breakpoint, place: string): [string, string] {
  if (place === "full") return ["full-start", "full-end"];
  if (bp === "phone") return ["c1", "c5"];
  return place === "inset" ? ["c4", "c10"] : place === "wide" ? ["c2", "c12"] : ["c3", "c11"];
}

export function emit(set: LayoutValue, bp: Breakpoint): [string, string][] {
  const total = bp === "desktop" ? 12 : 4;
  switch (set.prop) {
    case "split": return set.value === "stack" ? [["--ua-l-a", String(total)], ["--ua-l-b", String(total)]] : [["--ua-l-a", String(set.value)], ["--ua-l-b", String(total - set.value)]];
    case "gap": return [["--ua-l-gap", space(set.value)]];
    case "padBlock": return [["--ua-l-pad", space(set.value)]];
    case "type": {
      const [token, size, lead] = TYPE_SCALE[set.value + 1] ?? ["0", "16px", "1.5"];
      return [["--ua-l-fs", `var(--ua-type-${token},${size})`], ["--ua-l-lh", `var(--ua-lead-${token},${lead})`]];
    }
    case "typePx": return [["--ua-l-fs", `${set.value}px`], ["--ua-l-lh", "1.2"]];
    case "aspect": return [["--ua-l-ratio", set.value === "auto" ? "auto" : set.value.replace(":", " / ")]];
    case "order": return [["--ua-l-order", String(set.value)]];
    case "visible": return [["--ua-l-display", set.value ? "initial" : "none"]];
    case "align": {
      // Journal hero: the text box and the scrim it needs move with the align (compile.rs).
      const [y, need] = set.value === "start" ? ["6%", "s"] : set.value === "center" ? ["30%", "c"] : ["54%", "e"];
      return [["--ua-l-align", set.value], ["--ua-l-y", y], ["--ua-l-need", `var(--uj-n${need})`]];
    }
    case "place": { const [s, e] = placeCols(bp, set.value); return [["--ua-l-col-s", s], ["--ua-l-col-e", e]]; }
    case "columns": return [["--ua-l-cols", String(set.value)]];
    case "dropCap": {
      const value = (n: number) => (n === 0 ? "normal" : String(n));
      return [["--ua-l-cap", value(set.value)], ["--ua-l-cap-p", value(Math.min(set.value, 2))], ["--ua-l-cap-w", set.value === 0 ? "inherit" : "800"], ["--ua-l-cap-gap", set.value === 0 ? "0px" : set.value <= 2 ? "10px" : "12px"]];
    }
    case "wrap": return [["--ua-l-float", set.value === "start" ? "inline-start" : set.value === "end" ? "inline-end" : "none"], ["--ua-l-fw", set.value === "none" ? "100%" : "42%"]];
    case "scrim": return [["--ua-l-scrim", set.value === "strong" ? "0.72" : set.value === "soft" ? "0.38" : "var(--ua-scrim-auto,0.55)"]];
    case "sticky": return [["--ua-l-pos", set.value ? "sticky" : "static"]];
    case "motion": return [
      ["--ua-m-name", set.value.preset === "none" ? "none" : `ua-${set.value.preset}`],
      ["--ua-m-dur", set.value.speed === "fast" ? "240ms" : set.value.speed === "slow" ? "900ms" : "480ms"],
      ["--ua-m-delay", `${set.value.delay * 80}ms`],
      ["--ua-m-timeline", set.value.trigger === "enter" ? "view()" : "auto"],
    ];
  }
}

export const LAYERS = "@layer ua-base, ua-template, ua-category, ua-item;\n";
const PROPERTIES = ["gap", "pad", "fs", "lh", "ratio", "order", "display", "align"].map((name) => `@property --ua-l-${name}{syntax:"*";inherits:false}\n`).join("");
const LAYER: Record<ScopeLevel, string> = { template: "ua-template", category: "ua-category", item: "ua-item" };

// Byte order of Rust `String` comparison (UTF-8 bytes); keys are ASCII, so code units match.
const byKey = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0);

/** Rules must be valid (from the server or `validateRule`). Same bytes as `compile::compile`. */
export function compile(rules: readonly LayoutRule[]): string {
  const seen = new Set<string>();
  const sorted = rules.map((rule) => [ruleKey(rule), rule] as const).sort((a, b) => byKey(a[0], b[0])).filter(([key]) => (seen.has(key) ? false : (seen.add(key), true)));
  let css = PROPERTIES + LAYERS;
  for (const level of SCOPE_ORDER) {
    const always: string[] = []; const desktopOnly: string[] = []; const phone: string[] = [];
    for (const [, rule] of sorted) {
      if (rule.scope.level !== level) continue;
      const decl = emit(rule.set, rule.bp).map(([name, value]) => `${name}:${value}`).join(";");
      const line = `[data-ua-${level}="${rule.scope.key}"] [data-ua-node="${rule.node}"]{${decl}}`;
      if (rule.bp === "phone") phone.push(line);
      else if (inheritOf(rule.set.prop) === "bp-local") desktopOnly.push(line);
      else always.push(line);
    }
    if (!always.length && !desktopOnly.length && !phone.length) continue;
    css += `@layer ${LAYER[level]}{\n`;
    if (always.length) css += always.join("\n") + "\n";
    if (desktopOnly.length) css += `@container ua-page (min-width:${PHONE_MAX + 1}px){\n${desktopOnly.join("\n")}\n}\n`;
    if (phone.length) css += `@container ua-page (max-width:${PHONE_MAX}px){\n${phone.join("\n")}\n}\n`;
    css += "}\n";
  }
  return css;
}

export interface Context { template: string; category?: string; item?: string }
export interface Resolved { value: LayoutValue["value"]; level: ScopeLevel; from: Breakpoint }

export function resolve(rules: readonly LayoutRule[], ctx: Context, node: string, prop: PropName, bp: Breakpoint): Resolved | null {
  const keyOf: Record<ScopeLevel, string | undefined> = { template: ctx.template, category: ctx.category, item: ctx.item };
  const bps: Breakpoint[] = bp === "phone" && inheritOf(prop) === "cascade" ? ["phone", "desktop"] : [bp];
  for (const level of [...SCOPE_ORDER].reverse()) {
    const key = keyOf[level];
    if (!key) continue;
    for (const at of bps) {
      let hit: LayoutRule | undefined;
      for (const r of rules) if (r.node === node && r.set.prop === prop && r.bp === at && r.scope.level === level && r.scope.key === key) hit = r;
      if (hit) return { value: hit.set.value, level, from: at };
    }
  }
  return null;
}

/** Upsert by identity: the working set never holds two rules with one identity. */
export function applyOps(rules: readonly LayoutRule[], ops: readonly LayoutOp[]): LayoutRule[] {
  const map = new Map(rules.map((r) => [ruleKey(r), r] as const));
  for (const op of ops) {
    if (op.op === "set") map.set(ruleKey(op.rule), op.rule);
    else map.delete(op.key);
  }
  return [...map.values()];
}
