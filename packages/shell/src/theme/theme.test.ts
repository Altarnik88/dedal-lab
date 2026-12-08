import { describe, expect, it } from "vitest";
import { accentColours, INK, nextPref, readPref, resolveMode, WHITE } from "./theme.ts";

describe("accent colours", () => {
  it("keeps brass on dark surfaces and gives it ink text and an ink edge on white", () => {
    expect(accentColours("#C89B3C")).toEqual({
      accent: "#C89B3C",
      onAccent: INK,
      ringLight: INK,
      ringDark: "#C89B3C",
      rimLight: "#C89B3C",
      rimDark: "#C89B3C",
    });
  });

  it("puts white text on a dark navy accent and outlines it on the dark hero", () => {
    const navy = accentColours("#1B2A4A");
    expect(navy?.onAccent).toBe(WHITE);
    expect(navy?.ringLight).toBe("#1B2A4A");
    expect(navy?.ringDark).toBe(WHITE);
    expect(navy?.rimDark).toBe(WHITE);
  });

  it("outlines a light yellow accent with ink on white", () => {
    const yellow = accentColours("#f7e26b");
    expect(yellow?.accent).toBe("#F7E26B");
    expect(yellow?.onAccent).toBe(INK);
    expect(yellow?.rimLight).toBe(INK);
    expect(yellow?.ringDark).toBe("#F7E26B");
  });

  it("rejects values that are not six digit hex", () => {
    expect(accentColours("teal")).toBeNull();
    expect(accentColours("#abc")).toBeNull();
  });
});

describe("theme preference", () => {
  it("cycles system, light, dark", () => {
    expect(nextPref("system")).toBe("light");
    expect(nextPref("light")).toBe("dark");
    expect(nextPref("dark")).toBe("system");
  });

  it("reads only known values and follows the system when unset", () => {
    expect(readPref({ getItem: () => "dark" })).toBe("dark");
    expect(readPref({ getItem: () => "sepia" })).toBe("system");
    expect(readPref(null)).toBe("system");
    expect(resolveMode("system", true)).toBe("dark");
    expect(resolveMode("light", true)).toBe("light");
  });
});
