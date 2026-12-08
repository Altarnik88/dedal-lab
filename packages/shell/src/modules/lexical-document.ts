import { t } from "../i18n.ts";
import {
  $createParagraphNode,
  $createTextNode,
  $getNodeByKey,
  $getRoot,
  $getSelection,
  $isLineBreakNode,
  $isParagraphNode,
  $isRangeSelection,
  $isTextNode,
  COMMAND_PRIORITY_CRITICAL,
  createEditor,
  createState,
  ElementNode,
  IS_BOLD,
  IS_ITALIC,
  KEY_DOWN_COMMAND,
  type Klass,
  type LexicalEditor,
  type LexicalNode,
  type NodeKey,
  NODE_STATE_DIRECT,
  PASTE_COMMAND,
  $setState,
  $getState,
} from "lexical";
import { $createHeadingNode, $createQuoteNode, $isHeadingNode, $isQuoteNode, HeadingNode, QuoteNode } from "@lexical/rich-text";
import { $setBlocksType } from "@lexical/selection";
import type { Block } from "./document-blocks.ts";
import { plainTextBlocks, sanitizeClipboard } from "./document-blocks.ts";

const ALLOWED_FORMAT = IS_BOLD | IS_ITALIC;
const PRESETS = ["thumb", "content", "full"];
const LAYOUTS = ["left", "center", "right", "full"];
const WIDTHS = [25, 50, 75, 100];
const PROVIDERS = ["youtube", "vk", "rutube"];
const KNOWN_HOSTS = ["https://www.youtube-nocookie.com/", "https://vk.com/", "https://rutube.ru/"];

export const mediaIdState = createState("mediaId", { parse: stringState });
export const presetState = createState("preset", { parse: stringState });
export const layoutState = createState("layout", { parse: stringState });
export const widthState = createState("widthPct", { parse: (value: unknown) => (typeof value === "number" && Number.isFinite(value) ? value : Number.NaN) });
export const providerState = createState("provider", { parse: stringState });
export const videoIdState = createState("videoId", { parse: stringState });
export const previewState = createState("previewSrc", { parse: stringState });
export const altState = createState("alt", { parse: stringState });
export const captionState = createState("caption", { parse: stringState });
const headingsState = createState("tocItems", {
  parse: (value) => (Array.isArray(value) ? value.filter(isTocItem) : []),
  isEqual: (left, right) => JSON.stringify(left) === JSON.stringify(right),
});

export type TocItem = { href: string; text: string };
export type ReadResult = { ok: true; blocks: Block[] } | { ok: false; code: string };
export type LoadResult = { ok: true } | { ok: false; code: string };

export function blockError(block: Block): string | null {
  if (block.type === "paragraph") {
    const seen = new Set<string>();
    for (const mark of block.marks) {
      if ((mark !== "bold" && mark !== "italic") || seen.has(mark)) return "invalid_mark";
      seen.add(mark);
    }
    return null;
  }
  if (block.type === "heading") return block.level === 1 || block.level === 2 || block.level === 3 ? null : "invalid_payload";
  if (block.type === "quote" || block.type === "toc") return null;
  if (block.type === "image") {
    if (!PRESETS.includes(block.preset) || !LAYOUTS.includes(block.layout) || !WIDTHS.includes(block.width_pct)) return "invalid_payload";
    return null;
  }
  if (!PROVIDERS.includes(block.provider)) return "unknown_embed_provider";
  return null;
}

const markOrders = new WeakMap<LexicalEditor, Map<string, string[]>>();
let mediaLibrary: string[] = [];
let activeEditor: LexicalEditor | null = null;

function stringState(value: unknown): string {
  return typeof value === "string" ? value : "";
}

function isTocItem(value: unknown): value is TocItem {
  if (!value || typeof value !== "object") return false;
  const record = value as { href?: unknown; text?: unknown };
  return typeof record.href === "string" && record.href.startsWith("#h-") && typeof record.text === "string";
}

export class ImageBlockNode extends ElementNode {
  $config() {
    return this.config("ua-image", {
      extends: ElementNode,
      stateConfigs: [
        { flat: true, stateConfig: mediaIdState },
        { flat: true, stateConfig: presetState },
        { flat: true, stateConfig: layoutState },
        { flat: true, stateConfig: widthState },
        { flat: true, stateConfig: altState },
        { flat: true, stateConfig: captionState },
      ],
    });
  }

