import { describe, expect, it } from "vitest";
import { mediaTitles } from "./journal-editor.ts";

describe("mediaTitles", () => {
  it("names each picture by the first alt text any article gives it", () => {
    const names = mediaTitles([
      { schema: "document/v3", blocks: [{ id: "h", type: "hero", media_id: "m1", alt: "Workshop at dawn" }, { id: "r", type: "run", figures: [{ id: "f", type: "figure", media_id: "m2", alt: "Lid, side view" }] }] },
      { schema: "document/v2", blocks: [{ type: "image", media_id: "m1", alt: "Second name" }, { type: "gallery", items: [{ media_id: "m3", alt: "Bench" }] } as never] },
      null,
    ]);
    expect([...names]).toEqual([["m1", "Workshop at dawn"], ["m2", "Lid, side view"], ["m3", "Bench"]]);
  });

  it("skips empty alt text", () => {
    expect(mediaTitles([{ schema: "document/v3", blocks: [{ id: "f", type: "figure", media_id: "m1", alt: "  " }] }]).size).toBe(0);
  });
});
