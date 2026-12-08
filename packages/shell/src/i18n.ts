// Minimal i18n: flat string dictionaries per locale, English by default.
// The locale comes from localStorage `ua-locale` ("en" | "ru"). Missing keys
// fall back to English, then to the key itself, so a gap is visible but harmless.
import { en } from "./locales/en.ts";
import { ru } from "./locales/ru.ts";

export type Locale = "en" | "ru";
export type MessageKey = keyof typeof en;

const DICTIONARIES: Record<Locale, Partial<Record<MessageKey, string>>> = { en, ru };
export const LOCALES: readonly Locale[] = ["en", "ru"];
const STORAGE_KEY = "ua-locale";

function detect(): Locale {
  try {
    const stored = globalThis.localStorage?.getItem(STORAGE_KEY);
    if (stored === "ru" || stored === "en") return stored;
  } catch {
    /* storage blocked: keep the default */
  }
  return "en";
}

let current: Locale = detect();

export function locale(): Locale {
  return current;
}

/** A number with fixed decimals in the interface language: 3.2 in English, 3,2 in Russian (R4-m-5). */
export function formatDecimal(value: number, digits = 1): string {
  return new Intl.NumberFormat(current === "ru" ? "ru-RU" : "en-US", { minimumFractionDigits: digits, maximumFractionDigits: digits, useGrouping: false }).format(value);
}

export function setLocale(next: Locale): void {
  current = next;
  try {
    globalThis.localStorage?.setItem(STORAGE_KEY, next);
  } catch {
    /* storage blocked: the choice lasts for this page only */
  }
  if (typeof document !== "undefined") document.documentElement.lang = next;
}

export function t(key: MessageKey, vars?: Record<string, string | number>): string {
  const raw = DICTIONARIES[current][key] ?? en[key] ?? key;
  if (!vars) return raw;
  return raw.replace(/\{(\w+)\}/g, (all, name: string) => (name in vars ? String(vars[name]) : all));
}

type PluralBase = MessageKey extends infer K ? (K extends `${infer B}.one` ? B : never) : never;

/** Picks the .one, .few or .many form of a counted phrase by the plural rules of the interface language. */
export function tn(base: PluralBase, n: number, vars?: Record<string, string | number>): string {
  const rule = new Intl.PluralRules(numberLocale()).select(n);
  const form = rule === "one" ? "one" : rule === "few" ? "few" : "many";
  return t(`${base}.${form}` as MessageKey, { n, ...vars });
}

/** Number formatting locale for prices and counts. */
export function numberLocale(): string {
  return current === "ru" ? "ru-RU" : "en-US";
}
