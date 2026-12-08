import { t } from "./i18n.ts";
export interface Rgb {
  r: number;
  g: number;
  b: number;
}

export function parseHex(value: string): Rgb | null {
  const hex = value.trim().replace(/^#/, "");
  if (!/^[0-9a-fA-F]{6}$/.test(hex)) return null;
  return {
    r: Number.parseInt(hex.slice(0, 2), 16),
    g: Number.parseInt(hex.slice(2, 4), 16),
    b: Number.parseInt(hex.slice(4, 6), 16),
  };
}

function channel(value: number): number {
  const s = value / 255;
  return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
}

function luminance(color: Rgb): number {
  return 0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b);
}

export function contrastRatio(fg: Rgb, bg: Rgb): number {
  const lighter = Math.max(luminance(fg), luminance(bg));
  const darker = Math.min(luminance(fg), luminance(bg));
  return (lighter + 0.05) / (darker + 0.05);
}

export function isBrass(color: Rgb): boolean {
  return color.r === 0xc8 && color.g === 0x9b && color.b === 0x3c;
}

export function checkTextOnWhite(value: string): { ok: true; ratio: number } | { ok: false; detail: string } {
  const color = parseHex(value);
  if (!color) return { ok: false, detail: t("ed.text-needs-a-rrggbb-colour") };
  if (isBrass(color)) return { ok: false, detail: t("ed.accent-c89b3c-cannot-be-used-as-text-on-") };
  const white = { r: 255, g: 255, b: 255 };
  const ratio = contrastRatio(color, white);
  if (ratio < 4.5) {
    const tenths = Math.round(ratio * 10);
    return { ok: false, detail: t("ed.contrast-1-needs-at-least-4-5-1", { n: Math.floor(tenths / 10), n2: tenths % 10 }) };
  }
  return { ok: true, ratio };
}
