import {
  $createParagraphNode,
  $createTextNode,
  $getRoot,
  $getSelection,
  $getState,
  $isElementNode,
  $isLineBreakNode,
  $isRangeSelection,
  $isTextNode,
  $setState,
  ElementNode,
  IS_BOLD,
  IS_ITALIC,
  type LexicalEditor,
  type LexicalNode,
} from "lexical";
import { $createHeadingNode, $createQuoteNode, $isHeadingNode, $isQuoteNode } from "@lexical/rich-text";
import {
  CompareNode,
  CtaNode,
  CTA_LABELS,
  GalleryNode,
  GifNode,
  PassportNode,
  PhotoTextNode,
  SpreadNode,
  TableNode,
  compareSkus,
  ctaFields,
  galleryItems,
  gifFields,
  passportSku,
  setCompareSkus,
  setCta,
  setGalleryItems,
  setGif,
  setPassportSku,
  setTableRows,
  tableRows,
} from "./article-nodes.ts";
import {
  ImageBlockNode,
  VideoBlockNode,
  TocBlockNode,
  altState,
  captionState,
  layoutState,
  loadBlocks,
  mediaIdState,
  presetState,
  providerState,
  videoIdState,
  widthState,
  type LoadResult,
} from "./lexical-document.ts";
import type { Block } from "./document-blocks.ts";

const ALLOWED = IS_BOLD | IS_ITALIC;
type Mark = string | { type: "link"; href: string };
type Run = { text: string; marks: Mark[]; tone?: string; color?: string };
export type ArticleRead = { ok: true; document: { schema: "document/v2"; blocks: Record<string, unknown>[] } } | { ok: false; code: string };

export function readTb(style: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const part of style.split(";")) {
    const index = part.indexOf(":");
    if (index < 0) continue;
    const key = part.slice(0, index).trim();
    if (!key.startsWith("--uad-")) continue;
    out[key] = part.slice(index + 1).trim();
  }
  return out;
}

function paint(vars: Record<string, string>): string {
  const parts = Object.entries(vars).filter(([, value]) => value).map(([key, value]) => `${key}:${value}`);
  const tone = vars["--uad-tone"];
  if (tone === "free" && vars["--uad-color"]) parts.push("color:var(--uad-color)");
  if (tone === "ink") parts.push("color:var(--ua-ink)");
  if (tone === "muted") parts.push("color:var(--ua-muted)");
  if (tone === "brass") parts.push("background-color:var(--ua-accent)", "color:var(--ua-ink)");
  if (tone === "night") parts.push("background-color:var(--ua-hero)", "color:var(--ua-white)");
  if (tone === "plate") parts.push("background-color:var(--ua-plate)", "color:var(--ua-ink)");
  if (vars["--uad-href"]) parts.push("text-decoration:underline");
  return parts.join(";");
}

function withTone(style: string, tone: string, color?: string): string {
  const vars = readTb(style);
  if (!tone || tone === "body") {
    delete vars["--uad-tone"];
    delete vars["--uad-color"];
  } else {
    vars["--uad-tone"] = tone;
    if (tone === "free" && color) vars["--uad-color"] = color;
    else delete vars["--uad-color"];
  }
  return paint(vars);
}

export function applyTextStyle(editor: LexicalEditor, styleId: string): void {
  editor.focus();
  editor.update(() => {
    const selection = $getSelection();
    if (!$isRangeSelection(selection)) return;
    const block = selection.anchor.getNode().getTopLevelElement();
    if (!block || !$isElementNode(block)) return;
    const vars = readTb(block.getStyle());
    vars["--uad-style"] = styleId;
    const next = block.getType() === "quote" ? block : restyle(block, styleId);
    next.setStyle(paint(vars));
  });
}

