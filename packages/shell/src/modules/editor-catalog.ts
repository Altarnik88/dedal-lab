import { t } from "../i18n.ts";
import type { EditorProps } from "../api.ts";

export type AnimKind = "rise" | "fade" | "pop" | "slide" | "pulse" | "shake" | "curtain" | "lift" | "line" | "none";

export interface AnimItem {
  id: string;
  name: string;
  group: "appear" | "hover" | "accent" | "calm" | "bright";
  kind: AnimKind;
  used: boolean;
  motion: EditorProps["motion"] | null;
  dir?: EditorProps["curtain_dir"];
}

export interface FontWeight {
  label: string;
  value: number;
  stack: string;
}

export interface FontItem {
  id: string;
  name: string;
  stack: string;
  checkName: string;
  group: "sans" | "mono" | "serif";
  cyrillic: boolean;
  used: boolean;
  face: EditorProps["font"] | null;
  weights: FontWeight[];
}

const anim = (
  id: string,
  name: string,
  group: AnimItem["group"],
  kind: AnimKind,
  used = false,
  motion: EditorProps["motion"] | null = null,
  dir?: EditorProps["curtain_dir"],
): AnimItem => ({ id, name, group, kind, used, motion, dir });

export const ANIMATIONS: AnimItem[] = [
  anim("rise", t("ed.rise-from-below"), "appear", "rise"),
  anim("fade", t("ed.fade-in"), "appear", "fade"),
  anim("pop-in", t("ed.pop"), "appear", "pop"),
  anim("slide", t("ed.slide-from-left"), "appear", "slide"),
  anim("settle", t("ed.settle"), "appear", "fade"),
  anim("grow", t("ed.grow"), "appear", "pop"),
  anim("soft-in", t("ed.soft-entrance"), "appear", "fade"),
  anim("drop", t("ed.appear-from-above"), "appear", "rise"),
  anim("arrive", t("ed.slide-into-place"), "appear", "slide"),
  anim("quiet-in", t("ed.quiet-entrance"), "appear", "fade"),
  anim("curtain", t("ed.curtain"), "hover", "curtain", true, "curtain", "right"),
  anim("lift", t("ed.rise"), "hover", "lift", true, "lift"),
  anim("fill-left", t("ed.fill-from-left"), "hover", "curtain", false, "curtain", "left"),
  anim("fill-down", t("ed.fill-from-top"), "hover", "curtain", false, "curtain", "down"),
  anim("fill-up", t("ed.fill-from-bottom"), "hover", "curtain", false, "curtain", "up"),
  anim("nudge", t("ed.slide-on-hover"), "hover", "slide"),
  anim("soft-lift", t("ed.soft-lift"), "hover", "lift"),
  anim("wave", t("ed.wave"), "hover", "slide"),
  anim("hover-fade", t("ed.fade-in-on-hover"), "hover", "fade"),
  anim("hover-pop", t("ed.pop-on-hover"), "hover", "pop"),
  anim("line", t("ed.line"), "accent", "line", true, "line"),
  anim("pulse", t("ed.pulse"), "accent", "pulse"),
  anim("shake", t("ed.swing"), "accent", "shake"),
  anim("bounce", t("ed.jump"), "accent", "pop"),
  anim("flash", t("ed.flash"), "accent", "pulse"),
  anim("double", t("ed.double-pop"), "accent", "pop"),
  anim("pendulum", t("ed.pendulum"), "accent", "shake"),
  anim("tick", t("ed.scale-accent"), "accent", "pulse"),
  anim("none", t("ed.no-motion"), "calm", "none", true, "none"),
  anim("slow-fade", t("ed.slow-fade-in"), "calm", "fade"),
  anim("barely", t("ed.barely-visible"), "calm", "fade"),
  anim("calm-slide", t("ed.calm-slide"), "calm", "slide"),
  anim("pause", t("ed.pause"), "calm", "none"),
  anim("even", t("ed.even"), "calm", "fade"),
  anim("still-rise", t("ed.calm-rise"), "calm", "rise"),
  anim("fast-curtain", t("ed.fast-curtain"), "bright", "curtain", false, "curtain", "right"),
  anim("bright-pop", t("ed.bold-pop"), "bright", "pop"),
  anim("sharp-slide", t("ed.sharp-slide"), "bright", "slide"),
  anim("bright-pulse", t("ed.bold-pulse"), "bright", "pulse"),
  anim("jump", t("ed.jump-up"), "bright", "rise"),
  anim("contrast", t("ed.contrasting-entrance"), "bright", "pop"),
  anim("bright-shake", t("ed.bold-swing"), "bright", "shake"),
];

export const ANIMATION_GROUPS = ["appear", "hover", "accent", "calm", "bright"];

interface RawFace {
  name: string;
  stack: string;
  group: FontItem["group"];
  cyrillic: boolean;
  used?: boolean;
  face?: EditorProps["font"] | null;
}

