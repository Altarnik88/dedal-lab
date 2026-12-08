import { formatDecimal } from "./i18n.ts";
/** Same estimate as `adapter_protocol::speed`. 649 KB → 32 tenths → 3.2 s. */
export const BYTES_PER_KB = 1024;
export const BITS_PER_MBIT = 1_000_000;
export const SLOW_4G_MBIT = 1.6;

export function bytesToKb(bytes: number): number {
  return Math.floor(bytes / BYTES_PER_KB);
}

export function estimateTenths(totalKb: number): number {
  return Math.floor((totalKb + 10) / 20);
}

export function overKb(totalKb: number, budgetKb: number): number {
  return Math.max(0, totalKb - budgetKb);
}

export const SPEED_GOOD_KB = 350;
export const SPEED_HEAVY_KB = 700;

export type SpeedZoneCode = "good" | "heavy" | "over";

export function speedZone(totalKb: number, goodKb = SPEED_GOOD_KB, heavyKb = SPEED_HEAVY_KB): SpeedZoneCode {
  if (totalKb <= goodKb) return "good";
  if (totalKb <= heavyKb) return "heavy";
  return "over";
}

export function formatTenths(tenths: number): string {
  return formatDecimal(Math.round(tenths) / 10, 1);
}