  createDOM(): HTMLElement {
    const figure = document.createElement("figure");
    figure.className = "ua-image uad-image";
    figure.contentEditable = "false";
    paintImage(figure, this);
    return figure;
  }

  updateDOM(prev: this, dom: HTMLElement): boolean {
    if (imageChanged(prev, this)) {
      paintImage(dom, this);
      return false;
    }
    // Alt is typed in place: keep the field and its focus, only sync a value that came from elsewhere (undo).
    const alt = $getState(this, altState);
    const field = dom.querySelector<HTMLInputElement>(`input[aria-label="${t("ed.photo-description")}"]`);
    if (field && field.value !== alt) field.value = alt;
    const preview = dom.querySelector<HTMLImageElement>(".uad-image__preview");
    if (preview) preview.alt = alt;
    const hint = dom.querySelector(".uad-alt-hint");
    if (hint) hint.textContent = alt.trim() ? "" : t("ed.no-photo-description");
    return false;
  }

  canBeEmpty(): boolean {
    return true;
  }

  isInline(): boolean {
    return false;
  }
}

export class VideoBlockNode extends ElementNode {
  $config() {
    return this.config("ua-video", {
      extends: ElementNode,
      stateConfigs: [
        { flat: true, stateConfig: providerState },
        { flat: true, stateConfig: videoIdState },
        { flat: true, stateConfig: previewState },
      ],
    });
  }

  createDOM(): HTMLElement {
    const figure = document.createElement("figure");
    figure.className = "ua-video uad-video";
    figure.contentEditable = "false";
    paintVideo(figure, this);
    return figure;
  }

  updateDOM(prev: this, dom: HTMLElement): boolean {
    const memory = videoMemory.get(this.getKey());
    const expected = memory ? embedPreview(memory.provider, memory.id) : "";
    const current = dom.querySelector("iframe")?.getAttribute("src") ?? "";
    const needsFrame = playingVideo.has(this.getKey()) && expected !== "" && current !== expected;
    if (videoChanged(prev, this) || needsFrame) paintVideo(dom, this);
    return false;
  }

  canBeEmpty(): boolean {
    return true;
  }

  isInline(): boolean {
    return false;
  }
}

export class TocBlockNode extends ElementNode {
  $config() {
    return this.config("ua-toc", {
      extends: ElementNode,
      stateConfigs: [{ flat: true, stateConfig: headingsState }],
    });
  }

  createDOM(): HTMLElement {
    const nav = document.createElement("nav");
    nav.className = "ua-toc";
    nav.contentEditable = "false";
    paintToc(nav, this);
    return nav;
  }

  updateDOM(prev: this, dom: HTMLElement): boolean {
    const before = $getState(prev, headingsState, NODE_STATE_DIRECT);
    const after = $getState(this, headingsState, NODE_STATE_DIRECT);
    if (JSON.stringify(before) !== JSON.stringify(after)) paintToc(dom, this);
    return false;
  }

  canBeEmpty(): boolean {
    return true;
  }

  isInline(): boolean {
    return false;
  }
}

export function createDocumentEditor(extra: Klass<LexicalNode>[] = []): LexicalEditor {
  return createEditor({
    namespace: "ua-document",
    nodes: [HeadingNode, QuoteNode, ImageBlockNode, VideoBlockNode, TocBlockNode, ...extra],
    onError(error: Error) {
      throw error;
    },
  });
}