const WEIGHT_SUFFIXES: { suffix: string; value: number; label: string }[] = [
  { suffix: " ExtraLight", value: 200, label: "200" },
  { suffix: " Light", value: 300, label: "300" },
  { suffix: " Medium", value: 500, label: "500" },
  { suffix: " SemiBold", value: 600, label: "600" },
  { suffix: " DemiBold", value: 600, label: "600" },
  { suffix: " Bold", value: 700, label: "700" },
];

function splitFace(name: string): { family: string; value: number; label: string } {
  for (const item of WEIGHT_SUFFIXES) {
    if (name.endsWith(item.suffix)) return { family: name.slice(0, -item.suffix.length), value: item.value, label: item.label };
  }
  return { family: name, value: 400, label: "400" };
}

function fontId(name: string): string {
  return name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");
}

function buildFonts(raw: RawFace[]): FontItem[] {
  const order: string[] = [];
  const map = new Map<string, FontItem>();
  for (const entry of raw) {
    const split = splitFace(entry.name);
    const key = `${entry.group}:${split.family}`;
    let item = map.get(key);
    if (!item) {
      item = {
        id: fontId(split.family),
        name: split.family,
        stack: entry.stack,
        checkName: split.family,
        group: entry.group,
        cyrillic: entry.cyrillic,
        used: Boolean(entry.used),
        face: entry.face ?? null,
        weights: [],
      };
      map.set(key, item);
      order.push(key);
    }
    if (entry.used) item.used = true;
    if (entry.face) item.face = entry.face;
    if (!entry.cyrillic) item.cyrillic = false;
    if (split.value === 400) item.stack = entry.stack;
    if (!item.weights.some((weight) => weight.value === split.value)) {
      item.weights.push({ label: split.label, value: split.value, stack: entry.stack });
    }
  }
  for (const item of map.values()) item.weights.sort((a, b) => a.value - b.value);
  return order.map((key) => map.get(key)!);
}

const RAW_FACES: RawFace[] = [
  { name: "Manrope", stack: "var(--ua-font-sans)", group: "sans", cyrillic: true, used: true, face: "Manrope" },
  { name: "Inter", stack: "Inter, sans-serif", group: "sans", cyrillic: true },
  { name: "Inter Medium", stack: "Inter Medium, Inter, sans-serif", group: "sans", cyrillic: true },
  { name: "Inter SemiBold", stack: "Inter SemiBold, Inter, sans-serif", group: "sans", cyrillic: true },
  { name: "Noto Sans", stack: "Noto Sans, sans-serif", group: "sans", cyrillic: true },
  { name: "Noto Sans Display", stack: "Noto Sans Display, sans-serif", group: "sans", cyrillic: true },
  { name: "Liberation Sans", stack: "Liberation Sans, sans-serif", group: "sans", cyrillic: true },
  { name: "Arimo", stack: "Arimo, sans-serif", group: "sans", cyrillic: true },
  { name: "Source Sans 3", stack: "Source Sans 3, sans-serif", group: "sans", cyrillic: true },
  { name: "Cantarell", stack: "Cantarell, sans-serif", group: "sans", cyrillic: true },
  { name: "Cantarell Light", stack: "Cantarell Light, Cantarell, sans-serif", group: "sans", cyrillic: true },
  { name: "DejaVu Sans", stack: "DejaVu Sans, sans-serif", group: "sans", cyrillic: true },
  { name: "Unbounded", stack: "var(--ua-font-counter)", group: "sans", cyrillic: true, used: true, face: "Unbounded" },
  { name: "Noto Serif", stack: "Noto Serif, serif", group: "serif", cyrillic: true },
  { name: "Noto Serif Display", stack: "Noto Serif Display, serif", group: "serif", cyrillic: true },
  { name: "Liberation Serif", stack: "Liberation Serif, serif", group: "serif", cyrillic: true },
  { name: "Tinos", stack: "Tinos, serif", group: "serif", cyrillic: true },
  { name: "DejaVu Serif", stack: "DejaVu Serif, serif", group: "serif", cyrillic: true },
  { name: "IBM Plex Mono", stack: "var(--ua-font-mono)", group: "mono", cyrillic: true, used: true, face: "IBM Plex Mono" },
  { name: "JetBrains Mono", stack: "JetBrains Mono, monospace", group: "mono", cyrillic: true },
  { name: "JetBrains Mono Medium", stack: "JetBrains Mono Medium, monospace", group: "mono", cyrillic: true },
  { name: "JetBrains Mono Light", stack: "JetBrains Mono Light, monospace", group: "mono", cyrillic: true },
  { name: "Cascadia Mono", stack: "Cascadia Mono, monospace", group: "mono", cyrillic: true },
  { name: "Cascadia Code", stack: "Cascadia Code, monospace", group: "mono", cyrillic: true },
  { name: "Noto Sans Mono", stack: "Noto Sans Mono, monospace", group: "mono", cyrillic: true },
  { name: "Noto Mono", stack: "Noto Mono, monospace", group: "mono", cyrillic: true },
  { name: "Liberation Mono", stack: "Liberation Mono, monospace", group: "mono", cyrillic: true },
  { name: "DejaVu Sans Mono", stack: "DejaVu Sans Mono, monospace", group: "mono", cyrillic: true },
  { name: "Cousine", stack: "Cousine, monospace", group: "mono", cyrillic: true },
  { name: "Cascadia Mono PL", stack: "Cascadia Mono PL, monospace", group: "mono", cyrillic: true },
  { name: "Noto Sans Arabic", stack: "Noto Sans Arabic, sans-serif", group: "sans", cyrillic: false },
  { name: "Noto Kufi Arabic", stack: "Noto Kufi Arabic, sans-serif", group: "sans", cyrillic: false },
  { name: "Noto Color Emoji", stack: "Noto Color Emoji, sans-serif", group: "sans", cyrillic: false },
];

