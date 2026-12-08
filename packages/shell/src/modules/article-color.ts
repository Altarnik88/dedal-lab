import { formatDecimal, t } from "../i18n.ts";
export const TEXT_STYLES = [
  { id: "title", name: t("ed.article-title") },
  { id: "section", name: t("ed.section") },
  { id: "body", name: t("ed.paragraph") },
  { id: "small", name: t("ed.small") },
  { id: "label", name: t("ed.label") },
  { id: "digits", name: t("ed.figures") },
] as const;

export const TONES = [
  { id: "ink", name: t("ed.graphite"), fg: "--ua-ink" },
  { id: "muted", name: t("ed.muted"), fg: "--ua-muted" },
  { id: "brass", name: t("ed.accent-highlight"), fg: "--ua-ink", bg: "--ua-accent" },
  { id: "night", name: t("ed.dark-block"), fg: "--ua-white", bg: "--ua-hero" },
  { id: "plate", name: t("ed.plate"), fg: "--ua-ink", bg: "--ua-plate" },
] as const;

const FALLBACK: Record<string, string> = {
  "--ua-ink": "#141413",
  "--ua-ink-body": "#1F1F1F",
  "--ua-muted": "#666666",
  "--ua-white": "#FFFFFF",
  "--ua-accent": "#C89B3C",
  "--ua-hero": "#0B0D10",
  "--ua-plate": "#EFEFEF",
};

export function tokenHex(name: string): string {
  if (typeof document === "undefined") return FALLBACK[name] ?? "#141413";
  const probe = document.createElement("i");
  probe.style.color = `var(${name})`;
  document.body.append(probe);
  const color = getComputedStyle(probe).color;
  probe.remove();
  const parts = color.match(/\d+/g)?.map(Number) ?? [];
  if (parts.length < 3) return FALLBACK[name] ?? "#141413";
  return `#${parts.slice(0, 3).map((part) => part.toString(16).padStart(2, "0")).join("")}`.toUpperCase();
}

function channel(value: number): number {
  const c = value / 255;
  return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}

function luminance(hex: string): number {
  const raw = hex.replace("#", "");
  const rgb = [0, 2, 4].map((index) => Number.parseInt(raw.slice(index, index + 2), 16));
  return 0.2126 * channel(rgb[0] ?? 0) + 0.7152 * channel(rgb[1] ?? 0) + 0.0722 * channel(rgb[2] ?? 0);
}

export function contrast(foreground: string, background: string): number {
  const left = luminance(foreground);
  const right = luminance(background);
  return (Math.max(left, right) + 0.05) / (Math.min(left, right) + 0.05);
}

export function contrastVerdict(ratio: number): { state: "ok" | "dirty" | "bad"; text: string } {
  if (ratio >= 4.5) return { state: "ok", text: t("ed.reads-well") };
  if (ratio >= 3) return { state: "dirty", text: t("ed.large-text-only") };
  return { state: "bad", text: t("ed.hard-to-read-you-can-apply-it-but-think-") };
}

export function formatRatio(ratio: number): string {
  return `${formatDecimal(Math.round(ratio * 10) / 10, 1)} : 1`;
}

export function validHex(value: string): boolean {
  return /^#?[0-9a-fA-F]{6}$/.test(value.trim());
}

export function normHex(value: string): string {
  return `#${value.trim().replace("#", "")}`.toUpperCase();
}

export function parseVideo(text: string): { provider: "youtube" | "vk" | "rutube"; id: string; name: string } | null {
  const source = text.trim();
  let match = source.match(/(?:youtube\.com\/(?:watch\?v=|shorts\/|embed\/)|youtu\.be\/)([A-Za-z0-9_-]{11})/);
  if (match?.[1]) return { provider: "youtube", id: match[1], name: "YouTube" };
  match = source.match(/rutube\.ru\/(?:video|play\/embed)\/([0-9a-f]{32})/i);
  if (match?.[1]) return { provider: "rutube", id: match[1].toLowerCase(), name: "Rutube" };
  match = source.match(/vk(?:video)?\.(?:com|ru)\/(?:video|clip)(-?\d+)_(\d+)/);
  if (match?.[1] && match[2]) return { provider: "vk", id: `${match[1]}_${match[2]}`, name: "VK" };
  return null;
}

export function rejectedVideo(text: string): boolean {
  const source = text.trim();
  return /^https?:\/\//.test(source) && /(vimeo|dzen|youtu|rutube|vk\.com|vkvideo)/i.test(source) && !parseVideo(source);
}