export function loadBlocks(editor: LexicalEditor, blocks: Block[]): LoadResult {
  for (const block of blocks) {
    const code = blockError(block);
    if (code) return { ok: false, code };
  }
  const orders = new Map<string, string[]>();
  markOrders.set(editor, orders);
  editor.update(() => {
    const root = $getRoot();
    for (const child of root.getChildren()) child.remove();
    for (const block of blocks) {
      if (block.type === "paragraph") {
        const paragraph = $createParagraphNode();
        const text = $createTextNode(block.text);
        let format = 0;
        if (block.marks.includes("bold")) format |= IS_BOLD;
        if (block.marks.includes("italic")) format |= IS_ITALIC;
        text.setFormat(format);
        paragraph.append(text);
        root.append(paragraph);
        orders.set(paragraph.getKey(), block.marks.slice());
      } else if (block.type === "heading") {
        const tag = block.level === 1 ? "h1" : block.level === 2 ? "h2" : "h3";
        const heading = $createHeadingNode(tag);
        heading.append($createTextNode(block.text));
        root.append(heading);
      } else if (block.type === "quote") {
        const quote = $createQuoteNode();
        quote.append($createTextNode(block.text));
        root.append(quote);
      } else if (block.type === "toc") {
        root.append(new TocBlockNode());
      } else if (block.type === "image") {
        const image = new ImageBlockNode();
        $setState(image, mediaIdState, block.media_id);
        $setState(image, presetState, block.preset);
        $setState(image, layoutState, block.layout);
        $setState(image, widthState, block.width_pct);
        root.append(image);
      } else {
        const video = new VideoBlockNode();
        $setState(video, providerState, block.provider);
        $setState(video, videoIdState, block.id);
        root.append(video);
      }
    }
  }, { discrete: true, skipTransforms: true, tag: "ua-load" });
  return { ok: true };
}

export function readBlocks(editor: LexicalEditor): ReadResult {
  let result: ReadResult = { ok: true, blocks: [] };
  editor.getEditorState().read(() => {
    const blocks: Block[] = [];
    for (const child of $getRoot().getChildren()) {
      const read = readNode(editor, child);
      if (!read.ok) {
        result = read;
        return;
      }
      blocks.push(...read.blocks);
    }
    result = { ok: true, blocks };
  });
  return result;
}

export function registerDocumentCommands(editor: LexicalEditor): () => void {
  activeEditor = editor;
  const removePaste = editor.registerCommand(PASTE_COMMAND, (event) => {
    if (!(event instanceof ClipboardEvent)) return false;
    event.preventDefault();
    const html = event.clipboardData?.getData("text/html") ?? "";
    const text = event.clipboardData?.getData("text/plain") ?? "";
    const blocks = html ? sanitizeClipboard(html) : plainTextBlocks(text);
    insertBlocks(editor, blocks);
    return true;
  }, COMMAND_PRIORITY_CRITICAL);
  const removeKeys = editor.registerCommand(KEY_DOWN_COMMAND, (event) => {
    if (!(event.ctrlKey || event.metaKey) || event.altKey) return false;
    const key = event.key.toLowerCase();
    if (key !== "b" && key !== "i") return false;
    event.preventDefault();
    toggleMark(editor, key === "b" ? "bold" : "italic");
    return true;
  }, COMMAND_PRIORITY_CRITICAL);
  return () => {
    removePaste();
    removeKeys();
  };
}

export function insertBlocks(editor: LexicalEditor, blocks: Block[]): void {
  if (blocks.length === 0 || blocks.some((block) => blockError(block) !== null)) return;
  editor.update(() => {
    const root = $getRoot();
    const selection = $getSelection();
    if ($isRangeSelection(selection)) {
      const top = selection.anchor.getNode().getTopLevelElement();
      if (top && top.getTextContent() === "" && blocks[0]) {
        top.replace(nodeFor(editor, blocks[0]));
        for (const block of blocks.slice(1)) root.append(nodeFor(editor, block));
        return;
      }
    }
    for (const block of blocks) root.append(nodeFor(editor, block));
  });
}

export function toggleMark(editor: LexicalEditor, mark: "bold" | "italic"): void {
  editor.update(() => {
    const selection = $getSelection();
    if (!$isRangeSelection(selection)) return;
    const block = selection.anchor.getNode().getTopLevelElement();
    if (!$isParagraphNode(block)) return;
    const flag = mark === "bold" ? IS_BOLD : IS_ITALIC;
    const texts = block.getAllTextNodes();
    const enable = texts.some((text) => (text.getFormat() & flag) === 0);
    for (const text of texts) {
      const has = (text.getFormat() & flag) !== 0;
      if (enable && !has) text.setFormat(text.getFormat() | flag);
      if (!enable && has) text.setFormat(text.getFormat() & ~flag);
    }
    const orders = markOrders.get(editor) ?? new Map<string, string[]>();
    markOrders.set(editor, orders);
    const previous = orders.get(block.getKey()) ?? [];
    const next = previous.filter((item) => item !== mark);
    if (enable) next.push(mark);
    orders.set(block.getKey(), next);
  });
}

