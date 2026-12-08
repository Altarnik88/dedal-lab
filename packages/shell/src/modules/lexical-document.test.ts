import "./test-dom.ts";
import { $getRoot, $isParagraphNode, $isTextNode, ElementNode, IS_UNDERLINE } from "lexical";
import { describe, expect, it } from "vitest";
import { plainTextBlocks, sanitizeClipboard, type Block } from "./document-blocks.ts";
import { createDocumentEditor, loadBlocks, readBlocks } from "./lexical-document.ts";

const corpus: Block[] = [
  { type: "paragraph", text: "plain", marks: [] },
  { type: "paragraph", text: "both", marks: ["italic", "bold"] },
  { type: "heading", level: 1, text: "Title <script>" },
  { type: "heading", level: 2, text: "Second" },
  { type: "heading", level: 3, text: "Third" },
  { type: "quote", text: "quoted" },
  { type: "toc" },
  { type: "image", media_id: "abc-1", preset: "content", layout: "center", width_pct: 50 },
  { type: "video", provider: "youtube", id: "dQw4w9WgXcQ" },
  { type: "video", provider: "vk", id: "-123_456" },
  { type: "video", provider: "rutube", id: "0123456789abcdef0123456789abcdef" },
];

describe("ua3b document editor", () => {
  it("ua3b_p01_lexical_round_trip", () => {
    const editor = createDocumentEditor();
    loadBlocks(editor, corpus);
    expect(readBlocks(editor)).toEqual({ ok: true, blocks: corpus });
  });

  it("ua3b_p02_paste_keeps_marks_and_headings", () => {
    const blocks = sanitizeClipboard("<p>Hello <strong>bold</strong> and <em>italic</em></p><h2>Head</h2>");
    expect(blocks).toContainEqual({ type: "paragraph", text: "bold", marks: ["bold"] });
    expect(blocks).toContainEqual({ type: "paragraph", text: "italic", marks: ["italic"] });
    expect(blocks).toContainEqual({ type: "heading", level: 2, text: "Head" });
    const editor = createDocumentEditor();
    loadBlocks(editor, blocks);
    expect(readBlocks(editor)).toEqual({ ok: true, blocks });
  });

  it("ua3b_n02_paste_xss_corpus_is_stripped", () => {
    const html = [
      "<p>safe</p>",
      "<script>alert(1)</script>",
      "<svg onload=\"alert(1)\"><script>x</script></svg>",
      "<img src=x onerror=\"alert(1)\">",
      "<a href=\"javascript:alert(1)\">click</a>",
      "<p onclick=\"alert(1)\">kept</p>",
      "<style>body{background:url(javascript:alert(1))}</style>",
    ].join("");
    const blocks = sanitizeClipboard(html);
    const encoded = JSON.stringify(blocks);
    expect(encoded).not.toContain("<script");
    expect(encoded).not.toContain("onerror");
    expect(encoded).not.toContain("onload");
    expect(encoded).not.toContain("onclick");
    expect(encoded).not.toContain("javascript:");
    expect(encoded).not.toContain("alert(1)");
    expect(blocks).toContainEqual({ type: "paragraph", text: "safe", marks: [] });
    expect(blocks).toContainEqual({ type: "paragraph", text: "kept", marks: [] });
    expect(plainTextBlocks("one\ntwo")).toEqual([
      { type: "paragraph", text: "one", marks: [] },
      { type: "paragraph", text: "two", marks: [] },
    ]);
  });

  it("ua3b_n01_unknown_node_refuses_save", () => {
    const editor = createDocumentEditor();
    loadBlocks(editor, [{ type: "paragraph", text: "a", marks: [] }]);
    editor.update(() => {
      const paragraph = $getRoot().getFirstChild();
      if (!$isParagraphNode(paragraph)) throw new Error("missing paragraph");
      const text = paragraph.getFirstChild();
      if (!$isTextNode(text)) throw new Error("missing text");
      text.setFormat(IS_UNDERLINE);
    }, { discrete: true });
    expect(readBlocks(editor).ok).toBe(false);
    if (!readBlocks(editor).ok) expect(readBlocks(editor)).toMatchObject({ code: "invalid_mark" });

    class SpyNode extends ElementNode {
      $config() {
        return this.config("spy", { extends: ElementNode });
      }

      createDOM(): HTMLElement {
        return document.createElement("div");
      }

      updateDOM(): boolean {
        return false;
      }

      canBeEmpty(): boolean {
        return true;
      }
    }
    const extra = createDocumentEditor([SpyNode]);
    extra.update(() => {
      $getRoot().append(new SpyNode());
    }, { discrete: true });
    expect(readBlocks(extra)).toEqual({ ok: false, code: "unknown_block" });
  });

  it("ua3b_i1_out_of_enum_fields_are_refused", () => {
    const refused: { block: Block; code: string; absent: string }[] = [
      { block: { type: "heading", level: 4, text: "Fourth" }, code: "invalid_payload", absent: "Fourth" },
      { block: { type: "image", media_id: "abc-1", preset: "crop", layout: "center", width_pct: 50 }, code: "invalid_payload", absent: "crop" },
      { block: { type: "image", media_id: "abc-1", preset: "content", layout: "float", width_pct: 50 }, code: "invalid_payload", absent: "float" },
      { block: { type: "image", media_id: "abc-1", preset: "content", layout: "center", width_pct: 33 }, code: "invalid_payload", absent: "abc-1" },
      { block: { type: "video", provider: "vimeo", id: "dQw4w9WgXcQ" }, code: "unknown_embed_provider", absent: "vimeo" },
    ];
    for (const item of refused) {
      const editor = createDocumentEditor();
      const loaded = loadBlocks(editor, [item.block]);
      expect(loaded).toEqual({ ok: false, code: item.code });
      const read = readBlocks(editor);
      expect(JSON.stringify(read)).not.toContain(item.absent);
      expect(read.ok && read.blocks.some((block) => block.type === "heading" && block.level === 2 && item.block.type === "heading")).toBe(false);
      expect(read.ok && read.blocks.some((block) => block.type === "image" && (block.preset === "content" && item.block.type === "image" && item.block.preset === "crop"))).toBe(false);
      expect(read.ok && read.blocks.some((block) => block.type === "video" && block.provider === "youtube" && item.block.type === "video")).toBe(false);
    }
  });

  it("ua3b_i1_schema_enum_round_trip_and_refusal", () => {
    const accepted: Block[] = [
      { type: "heading", level: 1, text: "H1" },
      { type: "heading", level: 2, text: "H2" },
      { type: "heading", level: 3, text: "H3" },
      { type: "image", media_id: "abc-1", preset: "thumb", layout: "left", width_pct: 25 },
      { type: "image", media_id: "abc-1", preset: "content", layout: "center", width_pct: 50 },
      { type: "image", media_id: "abc-1", preset: "full", layout: "right", width_pct: 75 },
      { type: "image", media_id: "abc-1", preset: "full", layout: "full", width_pct: 100 },
      { type: "video", provider: "youtube", id: "dQw4w9WgXcQ" },
      { type: "video", provider: "vk", id: "-123_456" },
      { type: "video", provider: "rutube", id: "0123456789abcdef0123456789abcdef" },
      { type: "paragraph", text: "marks", marks: ["bold"] },
      { type: "paragraph", text: "marks", marks: ["italic"] },
      { type: "paragraph", text: "marks", marks: ["bold", "italic"] },
      { type: "paragraph", text: "marks", marks: ["italic", "bold"] },
    ];
    for (const block of accepted) {
      const editor = createDocumentEditor();
      expect(loadBlocks(editor, [block]).ok).toBe(true);
      expect(readBlocks(editor)).toEqual({ ok: true, blocks: [block] });
    }
    const rejected: Block[] = [
      { type: "heading", level: 0, text: "no" },
      { type: "heading", level: 4, text: "no" },
      { type: "heading", level: 9, text: "no" },
      { type: "image", media_id: "abc-1", preset: "crop", layout: "center", width_pct: 50 },
      { type: "image", media_id: "abc-1", preset: "hero", layout: "center", width_pct: 50 },
      { type: "image", media_id: "abc-1", preset: "content", layout: "float", width_pct: 50 },
      { type: "image", media_id: "abc-1", preset: "content", layout: "wrap", width_pct: 50 },
      { type: "image", media_id: "abc-1", preset: "content", layout: "center", width_pct: 0 },
      { type: "image", media_id: "abc-1", preset: "content", layout: "center", width_pct: 33 },
      { type: "image", media_id: "abc-1", preset: "content", layout: "center", width_pct: 20 },
      { type: "video", provider: "vimeo", id: "dQw4w9WgXcQ" },
      { type: "video", provider: "", id: "dQw4w9WgXcQ" },
      { type: "paragraph", text: "no", marks: ["underline"] },
      { type: "paragraph", text: "no", marks: ["font"] },
      { type: "paragraph", text: "no", marks: ["bold", "bold"] },
    ];
    for (const block of rejected) {
      const editor = createDocumentEditor();
      const loaded = loadBlocks(editor, [block]);
      expect(loaded.ok).toBe(false);
      expect(JSON.stringify(readBlocks(editor))).not.toContain(block.type === "paragraph" ? "underline" : "no-such");
      if (block.type === "heading") expect(JSON.stringify(readBlocks(editor))).not.toContain(block.text);
      if (block.type === "image" && block.preset === "crop") expect(JSON.stringify(readBlocks(editor))).not.toContain("crop");
      if (block.type === "video" && block.provider === "vimeo") expect(JSON.stringify(readBlocks(editor))).not.toContain("vimeo");
    }
  });
});