function restyle(block: ElementNode, styleId: string): ElementNode {
  const tag = styleId === "title" ? "h1" : styleId === "section" ? "h2" : "p";
  if (tag === "p" && block.getType() === "paragraph") return block;
  if ((tag === "h1" || tag === "h2") && $isHeadingNode(block) && block.getTag() === tag) return block;
  const created = tag === "p" ? $createParagraphNode() : $createHeadingNode(tag);
  created.append(...block.getChildren());
  created.setStyle(block.getStyle());
  block.replace(created);
  return created;
}

export function applyTone(editor: LexicalEditor, tone: string, color?: string): void {
  editor.focus();
  editor.update(() => {
    const selection = $getSelection();
    if (!$isRangeSelection(selection)) return;
    if (!selection.isCollapsed()) {
      for (const node of selection.getNodes()) {
        if ($isTextNode(node)) node.setStyle(withTone(node.getStyle(), tone, color));
      }
      return;
    }
    const block = selection.anchor.getNode().getTopLevelElement();
    if (block && $isElementNode(block)) block.setStyle(withTone(block.getStyle(), tone, color));
  });
}

export function applyAlign(editor: LexicalEditor): void {
  editor.update(() => {
    const selection = $getSelection();
    if (!$isRangeSelection(selection)) return;
    const block = selection.anchor.getNode().getTopLevelElement();
    if (!block || !$isElementNode(block)) return;
    const vars = readTb(block.getStyle());
    vars["--uad-align"] = vars["--uad-align"] === "center" ? "start" : "center";
    block.setStyle(paint(vars));
  });
}

export function applyLink(editor: LexicalEditor, href: string): boolean {
  let applied = false;
  editor.update(() => {
    const selection = $getSelection();
    if (!$isRangeSelection(selection) || selection.isCollapsed()) return;
    for (const node of selection.getNodes()) {
      if (!$isTextNode(node)) continue;
      const vars = readTb(node.getStyle());
      vars["--uad-href"] = href;
      node.setStyle(paint(vars));
      applied = true;
    }
  });
  return applied;
}

export function readArticle(editor: LexicalEditor): ArticleRead {
  let result: ArticleRead = { ok: true, document: { schema: "document/v2", blocks: [] } };
  editor.getEditorState().read(() => {
    const blocks: Record<string, unknown>[] = [];
    for (const child of $getRoot().getChildren()) {
      const read = readNode(child);
      if (!read.ok) {
        result = read;
        return;
      }
      blocks.push(read.block);
    }
    result = { ok: true, document: { schema: "document/v2", blocks } };
  });
  return result;
}

export function loadArticle(editor: LexicalEditor, document: { schema?: string; blocks?: unknown[] } | undefined): LoadResult {
  if (!document || !Array.isArray(document.blocks)) return { ok: true };
  if (document.schema !== "document/v2") return loadBlocks(editor, document.blocks as Block[]);
  const extras: { index: number; node: () => LexicalNode }[] = [];
  for (const [index, block] of document.blocks.entries()) {
    if (!block || typeof block !== "object") return { ok: false, code: "unknown_block" };
    const record = block as Record<string, unknown>;
    if (record.type === "paragraph" || record.type === "heading" || record.type === "quote") {
      const converted = legacyText(record);
      if (!converted) return { ok: false, code: "invalid_payload" };
      extras.push({ index, node: () => styledCopy(converted.block, record) });
      continue;
    }
    if (record.type === "toc") {
      extras.push({ index, node: () => new TocBlockNode() });
      continue;
    }
    if (record.type === "image") {
      const image = legacyImage(record);
      if (!image) return { ok: false, code: "invalid_payload" };
      extras.push({ index, node: () => imageNode(record, image) });
      continue;
    }
    if (record.type === "video") {
      if (typeof record.provider !== "string" || typeof record.id !== "string") return { ok: false, code: "invalid_payload" };
      extras.push({ index, node: () => videoNode(record.provider as string, record.id as string) });
      continue;
    }
    const node = extraNode(record);
    if (!node) return { ok: false, code: "unknown_block" };
    extras.push({ index, node });
  }
  editor.update(() => {
    const root = $getRoot();
    for (const child of root.getChildren()) child.remove();
    const ordered = [...extras].sort((left, right) => left.index - right.index);
    for (const extra of ordered) root.append(extra.node());
  }, { discrete: true, tag: "ua-load" });
  return { ok: true };
}

