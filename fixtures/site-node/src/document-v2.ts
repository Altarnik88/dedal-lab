import { validateDocument, type DocImage, type DocResult } from "./document.ts";

export interface PlainMedia {
  media_id: string;
  kind: "gif" | "raster";
}

export type V2Result =
  | { ok: true; html: string; text: string; images: DocImage[]; plain: PlainMedia[]; value: unknown }
  | { ok: false; code: string; detail: string };

const STYLES = ["title", "section", "body", "small", "label", "digits"];
const TONES = ["ink", "muted", "brass", "night", "plate"];
const MAX_TEXT = 2000;
const MAX_TOTAL = 20_000;
const MAX_BYTES = 64_000;
const MAX_BLOCKS = 120;
const MAX_ALT = 160;

export function acceptDocument(value: unknown, allowV2: boolean): V2Result {
  if (isRecord(value) && value.schema === "document/v2") {
    if (!allowV2) return fail("invalid_payload", "document schema must be document/v1");
    return validateV2(value);
  }
  const checked = validateDocument(value);
  if (!checked.ok) return checked;
  return { ok: true, html: checked.html, text: checked.text, images: checked.images, plain: [], value };
}

export function projectDocument(value: unknown, allowV2: boolean): { ok: true; value: unknown } | { ok: false; code: string; detail: string } {
  if (!isRecord(value)) return fail("invalid_payload", "expected an object");
  if (value.schema === "document/v1") {
    const checked = validateDocument(value);
    if (!checked.ok) return checked;
    return { ok: true, value: allowV2 ? upgradeV1(value) : value };
  }
  if (value.schema === "document/v2") {
    const checked = validateV2(value);
    if (!checked.ok) return checked;
    if (allowV2) return { ok: true, value };
    return {
      ok: true,
      value: { schema: "document/v1", blocks: [{ type: "paragraph", text: "", marks: ["v2"] }] },
    };
  }
  return fail("invalid_payload", "document schema must be document/v1");
}

function upgradeV1(value: Record<string, unknown>): unknown {
  const blocks = Array.isArray(value.blocks) ? value.blocks : [];
  return {
    schema: "document/v2",
    blocks: blocks.map((block) => {
      if (!isRecord(block)) return block;
      if (block.type === "paragraph") {
        return { type: "paragraph", runs: [{ text: block.text, marks: block.marks }], style: "body", align: "start" };
      }
      if (block.type === "heading") {
        const level = block.level === 1 || block.level === 2 || block.level === 3 ? block.level : 1;
        return { type: "heading", level, runs: [{ text: block.text, marks: [] }], style: level === 1 ? "title" : "section", align: "start" };
      }
      if (block.type === "quote") {
        return { type: "quote", runs: [{ text: block.text, marks: [] }], style: "body", align: "start" };
      }
      if (block.type === "image") return { ...block, alt: typeof block.alt === "string" ? block.alt : "" };
      return block;
    }),
  };
}

function validateV2(value: unknown): V2Result {
  if (depth(value, 1) > 16) return fail("invalid_payload", "document nesting is too deep");
  if (Buffer.byteLength(JSON.stringify(value)) > MAX_BYTES) return fail("invalid_payload", "document is too large");
  if (!isRecord(value) || !sameKeys(value, ["schema", "blocks"], [])) return fail("invalid_payload", "unknown field");
  if (value.schema !== "document/v2") return fail("invalid_payload", "document schema must be document/v2");
  if (!Array.isArray(value.blocks)) return fail("invalid_payload", "blocks must be an array");
  const draft = { images: [] as DocImage[], plain: [] as PlainMedia[], text: [] as string[], total: 0, blocks: 0 };
  const checked = checkBlocks(value.blocks, draft, true);
  if (checked) return checked;
  if (draft.blocks > MAX_BLOCKS) return fail("invalid_payload", "too many blocks");
  if (draft.total > MAX_TOTAL) return fail("invalid_payload", "document text is too long");
  return {
    ok: true,
    html: `<article class="uad-article">${renderBlocks(value.blocks)}</article>`,
    text: draft.text.join("\n"),
    images: draft.images,
    plain: draft.plain,
    value,
  };
}

