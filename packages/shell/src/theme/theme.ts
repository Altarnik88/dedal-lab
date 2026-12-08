// Theme preference (system, light, dark) and the colours derived from the single accent.
import { contrastRatio, parseHex, type Rgb } from "../contrast.ts";

export type ThemePref = "system" | "light" | "dark";
export type ThemeMode = "light" | "dark";

export const THEME_KEY = "ua-theme";
export const INK = "#141413";
export const WHITE = "#FFFFFF";
export const HERO = "#0B0D10";

// Shapes that carry meaning by colour alone (switch knob, checkbox, current rail station)
// need 3:1 against their surface; filled buttons and badges carry a text label, so the rim
// only has to keep the shape visible (1.5:1).
const RING_MIN_SHAPE = 3;
const RIM_MIN = 1.5;

export interface AccentColours {
  accent: string;
  onAccent: string;
  ringLight: string;
  ringDark: string;
  rimLight: string;
  rimDark: string;
}

function rgb(hex: string): Rgb {
  const value = parseHex(hex);
  if (!value) throw new Error(`bad colour ${hex}`);
  return value;
}

function strongerOn(surface: Rgb): string {
  return contrastRatio(surface, rgb(INK)) >= contrastRatio(surface, rgb(WHITE)) ? INK : WHITE;
}

export function accentColours(accentHex: string): AccentColours | null {
  const accent = parseHex(accentHex);
  if (!accent) return null;
  const hex = `#${accentHex.trim().replace(/^#/, "").toUpperCase()}`;
  const light = rgb(WHITE);
  const dark = rgb(HERO);
  const keep = (surface: Rgb, min: number) => (contrastRatio(accent, surface) >= min ? hex : strongerOn(surface));
  return {
    accent: hex,
    onAccent: strongerOn(accent),
    ringLight: keep(light, RING_MIN_SHAPE),
    ringDark: keep(dark, RING_MIN_SHAPE),
    rimLight: keep(light, RIM_MIN),
    rimDark: keep(dark, RIM_MIN),
  };
}

export function applyAccent(root: HTMLElement = document.documentElement, value?: string): AccentColours | null {
  const source = value ?? getComputedStyle(root).getPropertyValue("--ua-accent");
  const colours = accentColours(source);
  if (!colours) return null;
  if (value) root.style.setProperty("--ua-accent", colours.accent);
  root.style.setProperty("--ua-on-accent", colours.onAccent);
  root.style.setProperty("--ua-accent-ring-light", colours.ringLight);
  root.style.setProperty("--ua-accent-ring-dark", colours.ringDark);
  root.style.setProperty("--ua-accent-rim-light", colours.rimLight);
  root.style.setProperty("--ua-accent-rim-dark", colours.rimDark);
  return colours;
}

export function nextPref(pref: ThemePref): ThemePref {
  return pref === "system" ? "light" : pref === "light" ? "dark" : "system";
}

export function readPref(storage: Pick<Storage, "getItem"> | null = safeStorage()): ThemePref {
  const value = storage?.getItem(THEME_KEY);
  return value === "light" || value === "dark" ? value : "system";
}

export function resolveMode(pref: ThemePref, prefersDark: boolean): ThemeMode {
  return pref === "system" ? (prefersDark ? "dark" : "light") : pref;
}

function safeStorage(): Storage | null {
  try {
    return globalThis.localStorage ?? null;
  } catch {
    return null;
  }
}

function darkQuery(): MediaQueryList | null {
  return typeof matchMedia === "function" ? matchMedia("(prefers-color-scheme: dark)") : null;
}

export function applyTheme(pref: ThemePref = readPref(), root: HTMLElement = document.documentElement): ThemeMode {
  const mode = resolveMode(pref, darkQuery()?.matches ?? false);
  root.dataset.theme = mode;
  root.dataset.themePref = pref;
  return mode;
}

export function setPref(pref: ThemePref): ThemeMode {
  const storage = safeStorage();
  if (pref === "system") storage?.removeItem(THEME_KEY);
  else storage?.setItem(THEME_KEY, pref);
  return applyTheme(pref);
}

export function initTheme(accent?: string): void {
  applyAccent(document.documentElement, accent);
  applyTheme();
  darkQuery()?.addEventListener("change", () => {
    if (readPref() === "system") applyTheme("system");
  });
}

const ICONS: Record<ThemePref, string> = {
  system: '<circle cx="10" cy="10" r="6.5" fill="none" stroke="currentColor" stroke-width="1.5"/><path d="M10 3.5a6.5 6.5 0 0 1 0 13z" fill="currentColor"/>',
  light: '<circle cx="10" cy="10" r="3.5" fill="none" stroke="currentColor" stroke-width="1.5"/><path d="M10 1.5v2.5M10 16v2.5M1.5 10H4M16 10h2.5M4 4l1.8 1.8M14.2 14.2L16 16M4 16l1.8-1.8M14.2 5.8L16 4" stroke="currentColor" stroke-width="1.5"/>',
  dark: '<path d="M14.5 13.2A6.5 6.5 0 0 1 7 3.6a6.5 6.5 0 1 0 7.5 9.6z" fill="none" stroke="currentColor" stroke-width="1.5"/>',
};

export function themeToggle(label: (pref: ThemePref) => string): HTMLButtonElement {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "ua-theme-toggle";
  const paint = (pref: ThemePref) => {
    button.innerHTML = `<svg viewBox="0 0 20 20" width="20" height="20" aria-hidden="true">${ICONS[pref]}</svg>`;
    button.setAttribute("aria-label", label(pref));
    button.title = label(pref);
  };
  paint(readPref());
  button.addEventListener("click", () => {
    const pref = nextPref(readPref());
    setPref(pref);
    paint(pref);
  });
  return button;
}