export const FONTS: FontItem[] = buildFonts(RAW_FACES);

export const FONT_GROUPS = ["sans", "mono", "serif", "cyrillic"];

const glyphCache = new Map<string, boolean>();

export function coversCyrillic(family: string, declared = true): boolean {
  const key = family.trim();
  const cached = glyphCache.get(key);
  if (cached !== undefined) return cached;
  if (typeof document === "undefined" || !document.body) return declared;
  const quoted = `"${key.replaceAll('"', "")}"`;
  const spec = `48px ${quoted}`;
  let ready = true;
  if (document.fonts?.check) {
    ready = document.fonts.check(spec, "\u0416\u044f");
    if (!ready) void document.fonts.load(spec, "\u0416\u044f").catch(() => undefined);
  }
  if (!ready) return declared;
  const text = "\u0410\u0411\u0412\u0413\u0414\u0415\u0416\u0417\u0418\u0419\u041a\u041b\u041c\u041d\u041e\u041f\u0420\u0421\u0422\u0423\u0424\u0425\u0426\u0427\u0428\u0429\u042a\u042b\u042c\u042d\u042e\u042f\u0430\u0431\u0432\u0433\u0434\u0435\u0451\u0436\u0437\u0438\u0439\u043a\u043b\u043c\u043d\u043e\u043f\u0440\u0441\u0442\u0443\u0444\u0445\u0446\u0447\u0448\u0449\u044a\u044b\u044c\u044d\u044e\u044f";
  const width = (stack: string) => {
    const span = document.createElement("span");
    span.textContent = text;
    span.style.position = "absolute";
    span.style.left = "-9999px";
    span.style.top = "0";
    span.style.fontSize = "48px";
    span.style.lineHeight = "1";
    span.style.whiteSpace = "nowrap";
    span.style.setProperty("font-" + "family", stack);
    document.body.append(span);
    const value = span.getBoundingClientRect().width;
    span.remove();
    return value;
  };
  const mono = width("monospace");
  if (mono < 1) return declared;
  const own = width(`${quoted}, monospace`);
  const ok = Math.abs(own - mono) > 1;
  glyphCache.set(key, ok);
  return ok;
}

export function listedFonts(): FontItem[] {
  return FONTS.filter((item) => item.cyrillic && coversCyrillic(item.checkName, item.cyrillic));
}

const FRAMES = [
  "@keyframes ed-rise{from{transform:translateY(8px);opacity:.35}to{transform:none;opacity:1}}",
  "@keyframes ed-fade{from{opacity:.2}to{opacity:1}}",
  "@keyframes ed-pop{from{transform:scale(.86)}to{transform:scale(1)}}",
  "@keyframes ed-slide{from{transform:translateX(-10px);opacity:.4}to{transform:none;opacity:1}}",
  "@keyframes ed-pulse{from{transform:scale(1)}to{transform:scale(1.06)}}",
  "@keyframes ed-shake{from{transform:translateX(-3px)}to{transform:translateX(3px)}}",
  "@keyframes ed-curtain{from{background-size:0% 100%}to{background-size:100% 100%}}",
  "@keyframes ed-lift{from{transform:translateY(4px)}to{transform:translateY(-4px)}}",
  "@keyframes ed-line{from{background-size:0% 2px}to{background-size:100% 2px}}",
].join("");

export function motionStill(): boolean {
  return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

export function animationCss(item: AnimItem, ms: number, target: string): string {
  if (motionStill() || item.kind === "none") return `${FRAMES}${target}{animation:none}`;
  const name = item.kind === "curtain" ? "ed-curtain" : item.kind === "lift" ? "ed-lift" : item.kind === "line" ? "ed-line" : `ed-${item.kind}`;
  return `${FRAMES}${target}{animation:${name} ${ms}ms ease-in-out infinite alternate}`;
}
