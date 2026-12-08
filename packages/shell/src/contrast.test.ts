import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { checkTextOnWhite, contrastRatio, parseHex } from "./contrast.ts";

describe("TPL1 contrast", () => {
  it("matches the design vector and rejects brass as text", () => {
    const vector = JSON.parse(readFileSync(new URL("../../../protocol/vectors/design-1.7.json", import.meta.url), "utf8")) as {
      contrast: Record<string, { fg: string; bg: string; ratio: number }>;
    };
    for (const pair of Object.values(vector.contrast)) {
      if (!pair || typeof pair.fg !== "string") continue;
      const fg = parseHex(pair.fg);
      const bg = parseHex(pair.bg);
      expect(fg).not.toBeNull();
      expect(bg).not.toBeNull();
      expect(Math.abs(contrastRatio(fg!, bg!) - pair.ratio)).toBeLessThan(0.05);
    }
    expect(checkTextOnWhite("#666666").ok).toBe(true);
    expect(checkTextOnWhite("#C89B3C").ok).toBe(false);
    const brass = checkTextOnWhite("#C89B3C");
    if (!brass.ok) expect(brass.detail).toContain("#C89B3C");
  });
});