type Draft = { images: DocImage[]; plain: PlainMedia[]; text: string[]; total: number; blocks: number };

function checkBlocks(blocks: unknown[], draft: Draft, top: boolean): V2Result | null {
  for (const block of blocks) {
    const error = checkBlock(block, draft, top);
    if (error) return error;
  }
  return null;
}

function checkBlock(block: unknown, draft: Draft, top: boolean): V2Result | null {
  draft.blocks += 1;
  if (draft.blocks > MAX_BLOCKS) return fail("invalid_payload", "too many blocks");
  if (!isRecord(block) || typeof block.type !== "string") return fail("unknown_block", "block type is missing");
  if (block.type === "paragraph" || block.type === "quote") return checkText(block, draft);
  if (block.type === "heading") {
    if (!sameKeys(block, ["type", "level", "runs", "style", "align"], ["tone", "color"])) return fail("invalid_payload", "unknown field");
    if (block.level !== 1 && block.level !== 2 && block.level !== 3) return fail("invalid_payload", "heading level is not 1, 2, or 3");
    return look(block) ?? runs(block, draft);
  }
  if (block.type === "toc") return sameKeys(block, ["type"], []) ? null : fail("invalid_payload", "unknown field");
  if (block.type === "image") return checkImage(block, draft);
  if (block.type === "gallery") return checkGallery(block, draft);
  if (block.type === "animation") return checkAnimation(block, draft);
  if (block.type === "video") return checkVideo(block);
  if (block.type === "cta") return checkCta(block, draft);
  if (block.type === "table") return checkTable(block, draft);
  if (block.type === "section") {
    if (!top) return fail("invalid_payload", "section cannot contain a section");
    if (!sameKeys(block, ["type", "surface", "blocks"], [])) return fail("invalid_payload", "unknown field");
    if (block.surface !== "night" && block.surface !== "plate") return fail("invalid_payload", "surface is not in the allowlist");
    if (!Array.isArray(block.blocks)) return fail("invalid_payload", "expected an array");
    return checkBlocks(block.blocks, draft, false);
  }
  if (block.type === "composition") return checkComposition(block, draft, top);
  return fail("unknown_block", "block type is not in the allowlist");
}

function checkText(block: Record<string, unknown>, draft: Draft): V2Result | null {
  if (!sameKeys(block, ["type", "runs", "style", "align"], ["tone", "color"])) return fail("invalid_payload", "unknown field");
  return look(block) ?? runs(block, draft);
}

function look(block: Record<string, unknown>): V2Result | null {
  if (typeof block.style !== "string" || !STYLES.includes(block.style)) return fail("invalid_payload", "style is not in the allowlist");
  if (block.align !== "start" && block.align !== "center") return fail("invalid_payload", "align is not in the allowlist");
  return tonePair(block);
}

function tonePair(block: Record<string, unknown>): V2Result | null {
  const tone = block.tone;
  const color = block.color;
  if (tone === undefined) return color === undefined ? null : fail("invalid_payload", "color requires tone free");
  if (tone === "free") return typeof color === "string" && /^#[0-9a-fA-F]{6}$/.test(color) ? null : fail("invalid_payload", "color must be six hex digits");
  if (typeof tone === "string" && TONES.includes(tone)) return color === undefined ? null : fail("invalid_payload", "color requires tone free");
  return fail("invalid_payload", "tone is not in the allowlist");
}

function runs(block: Record<string, unknown>, draft: Draft): V2Result | null {
  if (!Array.isArray(block.runs)) return fail("invalid_payload", "expected an array");
  for (const run of block.runs) {
    if (!isRecord(run) || !sameKeys(run, ["text", "marks"], ["tone", "color"])) return fail("invalid_payload", "unknown field");
    const tone = tonePair(run);
    if (tone) return tone;
    if (typeof run.text !== "string") return fail("invalid_payload", "text must be a string");
    if ([...run.text].length > MAX_TEXT) return fail("invalid_payload", "a text block is too long");
    draft.total += [...run.text].length;
    if (run.text) draft.text.push(run.text);
    if (!Array.isArray(run.marks)) return fail("invalid_payload", "marks must be an array");
    const seen = new Set<string>();
    for (const mark of run.marks) {
      let name = "";
      if (typeof mark === "string") name = mark;
      else if (isRecord(mark)) {
        if (!sameKeys(mark, ["type", "href"], []) || mark.type !== "link" || typeof mark.href !== "string") {
          return fail("invalid_mark", "mark is not in the allowlist");
        }
        if (!ownPath(mark.href)) return fail("invalid_payload", "link href is not a site path");
        name = "link";
      } else return fail("invalid_mark", "a mark is not a string");
      if (!["bold", "italic", "mark", "link"].includes(name) || seen.has(name)) return fail("invalid_mark", "mark is not in the allowlist");
      seen.add(name);
    }
  }
  return null;
}