function legacyText(record: Record<string, unknown>): { block: Block } | null {
  const runs = Array.isArray(record.runs) ? record.runs : [];
  const text = runs.map((run) => (run && typeof run === "object" ? String((run as { text?: string }).text ?? "") : "")).join("");
  if (record.type === "heading") {
    const level = record.level;
    if (level !== 1 && level !== 2 && level !== 3) return null;
    return { block: { type: "heading", level, text } };
  }
  if (record.type === "quote") return { block: { type: "quote", text } };
  const marks = runs.length === 1 && runs[0] && typeof runs[0] === "object"
    ? ((runs[0] as { marks?: unknown[] }).marks ?? []).filter((mark): mark is string => mark === "bold" || mark === "italic")
    : [];
  return { block: { type: "paragraph", text, marks } };
}

function styledCopy(block: Block, record: Record<string, unknown>): LexicalNode {
  const node = block.type === "heading"
    ? $createHeadingNode(block.level === 1 ? "h1" : block.level === 2 ? "h2" : "h3")
    : block.type === "quote"
      ? $createQuoteNode()
      : $createParagraphNode();
  const runs = Array.isArray(record.runs) ? record.runs : [];
  if (runs.length === 0) node.append($createTextNode(""));
  for (const run of runs) {
    if (!run || typeof run !== "object") continue;
    const source = run as { text?: string; marks?: unknown[]; tone?: string; color?: string };
    const text = $createTextNode(String(source.text ?? ""));
    let format = 0;
    const marks = source.marks ?? [];
    if (marks.includes("bold")) format |= IS_BOLD;
    if (marks.includes("italic")) format |= IS_ITALIC;
    text.setFormat(format);
    const vars: Record<string, string> = {};
    const link = marks.find((mark) => mark && typeof mark === "object" && (mark as { type?: string }).type === "link") as { href?: string } | undefined;
    if (link?.href) vars["--uad-href"] = link.href;
    if (typeof source.tone === "string") {
      vars["--uad-tone"] = source.tone;
      if (source.tone === "free" && typeof source.color === "string") vars["--uad-color"] = source.color;
    }
    if (Object.keys(vars).length) text.setStyle(paint(vars));
    node.append(text);
  }
  const look: Record<string, string> = {};
  if (typeof record.style === "string") look["--uad-style"] = record.style;
  if (record.align === "center") look["--uad-align"] = "center";
  if (typeof record.tone === "string") {
    look["--uad-tone"] = record.tone;
    if (record.tone === "free" && typeof record.color === "string") look["--uad-color"] = record.color;
  }
  if (Object.keys(look).length) node.setStyle(paint(look));
  return node;
}

function imageNode(record: Record<string, unknown>, image: Extract<Block, { type: "image" }>): ImageBlockNode {
  const node = new ImageBlockNode();
  $setState(node, mediaIdState, image.media_id);
  $setState(node, presetState, image.preset);
  $setState(node, layoutState, image.layout);
  $setState(node, widthState, image.width_pct);
  $setState(node, altState, typeof record.alt === "string" ? record.alt : "");
  $setState(node, captionState, typeof record.caption === "string" ? record.caption : "");
  return node;
}

function videoNode(provider: string, id: string): VideoBlockNode {
  const node = new VideoBlockNode();
  $setState(node, providerState, provider);
  $setState(node, videoIdState, id);
  return node;
}

function legacyImage(record: Record<string, unknown>): Extract<Block, { type: "image" }> | null {
  if (typeof record.media_id !== "string" || typeof record.preset !== "string" || typeof record.layout !== "string" || typeof record.width_pct !== "number") return null;
  return { type: "image", media_id: record.media_id, preset: record.preset, layout: record.layout, width_pct: record.width_pct };
}