export function applyBlock(editor: LexicalEditor, kind: "paragraph" | "h1" | "h2" | "h3" | "quote"): void {
  editor.focus();
  editor.update(() => {
    let selection = $getSelection();
    if (!$isRangeSelection(selection)) {
      $getRoot().selectEnd();
      selection = $getSelection();
    }
    if (!$isRangeSelection(selection)) return;
    if (kind === "paragraph") $setBlocksType(selection, () => $createParagraphNode());
    else if (kind === "quote") $setBlocksType(selection, () => $createQuoteNode());
    else $setBlocksType(selection, () => $createHeadingNode(kind));
  });
}

export function insertAtomic(editor: LexicalEditor, kind: "toc" | "image" | "video"): void {
  editor.update(() => {
    const root = $getRoot();
    if (kind === "toc") root.append(new TocBlockNode());
    else if (kind === "image") {
      const image = new ImageBlockNode();
      $setState(image, presetState, "content");
      $setState(image, layoutState, "center");
      $setState(image, widthState, 50);
      root.append(image);
    } else {
      const video = new VideoBlockNode();
      $setState(video, providerState, "youtube");
      root.append(video);
    }
  });
}

export function setMediaLibrary(ids: string[]): void {
  mediaLibrary = ids.slice();
  const root = activeEditor?.getRootElement();
  if (!root) return;
  for (const select of root.querySelectorAll("select[data-ua='media']")) {
    if (select instanceof HTMLSelectElement) fillMediaSelect(select, select.value);
  }
}

export function useLatestMedia(editor: LexicalEditor): boolean {
  const id = mediaLibrary[0];
  if (!id) return false;
  let applied = false;
  editor.update(() => {
    const images = $getRoot().getChildren().filter((node) => node.getType() === "ua-image");
    const image = images[images.length - 1];
    if (!image) return;
    $setState(image, mediaIdState, id);
    applied = true;
  });
  return applied;
}

export function applyServerHtml(editor: LexicalEditor, html: string): void {
  const parsed = new DOMParser().parseFromString(html, "text/html");
  const items: TocItem[] = [];
  for (const anchor of parsed.querySelectorAll("nav.toc a")) {
    const href = anchor.getAttribute("href") ?? "";
    const text = anchor.textContent ?? "";
    if (href.startsWith("#h-")) items.push({ href, text });
  }
  const sources: string[] = [];
  for (const node of parsed.querySelectorAll("[data-src], iframe")) {
    const src = node.getAttribute("data-src") ?? node.getAttribute("src") ?? "";
    if (KNOWN_HOSTS.some((host) => src.startsWith(host))) sources.push(src);
  }
  editor.update(() => {
    let videoIndex = 0;
    for (const child of $getRoot().getChildren()) {
      if (child.getType() === "ua-toc") $setState(child, headingsState, items);
      if (child.getType() === "ua-video") {
        $setState(child, previewState, sources[videoIndex] ?? "");
        videoIndex += 1;
      }
    }
  }, { tag: "ua-preview" });
}

export function bindActiveEditor(editor: LexicalEditor | null): void {
  activeEditor = editor;
}

function nodeFor(editor: LexicalEditor, block: Block): LexicalNode {
  if (block.type === "paragraph") {
    const paragraph = $createParagraphNode();
    const text = $createTextNode(block.text);
    let format = 0;
    if (block.marks.includes("bold")) format |= IS_BOLD;
    if (block.marks.includes("italic")) format |= IS_ITALIC;
    text.setFormat(format);
    paragraph.append(text);
    const orders = markOrders.get(editor) ?? new Map<string, string[]>();
    markOrders.set(editor, orders);
    orders.set(paragraph.getKey(), block.marks.slice());
    return paragraph;
  }
  if (block.type === "heading") {
    const tag = block.level === 1 ? "h1" : block.level === 2 ? "h2" : "h3";
    const heading = $createHeadingNode(tag);
    heading.append($createTextNode(block.text));
    return heading;
  }
  if (block.type === "quote") {
    const quote = $createQuoteNode();
    quote.append($createTextNode(block.text));
    return quote;
  }
  if (block.type === "toc") return new TocBlockNode();
  if (block.type === "image") {
    const image = new ImageBlockNode();
    $setState(image, mediaIdState, block.media_id);
    $setState(image, presetState, block.preset);
    $setState(image, layoutState, block.layout);
    $setState(image, widthState, block.width_pct);
    return image;
  }
  const video = new VideoBlockNode();
  $setState(video, providerState, block.provider);
  $setState(video, videoIdState, block.id);
  return video;
}

