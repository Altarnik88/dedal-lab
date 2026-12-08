// Typographic product poster from the storefront language (spec 3, proto `poster`): SKU and category on
// top, one huge product word broken into short lines, the product drawing, name and specs underneath.
import { siteAsset } from "../modules/site-assets.ts";

export interface PosterProduct {
  sku: string;
  name: string;
  category: string;
  /** Poster colour from the adapter (`bg_hex`); a neutral plate when missing. */
  bg?: string;
  photo?: string;
  sub?: string;
}

const HEX = /^#[0-9A-Fa-f]{6}$/;

/** The one word a poster shows: the last plain word of the name, without the brand and sizes. */
export function posterWord(name: string, brand = ""): string {
  const words = name.trim().split(/\s+/).filter(Boolean);
  const lead = brand.trim().split(/\s+/)[0]?.toLowerCase() ?? "";
  const body = lead && words[0]?.toLowerCase() === lead && words.length > 1 ? words.slice(1) : words;
  const plain = body.filter((word) => /^\p{L}[\p{L}'-]*$/u.test(word) && word.length >= 3);
  const pick = plain.at(-1) ?? body.at(-1) ?? name;
  return pick.toUpperCase();
}

/** Splits a word into lines of at most five letters (two parts up to 8 letters, three above). */
export function splitWord(word: string): string[] {
  const out: string[] = [];
  for (const part of word.split(" ").filter(Boolean)) {
    if (part.length <= 5) {
      out.push(part);
      continue;
    }
    const size = Math.ceil(part.length / (part.length > 8 ? 3 : 2));
    for (let i = 0; i < part.length; i += size) out.push(part.slice(i, i + size));
  }
  return out;
}

/** Font size of the poster word in container-query units: the longest line fills the width. */
export function posterFontSize(lines: readonly string[]): number {
  const longest = Math.max(2.4, ...lines.map((line) => line.length));
  return Math.min(46, Math.floor(118 / longest));
}

export function posterColour(bg: string | undefined): string {
  return bg && HEX.test(bg) ? bg : "";
}

export function posterEl(product: PosterProduct, brand = ""): HTMLElement {
  const poster = document.createElement("div");
  poster.className = "ua-poster";
  const colour = posterColour(product.bg);
  if (colour) poster.style.setProperty("--poster", colour);
  const top = document.createElement("div");
  top.className = "ua-poster__top";
  top.setAttribute("aria-hidden", "true");
  const sku = document.createElement("span");
  // The printed words are drawn with CSS (attr()), not DOM text: they repeat the product name for the eye,
  // so a card's accessible name only has to carry the real content (WCAG 2.5.3, R9 minor 1).
  sku.dataset.t = `SKU ${product.sku}`;
  const category = document.createElement("span");
  category.dataset.t = product.category;
  top.append(sku, category);
  poster.append(top);
  const src = siteAsset(product.photo);
  if (src) {
    const img = document.createElement("img");
    img.className = "ua-poster__img";
    img.src = src;
    img.alt = "";
    img.width = 480;
    img.height = 480;
    img.loading = "lazy";
    img.addEventListener("error", () => img.remove());
    poster.append(img);
  }
  const lines = splitWord(posterWord(product.name, brand));
  const word = document.createElement("div");
  word.className = "ua-poster__word";
  word.setAttribute("aria-hidden", "true");
  word.style.setProperty("--fs", `${posterFontSize(lines)}cqi`);
  word.dataset.w = lines.join("\n");
  poster.append(word);
  return poster;
}