function ownPath(href: string): boolean {
  return href.length > 0 && !/[:\\<>]/.test(href) && !href.includes("//") && (
    href.startsWith("/catalog/") || href.startsWith("/product/") || href.startsWith("/journal/")
    || href === "/contacts" || href.startsWith("/contacts/") || href === "/delivery" || href.startsWith("/delivery/")
  );
}

function checkImage(block: Record<string, unknown>, draft: Draft): V2Result | null {
  if (!sameKeys(block, ["type", "media_id", "preset", "layout", "width_pct", "alt"], ["caption"])) return fail("invalid_payload", "unknown field");
  const id = mediaId(block);
  if (typeof id !== "string") return id;
  if (!["thumb", "content", "full"].includes(String(block.preset))) return fail("invalid_payload", "preset is not thumb, content, or full");
  if (!["left", "center", "right", "full"].includes(String(block.layout))) return fail("invalid_payload", "layout is not in the allowlist");
  if (![25, 50, 75, 100].includes(block.width_pct as number)) return fail("invalid_payload", "width_pct is not in the allowlist");
  const alt = readAlt(block);
  if (alt) return alt;
  const caption = readCaption(block, draft);
  if (caption) return caption;
  draft.images.push({ media_id: id, preset: String(block.preset) });
  return null;
}

function checkGallery(block: Record<string, unknown>, draft: Draft): V2Result | null {
  if (!sameKeys(block, ["type", "items"], ["columns"])) return fail("invalid_payload", "unknown field");
  if (block.columns !== undefined && block.columns !== 2 && block.columns !== 3) return fail("invalid_payload", "gallery columns are not 2 or 3");
  if (!Array.isArray(block.items) || block.items.length < 2 || block.items.length > 6) return fail("invalid_payload", "gallery must hold 2 to 6 photos");
  for (const photo of block.items) {
    if (!isRecord(photo) || !sameKeys(photo, ["media_id", "alt"], ["caption"])) return fail("invalid_payload", "unknown field");
    const id = mediaId(photo);
    if (typeof id !== "string") return id;
    const alt = readAlt(photo);
    if (alt) return alt;
    const caption = readCaption(photo, draft);
    if (caption) return caption;
    draft.images.push({ media_id: id, preset: "content" });
  }
  return null;
}

function checkAnimation(block: Record<string, unknown>, draft: Draft): V2Result | null {
  if (!sameKeys(block, ["type", "media_id", "poster_media_id", "alt", "width", "height"], ["caption"])) return fail("invalid_payload", "unknown field");
  const id = mediaId(block);
  if (typeof id !== "string") return id;
  if (typeof block.poster_media_id !== "string" || !/^[0-9a-zA-Z-]{1,80}$/.test(block.poster_media_id)) {
    return fail("invalid_media_ref", "media id is not a safe id");
  }
  const width = block.width;
  const height = block.height;
  if (typeof width !== "number" || typeof height !== "number" || width < 1 || height < 1 || Math.max(width, height) > 1080) {
    return fail("invalid_payload", "animation is larger than 1080 px");
  }
  const alt = readAlt(block);
  if (alt) return alt;
  const caption = readCaption(block, draft);
  if (caption) return caption;
  draft.plain.push({ media_id: id, kind: "gif" }, { media_id: block.poster_media_id, kind: "raster" });
  return null;
}