function readNode(editor: LexicalEditor, node: LexicalNode): { ok: true; blocks: Block[] } | { ok: false; code: string } {
  if ($isParagraphNode(node)) return readParagraph(editor, node);
  if ($isHeadingNode(node)) {
    const level = Number(node.getTag().slice(1));
    if (![1, 2, 3].includes(level)) return { ok: false, code: "invalid_payload" };
    if (!plainText(node)) return { ok: false, code: "invalid_mark" };
    return { ok: true, blocks: [{ type: "heading", level, text: node.getTextContent() }] };
  }
  if ($isQuoteNode(node)) {
    if (!plainText(node)) return { ok: false, code: "invalid_mark" };
    return { ok: true, blocks: [{ type: "quote", text: node.getTextContent() }] };
  }
  if (node.getType() === "ua-toc") return { ok: true, blocks: [{ type: "toc" }] };
  if (node.getType() === "ua-image") {
    const mediaId = $getState(node, mediaIdState);
    const preset = $getState(node, presetState);
    const layout = $getState(node, layoutState);
    const width = $getState(node, widthState);
    if (!PRESETS.includes(preset) || !LAYOUTS.includes(layout) || !WIDTHS.includes(width)) {
      return { ok: false, code: "invalid_payload" };
    }
    return { ok: true, blocks: [{ type: "image", media_id: mediaId, preset, layout, width_pct: width }] };
  }
  if (node.getType() === "ua-video") {
    const provider = $getState(node, providerState);
    const id = $getState(node, videoIdState);
    if (!PROVIDERS.includes(provider)) return { ok: false, code: "unknown_embed_provider" };
    return { ok: true, blocks: [{ type: "video", provider, id }] };
  }
  return { ok: false, code: "unknown_block" };
}

function readParagraph(editor: LexicalEditor, node: ElementNode): { ok: true; blocks: Block[] } | { ok: false; code: string } {
  const parts: { text: string; marks: string[] }[] = [];
  for (const child of node.getChildren()) {
    if ($isLineBreakNode(child)) {
      const last = parts[parts.length - 1];
      if (last) last.text += "\n";
      else parts.push({ text: "\n", marks: [] });
      continue;
    }
    if (!$isTextNode(child)) return { ok: false, code: "unknown_block" };
    if ((child.getFormat() & ~ALLOWED_FORMAT) !== 0) return { ok: false, code: "invalid_mark" };
    const marks = marksFor(editor, node.getKey(), child.getFormat());
    const last = parts[parts.length - 1];
    if (last && same(last.marks, marks)) last.text += child.getTextContent();
    else parts.push({ text: child.getTextContent(), marks });
  }
  if (parts.length === 0) {
    return { ok: true, blocks: [{ type: "paragraph", text: "", marks: storedMarks(editor, node.getKey(), 0) }] };
  }
  return { ok: true, blocks: parts.map((part) => ({ type: "paragraph", text: part.text, marks: part.marks })) };
}

function marksFor(editor: LexicalEditor, key: NodeKey, format: number): string[] {
  return storedMarks(editor, key, format);
}

function storedMarks(editor: LexicalEditor, key: string, format: number): string[] {
  const present: string[] = [];
  if ((format & IS_BOLD) !== 0) present.push("bold");
  if ((format & IS_ITALIC) !== 0) present.push("italic");
  const stored = markOrders.get(editor)?.get(key);
  if (!stored) return present;
  const kept = stored.filter((mark) => present.includes(mark));
  for (const mark of present) if (!kept.includes(mark)) kept.push(mark);
  return kept;
}

