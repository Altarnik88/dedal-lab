// Store identity (organisation name, currency, accent colour) from the BFF config, and money formatting by locale.
import { numberLocale } from "./i18n.ts";

export interface StoreConfig {
  name: string;
  currency: string;
  /** One brand colour as `#RRGGBB`; the theme derives text and edge colours from it. */
  accent?: string;
}

let config: StoreConfig = { name: "", currency: "USD" };

const HEX = /^#[0-9A-Fa-f]{6}$/;

export function store(): StoreConfig {
  return config;
}

export function setStore(next: Partial<StoreConfig>): void {
  const currency = typeof next.currency === "string" && /^[A-Za-z]{3}$/.test(next.currency) ? next.currency.toUpperCase() : config.currency;
  const accent = typeof next.accent === "string" && HEX.test(next.accent.trim()) ? next.accent.trim().toUpperCase() : config.accent;
  config = { name: typeof next.name === "string" ? next.name : config.name, currency, ...(accent ? { accent } : {}) };
}

/** Amount in whole currency units, formatted for the current locale: `$1,250`, `1 250 $`. */
export function formatMoney(amount: number, currency: string = config.currency): string {
  if (!Number.isFinite(amount)) return "";
  const fraction = Number.isInteger(amount) ? 0 : 2;
  return new Intl.NumberFormat(numberLocale(), {
    style: "currency",
    currency,
    minimumFractionDigits: fraction,
    maximumFractionDigits: 2,
  }).format(amount);
}

/** The bare currency symbol for input suffixes. */
export function currencySymbol(currency: string = config.currency): string {
  const parts = new Intl.NumberFormat(numberLocale(), { style: "currency", currency }).formatToParts(0);
  return parts.find((part) => part.type === "currency")?.value ?? currency;
}
