// The store's own name as the brand: a small mark plus the name in the header, and a giant fitted
// wordmark on a dark band on the sign-in screens. The name comes from StoreConfig; the admin's
// product name is the fallback.
import { t } from "../i18n.ts";
import { store } from "../store.ts";
import { fitText, type FitOptions } from "./fit.ts";

const SVG = "http://www.w3.org/2000/svg";

export function storeLabel(): string {
  return store().name.trim() || t("brand.name");
}

function markIcon(): SVGSVGElement {
  const svg = document.createElementNS(SVG, "svg");
  svg.setAttribute("viewBox", "0 0 32 32");
  svg.setAttribute("aria-hidden", "true");
  svg.classList.add("brand-mark__icon");
  const parts: [string, string, string, string, string][] = [
    ["1", "1", "30", "30", "frame"],
    ["7", "7", "8", "8", "ink"],
    ["17", "7", "8", "8", "accent"],
    ["7", "17", "18", "8", "ink"],
  ];
  for (const [x, y, width, height, kind] of parts) {
    const rect = document.createElementNS(SVG, "rect");
    rect.setAttribute("x", x);
    rect.setAttribute("y", y);
    rect.setAttribute("width", width);
    rect.setAttribute("height", height);
    rect.setAttribute("class", `brand-mark__${kind}`);
    svg.append(rect);
  }
  return svg;
}

/** Header brand: a button when it leads somewhere, a plain block on the sign-in screens. */
export function brandMark(onOpen?: () => void): HTMLElement {
  const mark = document.createElement(onOpen ? "button" : "div");
  mark.className = "brand-mark";
  const name = document.createElement("span");
  name.className = "brand-mark__name";
  name.textContent = storeLabel();
  mark.append(markIcon(), name);
  if (onOpen && mark instanceof HTMLButtonElement) {
    mark.type = "button";
    mark.title = storeLabel();
    mark.addEventListener("click", onOpen);
  }
  return mark;
}

/** Dark band with the store name as large as it fits: one line, else two, never overflowing. */
export function wordmarkBand(): HTMLElement {
  const band = document.createElement("section");
  band.className = "auth-band ua-hero";
  band.setAttribute("aria-hidden", "true");
  const word = document.createElement("p");
  word.className = "ua-wordmark auth-band__word";
  word.setAttribute("data-ghost", "");
  word.dataset.word = storeLabel();
  band.append(word);
  keepFitted(word, band, (wide) => (wide
    ? { max: 220, min: 48, lines: 2, maxHeight: 400 }
    : { max: 120, min: 32, lines: 3, maxHeight: 300 }));
  return band;
}

/** Fits a giant wordmark now, after fonts load and on every width change of its host. */
export function keepFitted(word: HTMLElement, host: HTMLElement, pick: (wide: boolean) => FitOptions): void {
  const fit = () => {
    if (!word.isConnected || word.clientWidth === 0) return;
    const options = pick(window.innerWidth >= 768);
    const result = fitText(word, options);
    // The one-line size is an estimate from one measurement; step down until nothing is cut.
    let size = result.size;
    while (result.mode !== "clip" && size > options.min && word.scrollWidth > word.clientWidth + 1) {
      size -= 2;
      word.style.fontSize = `${size}px`;
    }
  };
  requestAnimationFrame(fit);
  void document.fonts?.ready.then(fit);
  document.fonts?.addEventListener?.("loadingdone", fit);
  if (typeof ResizeObserver === "function") {
    let width = 0;
    new ResizeObserver(() => {
      if (word.clientWidth === width) return;
      width = word.clientWidth;
      fit();
    }).observe(host);
  }
}