function plainText(node: ElementNode): boolean {
  for (const child of node.getChildren()) {
    if ($isLineBreakNode(child)) continue;
    if (!$isTextNode(child)) return false;
    if (child.getFormat() !== 0) return false;
  }
  return true;
}

function same(left: string[], right: string[]): boolean {
  return left.length === right.length && left.every((mark, index) => mark === right[index]);
}

function imageChanged(prev: ImageBlockNode, next: ImageBlockNode): boolean {
  return $getState(prev, mediaIdState, NODE_STATE_DIRECT) !== $getState(next, mediaIdState, NODE_STATE_DIRECT)
    || $getState(prev, presetState, NODE_STATE_DIRECT) !== $getState(next, presetState, NODE_STATE_DIRECT)
    || $getState(prev, layoutState, NODE_STATE_DIRECT) !== $getState(next, layoutState, NODE_STATE_DIRECT)
    || $getState(prev, widthState, NODE_STATE_DIRECT) !== $getState(next, widthState, NODE_STATE_DIRECT)
    || $getState(prev, captionState, NODE_STATE_DIRECT) !== $getState(next, captionState, NODE_STATE_DIRECT);
}

function videoChanged(prev: VideoBlockNode, next: VideoBlockNode): boolean {
  return $getState(prev, providerState, NODE_STATE_DIRECT) !== $getState(next, providerState, NODE_STATE_DIRECT)
    || $getState(prev, videoIdState, NODE_STATE_DIRECT) !== $getState(next, videoIdState, NODE_STATE_DIRECT)
    || $getState(prev, previewState, NODE_STATE_DIRECT) !== $getState(next, previewState, NODE_STATE_DIRECT);
}

const PRESET_LABEL: Record<string, string> = { thumb: t("ed.small"), content: t("media.preset.content"), full: t("media.preset.hero") };
const LAYOUT_LABEL: Record<string, string> = { left: t("media.left"), center: t("ed.center"), right: t("ed.right"), full: t("ed.full-width") };
const PROVIDER_LABEL: Record<string, string> = { youtube: "YouTube", vk: "VK", rutube: "Rutube" };

function paintImage(figure: HTMLElement, node: ImageBlockNode): void {
  const key = node.getKey();
  figure.replaceChildren();
  const preset = $getState(node, presetState) || "content";
  const layout = $getState(node, layoutState) || "center";
  const width = String($getState(node, widthState) || 100);
  const stage = document.createElement("div");
  stage.className = "uad-image__stage";
  stage.dataset.layout = layout;
  stage.dataset.width = width;
  const preview = document.createElement("img");
  preview.className = "uad-image__preview";
  preview.decoding = "async";
  const mediaId = $getState(node, mediaIdState);
  if (mediaId) preview.src = `/api/media/${mediaId}`;
  else preview.hidden = true;
  stage.append(preview);
  const media = document.createElement("select");
  media.className = "uad-keep";
  media.dataset.ua = "media";
  media.setAttribute("aria-label", t("media.title"));
  fillMediaSelect(media, mediaId);
  media.addEventListener("change", () => editKeyedNode(key, (latest) => { $setState(latest, mediaIdState, media.value); }));
  const presetSelect = choice(t("ed.preset"), PRESETS, preset, (value) => { if (PRESETS.includes(value)) editKeyedNode(key, (latest) => { $setState(latest, presetState, value); }); });
  const layoutSelect = choice(t("ed.alignment"), LAYOUTS, layout, (value) => {
    if (!LAYOUTS.includes(value)) return;
    stage.dataset.layout = value;
    editKeyedNode(key, (latest) => { $setState(latest, layoutState, value); });
  });
  const widthSelect = choice(t("media.width"), WIDTHS.map(String), width, (value) => {
    const next = Number(value);
    if (!WIDTHS.includes(next)) return;
    stage.dataset.width = value;
    editKeyedNode(key, (latest) => { $setState(latest, widthState, next); });
  });
  const alt = document.createElement("input");
  alt.setAttribute("aria-label", t("ed.photo-description"));
  alt.placeholder = t("ed.photo-description");
  alt.value = $getState(node, altState);
  preview.alt = alt.value;
  const hint = document.createElement("p");
  hint.className = "uad-alt-hint";
  hint.textContent = alt.value.trim() ? "" : t("ed.no-photo-description");
  alt.addEventListener("input", () => {
    preview.alt = alt.value;
    hint.textContent = alt.value.trim() ? "" : t("ed.no-photo-description");
    editKeyedNode(key, (latest) => { $setState(latest, altState, alt.value); });
  });
  figure.append(
    stage,
    segments(layoutSelect, LAYOUTS.map((value) => ({ value, label: LAYOUT_LABEL[value] || value }))),
    segments(widthSelect, WIDTHS.map((value) => ({ value: String(value), label: String(value) }))),
    segments(presetSelect, PRESETS.map((value) => ({ value, label: PRESET_LABEL[value] || value }))),
    alt,
    hint,
    media,
    presetSelect,
    layoutSelect,
    widthSelect,
    removeButton(key),
  );
  figure.dataset.width = width;
  figure.dataset.layout = layout;
}

