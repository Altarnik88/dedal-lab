import { describe, expect, it } from "vitest";
import { posterColour, posterFontSize, posterWord, splitWord } from "./poster.ts";

describe("poster word", () => {
  it("takes the last plain word, without the brand and sizes", () => {
    expect(posterWord("Acme Electric Kettle 1.7 L", "Acme Store")).toBe("KETTLE");
    expect(posterWord("Acme Hand Blender 600 W", "Acme Store")).toBe("BLENDER");
    expect(posterWord("Acme Toaster 2-Slot", "Acme Store")).toBe("TOASTER");
    expect(posterWord("Lamp", "Acme Store")).toBe("LAMP");
  });

  it("breaks long words into short lines like the storefront posters", () => {
    expect(splitWord("FAN")).toEqual(["FAN"]);
    expect(splitWord("KETTLE")).toEqual(["KET", "TLE"]);
    expect(splitWord("HEADPHONES")).toEqual(["HEAD", "PHON", "ES"]);
    expect(posterFontSize(["KET", "TLE"])).toBe(39);
    expect(posterFontSize(["A5"])).toBe(46);
  });

  it("accepts only #RRGGBB poster colours", () => {
    expect(posterColour("#E8EEF6")).toBe("#E8EEF6");
    expect(posterColour("red")).toBe("");
    expect(posterColour(undefined)).toBe("");
  });
});
