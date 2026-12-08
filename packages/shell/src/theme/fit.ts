// Fits a store name into a wordmark box: one line while it stays big enough, else up to N lines,
// else the smallest size with breaks anywhere and an ellipsis (`.ua-wordmark.is-clipped`). Never overflows.

export const SOFT_HYPHEN = "\u00AD";
const LONG_WORD = /\S{13,}/g;

/** Long unbroken words get a soft hyphen every `step` letters, so a break shows a hyphen, not a cut. */
export function softHyphenate(text: string, step = 6): string {
  return text.replace(LONG_WORD, (word) => (word.match(new RegExp(`.{1,${step}}`, "gu")) ?? [word]).join(SOFT_HYPHEN));
}

/** Largest integer size in [min, max] for which `fits` holds, or 0 when even `min` does not fit. */
export function largestFitting(min: number, max: number, fits: (size: number) => boolean): number {
  if (fits(max)) return max;
  if (!fits(min)) return 0;
  let lo = min;
  let hi = max;
  while (hi - lo > 1) {
    const mid = Math.floor((lo + hi) / 2);
    if (fits(mid)) lo = mid;
    else hi = mid;
  }
  return lo;
}

export type FitResult = { mode: "one-line" | "lines" | "clip"; size: number };

/** One line wins when it is at least `min` and not smaller than the multi-line size. */
export function choose(oneLine: number, multiLine: number, min: number): FitResult {
  if (oneLine >= min && oneLine >= multiLine) return { mode: "one-line", size: oneLine };
  if (multiLine > 0) return { mode: "lines", size: multiLine };
  return { mode: "clip", size: min };
}

export interface FitOptions {
  max: number;
  min: number;
  lines?: number;
  maxHeight?: number;
}

/**
 * A ghost wordmark (`data-ghost`) keeps its text in `data-word` and draws it with `::before`, so it is
 * decoration only: no text node for assistive tech or for contrast checkers. Others keep it as text.
 */
export function fitText(el: HTMLElement, { max, min, lines = 2, maxHeight = Infinity }: FitOptions): FitResult {
  const ghost = el.hasAttribute("data-ghost");
  const raw = el.dataset.raw ?? (el.dataset.raw = ((ghost ? el.dataset.word : el.textContent) ?? "").trim());
  const fitted = softHyphenate(raw);
  if (ghost) el.dataset.word = fitted;
  else el.textContent = fitted;
  el.classList.remove("is-clipped");
  const width = el.clientWidth;
  const ratio = parseFloat(getComputedStyle(el).lineHeight) / parseFloat(getComputedStyle(el).fontSize) || 0.9;
  el.style.whiteSpace = "nowrap";
  el.style.fontSize = `${max}px`;
  let oneLine = Math.min(max, Math.floor(((max * width) / Math.max(el.scrollWidth, 1)) * 0.985));
  if (oneLine * ratio > maxHeight) oneLine = Math.floor(maxHeight / ratio);
  el.style.whiteSpace = "normal";
  const fits = (size: number) => {
    el.style.fontSize = `${size}px`;
    return el.scrollWidth <= width + 1 && el.scrollHeight <= Math.min(maxHeight, size * ratio * lines + 2);
  };
  const breakable = /[\s\u00AD]/.test(fitted) && lines > 1;
  const result = choose(oneLine, breakable ? largestFitting(min, max, fits) : 0, min);
  el.style.whiteSpace = result.mode === "one-line" ? "nowrap" : "normal";
  el.style.fontSize = `${result.size}px`;
  if (result.mode === "clip") {
    el.classList.add("is-clipped");
    el.style.setProperty("--ua-wordmark-lines", String(lines));
  }
  return result;
}