function paintVideo(figure: HTMLElement, node: VideoBlockNode): void {
  const key = node.getKey();
  const memory = videoMemory.get(key);
  const provider = memory?.provider || $getState(node, providerState) || "";
  const id = memory?.id || $getState(node, videoIdState) || "";
  figure.dataset.mem = memory ? `${provider}:${id}` : `nomem:${key}:${videoMemory.size}`;
  const preview = $getState(node, previewState);
  const idValue = id;
  figure.replaceChildren();
  const providerSelect = choice(t("ed.provider"), PROVIDERS, provider, (value) => {
    if (!PROVIDERS.includes(value)) return;
    const current = videoMemory.get(key);
    videoMemory.set(key, { provider: value, id: current?.id || id });
    editKeyedNode(key, (latest) => { $setState(latest, providerState, value); });
  });
  providerSelect.className = "uad-keep";
  const input = document.createElement("input");
  input.dataset.ua = "video-id";
  input.setAttribute("aria-label", t("ed.video-id"));
  input.placeholder = t("ed.video-code");
  input.value = idValue;
  input.addEventListener("input", () => {
    const current = videoMemory.get(key);
    videoMemory.set(key, { provider: current?.provider || provider, id: input.value });
  });
  input.addEventListener("change", () => {
    editKeyedNode(key, (latest) => { $setState(latest, videoIdState, input.value); });
  });
  const frameBox = document.createElement("div");
  frameBox.className = "uad-video__frame";
  const name = document.createElement("p");
  name.className = "uad-video__name";
  name.textContent = PROVIDER_LABEL[provider] || t("ed.video");
  const play = document.createElement("button");
  play.type = "button";
  play.className = "uad-video__play";
  play.textContent = t("ed.play-video");
  const serverSrc = KNOWN_HOSTS.some((host) => preview.startsWith(host)) ? preview : "";
  const localSrc = embedPreview(provider, id);
  const painted = localSrc || serverSrc;
  play.dataset.src = painted;
  const srcNow = play.dataset.src || "";
  if (playingVideo.has(key) && srcNow && KNOWN_HOSTS.some((host) => srcNow.startsWith(host))) {
    const frame = document.createElement("iframe");
    frame.src = srcNow;
    frame.title = t("ed.video");
    frame.loading = "lazy";
    frame.referrerPolicy = "strict-origin";
    frame.setAttribute("allow", "fullscreen");
    frame.setAttribute("sandbox", "allow-scripts allow-same-origin allow-presentation");
    frameBox.append(frame);
  }
  frameBox.append(name, play);
  figure.append(frameBox, segments(providerSelect, PROVIDERS.map((value) => ({ value, label: PROVIDER_LABEL[value] || value }))), input, providerSelect, removeButton(key));
  play.addEventListener("pointerdown", (event) => {
    event.preventDefault();
    event.stopPropagation();
    playingVideo.add(key);
    const select = figure.querySelector("select");
    const input = figure.querySelector("input[data-ua='video-id']");
    const liveProvider = select instanceof HTMLSelectElement ? select.value : provider;
    const liveId = input instanceof HTMLInputElement ? input.value : id;
    const src = embedPreview(liveProvider, liveId) || srcNow;
    editKeyedNode(key, (latest) => {
      if (PROVIDERS.includes(liveProvider)) $setState(latest, providerState, liveProvider);
      if (liveId) $setState(latest, videoIdState, liveId);
      if (src) $setState(latest, previewState, src);
    });
  });
}

