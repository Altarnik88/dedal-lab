import { t } from "../i18n.ts";

export type GapCode = "no_photo" | "no_price" | "no_name";

// Adapters on protocol 1.6 may still send these gaps as Russian phrases; map them to codes.
const LEGACY: Record<string, GapCode> = {
  "\u043d\u0435\u0442 \u0444\u043e\u0442\u043e": "no_photo",
  "\u043d\u0435\u0442 \u0446\u0435\u043d\u044b": "no_price",
  "\u043d\u0435\u0442 \u043d\u0430\u0437\u0432\u0430\u043d\u0438\u044f": "no_name",
};

export function gapCode(gap: string): string {
  return LEGACY[gap] ?? gap;
}

export function gapLabel(gap: string): string {
  const code = gapCode(gap);
  if (code === "no_photo") return t("goods.gap.photo");
  if (code === "no_price") return t("goods.gap.price");
  if (code === "no_name") return t("goods.gap.name");
  return gap;
}

/** Gap codes for one catalog item, adding what the shell can see locally (photo, price). */
export function liveGapCodes(serverGaps: string[] | undefined, photo: string, price: number): string[] {
  const gaps = (serverGaps ?? []).map(gapCode).filter((gap) => !(gap === "no_photo" && photo));
  if (!photo && !gaps.includes("no_photo")) gaps.push("no_photo");
  if (!(price > 0) && !gaps.includes("no_price")) gaps.push("no_price");
  return gaps;
}