function extraNode(record: Record<string, unknown>): (() => LexicalNode) | null {
  if (record.type === "gallery" && Array.isArray(record.items)) {
    return () => {
      const node = new GalleryNode();
      setGalleryItems(node, record.items as { media_id: string; alt: string }[]);
      return node;
    };
  }
  if (record.type === "animation") {
    return () => {
      const node = new GifNode();
      setGif(node, {
        mediaId: String(record.media_id ?? ""),
        posterId: String(record.poster_media_id ?? ""),
        alt: String(record.alt ?? ""),
        width: Number(record.width ?? 0),
        height: Number(record.height ?? 0),
      });
      return node;
    };
  }
  if (record.type === "table" && Array.isArray(record.rows)) {
    return () => {
      const node = new TableNode();
      setTableRows(node, record.rows as string[][]);
      return node;
    };
  }
  if (record.type === "cta") {
    return () => {
      const node = new CtaNode();
      setCta(node, String(record.label ?? CTA_LABELS[0]), String(record.href ?? "/contacts"));
      return node;
    };
  }
  if (record.type === "composition" && record.kind === "passport") {
    return () => {
      const node = new PassportNode();
      setPassportSku(node, String(record.sku ?? ""));
      return node;
    };
  }
  if (record.type === "composition" && record.kind === "compare" && Array.isArray(record.skus)) {
    return () => {
      const node = new CompareNode();
      setCompareSkus(node, (record.skus as string[]).join(","));
      return node;
    };
  }
  if (record.type === "composition" && (record.kind === "photo_text" || record.kind === "spread") && Array.isArray(record.blocks)) {
    return () => {
      const node = record.kind === "spread" ? new SpreadNode() : new PhotoTextNode();
      for (const child of record.blocks as Record<string, unknown>[]) {
        const made = childNode(child);
        if (made) node.append(made);
      }
      return node;
    };
  }
  if (record.type === "section" && Array.isArray(record.blocks)) return null;
  return null;
}

function childNode(record: Record<string, unknown>): LexicalNode | null {
  if (record.type === "paragraph" || record.type === "heading" || record.type === "quote") {
    const converted = legacyText(record);
    return converted ? styledCopy(converted.block, record) : null;
  }
  if (record.type === "image") {
    const image = legacyImage(record);
    return image ? imageNode(record, image) : null;
  }
  return null;
}

function readNode(node: LexicalNode): { ok: true; block: Record<string, unknown> } | { ok: false; code: string } {
  if (node.getType() === "paragraph" || $isHeadingNode(node) || $isQuoteNode(node)) return readText(node as ElementNode);
  if (node.getType() === "ua-toc") return { ok: true, block: { type: "toc" } };
  if (node.getType() === "ua-image") return readImage(node);
  if (node.getType() === "ua-video") return readVideo(node);
  if (node.getType() === "ua-gif") {
    const fields = gifFields(node);
    return { ok: true, block: { type: "animation", media_id: fields.mediaId, poster_media_id: fields.posterId, alt: fields.alt, width: fields.width, height: fields.height } };
  }
  if (node.getType() === "ua-gallery") {
    const items = galleryItems(node);
    return { ok: true, block: { type: "gallery", columns: items.length > 4 ? 3 : 2, items } };
  }
  if (node.getType() === "ua-table") return { ok: true, block: { type: "table", rows: tableRows(node) } };
  if (node.getType() === "ua-cta") {
    const fields = ctaFields(node);
    return { ok: true, block: { type: "cta", label: fields.label || CTA_LABELS[0], href: fields.href || "/contacts" } };
  }
  if (node.getType() === "ua-passport") return { ok: true, block: { type: "composition", kind: "passport", sku: passportSku(node) } };
  if (node.getType() === "ua-compare") {
    const skus = compareSkus(node).split(",").map((sku) => sku.trim()).filter(Boolean);
    return { ok: true, block: { type: "composition", kind: "compare", skus } };
  }
  if (node.getType() === "ua-photo-text" || node.getType() === "ua-spread") {
    const blocks: Record<string, unknown>[] = [];
    for (const child of (node as ElementNode).getChildren()) {
      const read = readNode(child);
      if (!read.ok) return read;
      blocks.push(read.block);
    }
    return { ok: true, block: { type: "composition", kind: node.getType() === "ua-spread" ? "spread" : "photo_text", blocks } };
  }
  return { ok: false, code: "unknown_block" };
}