function paintToc(nav: HTMLElement, node: TocBlockNode): void {
  nav.replaceChildren();
  const items = $getState(node, headingsState, NODE_STATE_DIRECT);
  if (items.length === 0) {
    const empty = document.createElement("p");
    empty.textContent = t("ed.contents-appear-after-validation");
    nav.append(empty, removeButton(node.getKey()));
    return;
  }
  const list = document.createElement("ol");
  for (const item of items) {
    const row = document.createElement("li");
    const anchor = document.createElement("a");
    anchor.href = item.href;
    anchor.textContent = item.text;
    row.append(anchor);
    list.append(row);
  }
  nav.append(list, removeButton(node.getKey()));
}

const videoMemory = new Map<string, { provider: string; id: string }>();
const playingVideo = new Set<string>();

export function rememberVideo(key: string, provider: string, id: string): void {
  videoMemory.set(key, { provider, id });
}

function embedPreview(provider: string, id: string): string {
  if (/^[a-fA-F0-9]{32}$/.test(id) && (provider === "rutube" || provider === "")) return `https://rutube.ru/play/embed/${id}`;
  if (provider === "youtube" && /^[A-Za-z0-9_-]{11}$/.test(id)) return `https://www.youtube-nocookie.com/embed/${id}`;
  if (provider === "rutube" && /^[a-fA-F0-9]{32}$/.test(id)) return `https://rutube.ru/play/embed/${id}`;
  if ((provider === "vk" || provider === "") && /^-?\d+_\d+$/.test(id)) {
    const [oid, vid] = id.split("_");
    return `https://vk.com/video_ext.php?oid=${oid}&id=${vid}`;
  }
  if (/^[a-fA-F0-9]{32}$/.test(id)) return `https://rutube.ru/play/embed/${id}`;
  return "";
}

function segments(select: HTMLSelectElement, items: { value: string; label: string }[]): HTMLElement {
  const row = document.createElement("div");
  row.className = "uad-seg";
  row.setAttribute("role", "group");
  row.setAttribute("aria-label", select.getAttribute("aria-label") || "");
  for (const item of items) {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = item.label;
    button.setAttribute("aria-pressed", String(select.value === item.value));
    button.addEventListener("click", () => {
      select.value = item.value;
      select.dispatchEvent(new Event("change", { bubbles: true }));
      for (const peer of row.querySelectorAll("button")) peer.setAttribute("aria-pressed", String(peer === button));
    });
    row.append(button);
  }
  return row;
}

function choice(label: string, values: string[], current: string, onChange: (value: string) => void): HTMLSelectElement {
  const select = document.createElement("select");
  select.className = "uad-keep";
  select.setAttribute("aria-label", label);
  for (const value of values) {
    const option = document.createElement("option");
    option.value = value;
    option.textContent = value;
    if (value === current) option.selected = true;
    select.append(option);
  }
  select.addEventListener("change", () => onChange(select.value));
  return select;
}

function fillMediaSelect(select: HTMLSelectElement, selected: string): void {
  const value = selected || select.value;
  select.replaceChildren();
  const empty = document.createElement("option");
  empty.value = "";
  empty.textContent = t("ed.choose-media");
  select.append(empty);
  for (const id of mediaLibrary) {
    const option = document.createElement("option");
    option.value = id;
    option.textContent = id;
    select.append(option);
  }
  if (value && !mediaLibrary.includes(value)) {
    const option = document.createElement("option");
    option.value = value;
    option.textContent = value;
    select.append(option);
  }
  select.value = value;
}

function removeButton(key: NodeKey): HTMLButtonElement {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "quiet";
  button.textContent = t("staff.remove");
  button.addEventListener("click", () => {
    activeEditor?.update(() => { $getNodeByKey(key)?.remove(); });
  });
  return button;
}

export function editKeyedNode(key: NodeKey, apply: (node: LexicalNode) => void): void {
  activeEditor?.update(() => {
    const latest = $getNodeByKey(key);
    if (latest) apply(latest);
  }, { discrete: true });
}
