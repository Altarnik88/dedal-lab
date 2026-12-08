import { describe, expect, it } from "vitest";
import { edgeX, keyStep, snapSplit, splitRange } from "./edge.ts";

const row = { x: 120, width: 1200, gap: 32 };

describe("photo edge handle", () => {
  it("snaps the pointer to the nearest column step and never stores a fraction", () => {
    const desk = splitRange("desktop");
    for (const split of [3, 6, 8, 9]) expect(snapSplit(edgeX(split, row, desk) + 7, row, desk)).toBe(split);
    expect(snapSplit(0, row, desk)).toBe(3);
    expect(snapSplit(5000, row, desk)).toBe(9);
    expect(Number.isInteger(snapSplit(611.3, row, desk))).toBe(true);
  });

  it("uses 1-3 of 4 on phone", () => {
    const phone = splitRange("phone");
    const narrow = { x: 16, width: 358, gap: 16 };
    expect(snapSplit(edgeX(2, narrow, phone), narrow, phone)).toBe(2);
    expect(snapSplit(400, narrow, phone)).toBe(3);
  });

  it("moves one step with arrows, two with Shift, to the ends with Home and End", () => {
    const desk = splitRange("desktop");
    expect(keyStep("ArrowRight", false, 6, desk)).toBe(7);
    expect(keyStep("ArrowLeft", true, 6, desk)).toBe(4);
    expect(keyStep("ArrowRight", true, 9, desk)).toBeNull();
    const phone = splitRange("phone");
    // Stack is 4 of 4: one step left is 3 of 4, not 2 (R4 m-6), and it cannot grow.
    expect(keyStep("ArrowLeft", false, 4, phone)).toBe(3);
    expect(keyStep("ArrowRight", false, 4, phone)).toBeNull();
    expect(keyStep("Home", false, 6, desk)).toBe(3);
    expect(keyStep("End", false, 6, desk)).toBe(9);
    expect(keyStep("Enter", false, 6, desk)).toBeNull();
  });
});