function readText(node: ElementNode): { ok: true; block: Record<string, unknown> } | { ok: false; code: string } {
  const runs: Run[] = [];
  for (const child of node.getChildren()) {
    if ($isLineBreakNode(child)) {
      const last = runs[runs.length - 1];
      if (last) last.text += "\n";
      else runs.push({ text: "\n", marks: [] });
      continue;
    }
    if (!$isTextNode(child)) return { ok: false, code: "unknown_block" };
    if ((child.getFormat() & ~ALLOWED) !== 0) return { ok: false, code: "invalid_mark" };
    const marks: Mark[] = [];
    if ((child.getFormat() & IS_BOLD) !== 0) marks.push("bold");
    if ((child.getFormat() & IS_ITALIC) !== 0) marks.push("italic");
    const vars = readTb(child.getStyle());
    if (vars["--uad-href"]) marks.push({ type: "link", href: vars["--uad-href"] });
    const run: Run = { text: child.getTextContent(), marks };
    if (vars["--uad-tone"]) run.tone = vars["--uad-tone"];
    if (vars["--uad-tone"] === "free" && vars["--uad-color"]) run.color = vars["--uad-color"];
    const last = runs[runs.length - 1];
    if (last && JSON.stringify(last.marks) === JSON.stringify(run.marks) && last.tone === run.tone && last.color === run.color) last.text += run.text;
    else runs.push(run);
  }
  if (runs.length === 0) runs.push({ text: "", marks: [] });
  const vars = readTb(node.getStyle());
  const style = vars["--uad-style"] || ($isHeadingNode(node) ? (node.getTag() === "h1" ? "title" : "section") : "body");
  const block: Record<string, unknown> = {
    type: $isHeadingNode(node) ? "heading" : $isQuoteNode(node) ? "quote" : "paragraph",
    runs,
    style,
    align: vars["--uad-align"] === "center" ? "center" : "start",
  };
  if ($isHeadingNode(node)) block.level = Number(node.getTag().slice(1));
  if (vars["--uad-tone"]) block.tone = vars["--uad-tone"];
  if (vars["--uad-tone"] === "free" && vars["--uad-color"]) block.color = vars["--uad-color"];
  return { ok: true, block };
}

function readImage(node: LexicalNode): { ok: true; block: Record<string, unknown> } | { ok: false; code: string } {
  const preset = $getState(node, presetState);
  const layout = $getState(node, layoutState);
  const width = $getState(node, widthState);
  if (!["thumb", "content", "full"].includes(preset) || !["left", "center", "right", "full"].includes(layout) || ![25, 50, 75, 100].includes(width)) {
    return { ok: false, code: "invalid_payload" };
  }
  const block: Record<string, unknown> = {
    type: "image",
    media_id: $getState(node, mediaIdState),
    preset,
    layout,
    width_pct: width,
    alt: $getState(node, altState),
  };
  const caption = $getState(node, captionState);
  if (caption) block.caption = caption;
  return { ok: true, block };
}

function readVideo(node: LexicalNode): { ok: true; block: Record<string, unknown> } | { ok: false; code: string } {
  const provider = $getState(node, providerState);
  if (!["youtube", "vk", "rutube"].includes(provider)) return { ok: false, code: "unknown_embed_provider" };
  return { ok: true, block: { type: "video", provider, id: $getState(node, videoIdState) } };
}

export function blankTable(): string[][] {
  return Array.from({ length: 2 }, () => ["", ""]);
}
