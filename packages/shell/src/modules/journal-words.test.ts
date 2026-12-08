import { describe, expect, it } from "vitest";
import { blockWords, blocksById } from "./journal-editor.ts";
import type { JournalDocument } from "../api.ts";

describe("block names instead of ids (R5 n-3)", () => {
  const doc: JournalDocument = {
    schema: "document/v3",
    blocks: [
      { id: "lr_lede", type: "run", paragraphs: ["Short days change how a room is lit at home."], figures: [{ id: "lr_lede.fig", type: "figure", media_id: "m", alt: "Abstract room with two lamps" }] },
      { id: "blk_1djst31o", type: "heading", title: "The drop" },
    ],
  };
  it("names a run by its first words and a figure by its alt", () => {
    const byId = blocksById(doc);
    expect(blockWords(byId.get("lr_lede"))).toBe("Short days change how…");
    expect(blockWords(byId.get("lr_lede.fig"))).toBe("Abstract room with two…");
    expect(blockWords(byId.get("blk_1djst31o"))).toBe("The drop");
  });
  it("reads v2 style runs", () => {
    expect(blockWords({ id: "q", type: "quote", runs: [{ text: "Light is " }, { text: "the material" }] })).toBe("Light is the material");
  });
});