function checkVideo(block: Record<string, unknown>): V2Result | null {
  if (!sameKeys(block, ["type", "provider", "id"], [])) return fail("invalid_payload", "unknown field");
  if (typeof block.provider !== "string" || typeof block.id !== "string") return fail("invalid_payload", "embed fields are missing");
  if (!["youtube", "vk", "rutube"].includes(block.provider)) return fail("unknown_embed_provider", "provider is not in the allowlist");
  if (/javascript|[:/\\"'<>\s]/i.test(block.id)) return fail("invalid_embed_id", "embed id is not a provider id");
  const ok = block.provider === "youtube"
    ? /^[A-Za-z0-9_-]{11}$/.test(block.id)
    : block.provider === "rutube"
      ? /^[a-fA-F0-9]{32}$/.test(block.id)
      : /^-?\d+_\d+$/.test(block.id);
  return ok ? null : fail("invalid_embed_id", "embed id is not a provider id");
}

// English labels, then the Russian locale ones (escaped), same list as adapter-protocol.
const CTA_LABELS = [
  "Place an order",
  "Go to the catalog",
  "View product",
  "\u041e\u0441\u0442\u0430\u0432\u0438\u0442\u044c \u0437\u0430\u044f\u0432\u043a\u0443",
  "\u041f\u0435\u0440\u0435\u0439\u0442\u0438 \u0432 \u043a\u0430\u0442\u0430\u043b\u043e\u0433",
  "\u0421\u043c\u043e\u0442\u0440\u0435\u0442\u044c \u0442\u043e\u0432\u0430\u0440",
];

function checkCta(block: Record<string, unknown>, draft: Draft): V2Result | null {
  if (!sameKeys(block, ["type", "label", "href"], [])) return fail("invalid_payload", "unknown field");
  if (typeof block.label !== "string" || !CTA_LABELS.includes(block.label)) {
    return fail("invalid_payload", "cta label is not in the allowlist");
  }
  if (typeof block.href !== "string" || !ownPath(block.href)) return fail("invalid_payload", "link href is not a site path");
  draft.total += [...block.label].length;
  draft.text.push(block.label);
  return null;
}

function checkTable(block: Record<string, unknown>, draft: Draft): V2Result | null {
  if (!sameKeys(block, ["type", "rows"], [])) return fail("invalid_payload", "unknown field");
  if (!Array.isArray(block.rows) || block.rows.length < 1 || block.rows.length > 30) return fail("invalid_payload", "table must have 1 to 30 rows");
  let width = 0;
  for (const row of block.rows) {
    if (!Array.isArray(row) || row.length < 1 || row.length > 6) return fail("invalid_payload", "table must have 1 to 6 columns");
    if (!width) width = row.length;
    if (row.length !== width) return fail("invalid_payload", "table rows must be the same width");
    for (const cell of row) {
      if (typeof cell !== "string") return fail("invalid_payload", "a table cell must be text");
      if ([...cell].length > MAX_TEXT) return fail("invalid_payload", "a text block is too long");
      draft.total += [...cell].length;
      if (cell) draft.text.push(cell);
    }
  }
  return null;
}

function checkComposition(block: Record<string, unknown>, draft: Draft, top: boolean): V2Result | null {
  if (!top) return fail("invalid_payload", "composition cannot contain a composition");
  if (block.kind === "photo_text" || block.kind === "spread") {
    if (!sameKeys(block, ["type", "kind", "blocks"], [])) return fail("invalid_payload", "unknown field");
    if (!Array.isArray(block.blocks) || block.blocks.length === 0) return fail("invalid_payload", "composition has no blocks");
    for (const inner of block.blocks) {
      if (!isRecord(inner) || !["paragraph", "heading", "quote", "image"].includes(String(inner.type))) {
        return fail("invalid_payload", "composition block is not allowed");
      }
      const error = checkBlock(inner, draft, false);
      if (error) return error;
    }
    return null;
  }
  if (block.kind === "compare") {
    if (!sameKeys(block, ["type", "kind", "skus"], [])) return fail("invalid_payload", "unknown field");
    if (!Array.isArray(block.skus) || block.skus.length !== 2) return fail("invalid_payload", "compare needs two skus");
    for (const sku of block.skus) if (!skuOk(sku)) return fail("invalid_payload", "sku is not a catalog id");
    return null;
  }
  if (block.kind === "passport") {
    if (!sameKeys(block, ["type", "kind", "sku"], [])) return fail("invalid_payload", "unknown field");
    return skuOk(block.sku) ? null : fail("invalid_payload", "sku is not a catalog id");
  }
  return fail("unknown_block", "composition kind is not in the allowlist");
}

function skuOk(value: unknown): boolean {
  return typeof value === "string" && /^[0-9A-Za-z-]{1,16}$/.test(value);
}

function mediaId(block: Record<string, unknown>): string | V2Result {
  if (typeof block.media_id !== "string" || !/^[0-9a-zA-Z-]{1,80}$/.test(block.media_id)) {
    return fail("invalid_media_ref", "media id is not a safe id");
  }
  return block.media_id;
}

function readAlt(block: Record<string, unknown>): V2Result | null {
  if (typeof block.alt !== "string") return fail("invalid_payload", "alt must be a string");
  if ([...block.alt].length > MAX_ALT) return fail("invalid_payload", "alt is too long");
  return null;
}

function readCaption(block: Record<string, unknown>, draft: Draft): V2Result | null {
  if (block.caption === undefined) return null;
  if (typeof block.caption !== "string") return fail("invalid_payload", "caption must be a string");
  if ([...block.caption].length > MAX_TEXT) return fail("invalid_payload", "a text block is too long");
  draft.total += [...block.caption].length;
  if (block.caption) draft.text.push(block.caption);
  return null;
}

function renderBlocks(blocks: unknown[]): string {
  const headings = blocks.flatMap((block, index) => {
    if (!isRecord(block) || block.type !== "heading") return [];
    const text = Array.isArray(block.runs) ? block.runs.map((run) => (isRecord(run) ? String(run.text ?? "") : "")).join("") : "";
    return [[index, text] as const];
  });
  return blocks.map((block, index) => renderBlock(block, index, headings)).join("");
}

function renderBlock(block: unknown, index: number, headings: readonly (readonly [number, string])[] = []): string {
  if (!isRecord(block)) return "";
  if (block.type === "paragraph") return `<p${lookAttrs(block)}>${renderRuns(block)}</p>`;
  if (block.type === "heading") return `<h${block.level} id="h-${index}"${lookAttrs(block)}>${renderRuns(block)}</h${block.level}>`;
  if (block.type === "quote") return `<blockquote${lookAttrs(block)}>${renderRuns(block)}</blockquote>`;
  if (block.type === "toc") {
    return `<nav class="toc uad-toc"><ol>${headings.map(([headingIndex, text]) => `<li><a href="#h-${headingIndex}">${esc(text)}</a></li>`).join("")}</ol></nav>`;
  }
  if (block.type === "image") {
    return `<figure class="uad-image" data-layout="${block.layout}" data-preset="${block.preset}" data-width="${block.width_pct}"><img src="/v1/media/${block.media_id}/derivatives/${block.preset}" alt="${esc(String(block.alt ?? ""))}" loading="lazy" decoding="async">${caption(block)}</figure>`;
  }
  if (block.type === "gallery" && Array.isArray(block.items)) {
    const cols = block.columns === 3 ? 3 : 2;
    const items = block.items.map((photo) => {
      if (!isRecord(photo)) return "";
      return `<figure><img src="/v1/media/${photo.media_id}/derivatives/content" alt="${esc(String(photo.alt ?? ""))}" loading="lazy" decoding="async">${caption(photo)}</figure>`;
    }).join("");
    return `<div class="uad-gal" data-cols="${cols}" data-block="gallery">${items}</div>`;
  }
  if (block.type === "animation") {
    return `<figure class="uad-gif" data-block="gif" data-gif="/v1/media/${block.media_id}"><img src="/v1/media/${block.poster_media_id}" alt="${esc(String(block.alt ?? ""))}" width="${block.width}" height="${block.height}" decoding="async">${caption(block)}</figure>`;
  }
  if (block.type === "video") {
    const src = embed(String(block.provider), String(block.id));
    return `<div class="uad-video" data-block="video" data-provider="${block.provider}" data-id="${esc(String(block.id))}" data-src="${esc(src)}"><button type="button">Play video</button></div>`;
  }
  if (block.type === "cta") {
    const label = esc(String(block.label));
    return `<div class="uad-cta" data-block="cta"><p>${label}</p><a href="${esc(String(block.href))}">${label}</a></div>`;
  }
  if (block.type === "table" && Array.isArray(block.rows)) {
    const rows = block.rows.map((row) => `<tr>${Array.isArray(row) ? row.map((cell) => `<td>${esc(String(cell))}</td>`).join("") : ""}</tr>`).join("");
    return `<div class="uad-table" data-block="table"><table>${rows}</table></div>`;
  }
  if (block.type === "section" && Array.isArray(block.blocks)) {
    return `<section class="uad-section" data-surface="${block.surface}">${renderBlocks(block.blocks)}</section>`;
  }
  if (block.type === "composition") {
    if ((block.kind === "photo_text" || block.kind === "spread") && Array.isArray(block.blocks)) {
      const inner = renderBlocks(block.blocks);
      return block.kind === "spread"
        ? `<div class="uad-spread" data-block="spread" data-surface="night">${inner}</div>`
        : `<div class="uad-comp uad-comp-photo" data-block="photo-text">${inner}</div>`;
    }
    if (block.kind === "compare" && Array.isArray(block.skus)) {
      return `<div class="uad-compare" data-block="compare" data-skus="${esc(block.skus.join(","))}"></div>`;
    }
    if (block.kind === "passport") return `<div class="uad-pass" data-block="passport" data-sku="${esc(String(block.sku))}"></div>`;
  }
  return "";
}

function lookAttrs(block: Record<string, unknown>): string {
  let attrs = ` class="uad-style-${block.style}" data-align="${block.align}"`;
  if (typeof block.tone === "string") {
    attrs += ` data-tone="${block.tone}"`;
    if (block.tone === "free") attrs += ` style="--uad-free:${esc(String(block.color ?? ""))}"`;
  }
  return attrs;
}

function renderRuns(block: Record<string, unknown>): string {
  if (!Array.isArray(block.runs)) return "";
  return block.runs.map((run) => {
    if (!isRecord(run)) return "";
    let piece = esc(String(run.text ?? ""));
    const marks = Array.isArray(run.marks) ? run.marks : [];
    if (marks.includes("mark")) piece = `<span class="uad-mark">${piece}</span>`;
    if (marks.includes("italic")) piece = `<em>${piece}</em>`;
    if (marks.includes("bold")) piece = `<strong>${piece}</strong>`;
    const link = marks.find((mark) => isRecord(mark) && mark.type === "link");
    if (isRecord(link)) piece = `<a href="${esc(String(link.href))}">${piece}</a>`;
    if (run.tone === "free") piece = `<span data-tone="free" style="--uad-free:${esc(String(run.color ?? ""))}">${piece}</span>`;
    else if (typeof run.tone === "string") piece = `<span data-tone="${run.tone}">${piece}</span>`;
    return piece;
  }).join("");
}

function caption(block: Record<string, unknown>): string {
  return typeof block.caption === "string" && block.caption ? `<figcaption>${esc(block.caption)}</figcaption>` : "";
}

function embed(provider: string, id: string): string {
  if (provider === "youtube") return `https://www.youtube-nocookie.com/embed/${id}`;
  if (provider === "rutube") return `https://rutube.ru/play/embed/${id}`;
  const [oid, vid] = id.split("_");
  return `https://vk.com/video_ext.php?oid=${oid}&id=${vid}`;
}

function esc(text: string): string {
  return text.replace(/[&<>"']/g, (ch) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[ch] ?? ch);
}

function sameKeys(value: Record<string, unknown>, required: string[], optional: string[]): boolean {
  const keys = Object.keys(value);
  if (keys.some((key) => !required.includes(key) && !optional.includes(key))) return false;
  return required.every((key) => key in value);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function depth(value: unknown, level: number): number {
  if (Array.isArray(value)) return value.reduce<number>((max, item) => Math.max(max, depth(item, level + 1)), level);
  if (isRecord(value)) return Object.values(value).reduce<number>((max, item) => Math.max(max, depth(item, level + 1)), level);
  return level;
}

function fail(code: string, detail: string): V2Result {
  return { ok: false, code, detail };
}
