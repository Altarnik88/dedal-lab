import { describe, expect, it } from "vitest";
import { choose, largestFitting, SOFT_HYPHEN, softHyphenate } from "./fit.ts";

describe("wordmark fit", () => {
  it("puts soft hyphens only into words of 13 or more letters", () => {
    expect(softHyphenate("Acme Store")).toBe("Acme Store");
    expect(softHyphenate("Acmesupercalifragilistic")).toBe(["Acmesu", "percal", "ifragi", "listic"].join(SOFT_HYPHEN));
  });

  it("finds the largest size that fits", () => {
    expect(largestFitting(10, 100, (size) => size <= 57)).toBe(57);
    expect(largestFitting(10, 100, () => true)).toBe(100);
    expect(largestFitting(10, 100, () => false)).toBe(0);
  });

  it("prefers one line unless more lines give a bigger name, and clips last", () => {
    expect(choose(80, 60, 30)).toEqual({ mode: "one-line", size: 80 });
    expect(choose(24, 60, 30)).toEqual({ mode: "lines", size: 60 });
    expect(choose(20, 0, 30)).toEqual({ mode: "clip", size: 30 });
  });
});
