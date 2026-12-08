import { describe, expect, it } from "vitest";
import { filterPalette, isPaletteShortcut, nextIndex, type PaletteItem } from "./palette.ts";

const run = () => {};
const items: PaletteItem[] = [
  { group: "Go to", title: "Go to orders", run },
  { group: "Orders", title: "#1042 Anna Sample", hint: "New", run },
  { group: "Orders", title: "#1041 Test Buyer", hint: "In progress", run },
  { group: "Products", title: "Acme Hand Blender 600 W", hint: "SKU 03", run },
  { group: "Settings", title: "Switch theme", hint: "now System", run },
];

describe("palette filtering", () => {
  it("shows everything for an empty query, in order", () => {
    expect(filterPalette(items, "  ").map((item) => item.title)).toEqual(items.map((item) => item.title));
  });

  it("matches every word across title, hint and group, ignoring case", () => {
    expect(filterPalette(items, "1042").map((item) => item.title)).toEqual(["#1042 Anna Sample"]);
    expect(filterPalette(items, "orders new").map((item) => item.title)).toEqual(["#1042 Anna Sample"]);
    expect(filterPalette(items, "sku 03").map((item) => item.title)).toEqual(["Acme Hand Blender 600 W"]);
    expect(filterPalette(items, "BLENDER")).toHaveLength(1);
    expect(filterPalette(items, "zzz")).toEqual([]);
  });

  it("caps the list", () => {
    expect(filterPalette(items, "", 2)).toHaveLength(2);
  });
});

describe("palette keyboard", () => {
  it("moves with arrows, clamps at both ends, jumps with Home and End", () => {
    expect(nextIndex(0, "ArrowDown", 3)).toBe(1);
    expect(nextIndex(2, "ArrowDown", 3)).toBe(2);
    expect(nextIndex(0, "ArrowUp", 3)).toBe(0);
    expect(nextIndex(1, "End", 3)).toBe(2);
    expect(nextIndex(2, "Home", 3)).toBe(0);
    expect(nextIndex(5, "", 3)).toBe(2);
    expect(nextIndex(4, "ArrowDown", 0)).toBe(0);
  });

  it("opens on Ctrl+K and Cmd+K only", () => {
    expect(isPaletteShortcut({ key: "k", ctrlKey: true, metaKey: false, altKey: false })).toBe(true);
    expect(isPaletteShortcut({ key: "K", ctrlKey: false, metaKey: true, altKey: false })).toBe(true);
    expect(isPaletteShortcut({ key: "k", ctrlKey: false, metaKey: false, altKey: false })).toBe(false);
    expect(isPaletteShortcut({ key: "k", ctrlKey: true, metaKey: false, altKey: true })).toBe(false);
  });
});
