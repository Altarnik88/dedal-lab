import { describe, expect, it } from "vitest";
import { en } from "./locales/en.ts";
import { ru } from "./locales/ru.ts";

const placeholders = (text: string): string[] => [...text.matchAll(/\{(\w+)\}/g)].map((hit) => hit[1] ?? "").sort();

describe("locale dictionaries", () => {
  it("EN and RU define the same keys", () => {
    const enKeys = Object.keys(en).sort();
    const ruKeys = Object.keys(ru).sort();
    expect(ruKeys.filter((key) => !(key in en))).toEqual([]);
    expect(enKeys.filter((key) => !(key in ru))).toEqual([]);
  });

  it("EN has no Cyrillic and RU uses the same placeholders as EN", () => {
    const cyrillic = /[\u0400-\u04FF]/;
    const dictEn = en as Record<string, string>;
    const dictRu = ru as Record<string, string>;
    const strayCyrillic = Object.entries(dictEn).filter(([, text]) => cyrillic.test(text)).map(([key]) => key);
    expect(strayCyrillic).toEqual([]);
    const mismatched = Object.keys(dictEn).filter((key) => placeholders(dictEn[key] ?? "").join() !== placeholders(dictRu[key] ?? "").join());
    expect(mismatched).toEqual([]);
  });
});
