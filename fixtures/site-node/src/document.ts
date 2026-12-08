export interface DocImage {
  media_id: string;
  preset: string;
}

export type DocResult =
  | { ok: true; html: string; text: string; images: DocImage[] }
  | { ok: false; code: string; detail: string };

const MAX_BLOCKS = 40;
const MAX_TEXT = 2000;
const MAX_TEXT_TOTAL = 20_000;
const MAX_BYTES = 24_000;
const MAX_DEPTH = 8;

export function validateDocument(value: unknown): DocResult {
  if (depth(value, 1) > MAX_DEPTH) return fail("invalid_payload", "document nesting is too deep");
  if (Buffer.byteLength(JSON.stringify(value)) > MAX_BYTES) return fail("invalid_payload", "document is too large");
  if (!isRecord(value)) return fail("invalid_payload", "expected an object");
  if (!sameKeys(value, ["schema", "blocks"])) return fail("invalid_payload", "unknown field");
  if (value.schema !== "document/v1") return fail("invalid_payload", "document schema must be document/v1");
  if (!Array.isArray(value.blocks)) return fail("invalid_payload", "blocks must be an array");
  if (value.blocks.length > MAX_BLOCKS) return fail("invalid_payload", "too many blocks");
  let total = 0;
  const images: DocImage[] = [];
  const headings: { index: number; text: string }[] = [];
  for (const [index, block] of value.blocks.entries()) {
    if (!isRecord(block) || typeof block.type !== "string") return fail("unknown_block", "block type is missing");
    if (block.type === "paragraph") {
      if (!sameKeys(block, ["type", "text", "marks"])) return fail("invalid_payload", "unknown field");
      const text = readText(block);
      if (typeof text !== "string") return text;
      const marks = readMarks(block);
      if (!Array.isArray(marks)) return marks;
      total += [...text].length;
    } else if (block.type === "heading") {
      if (!sameKeys(block, ["type", "level", "text"])) return fail("invalid_payload", "unknown field");
      if (block.level !== 1 && block.level !== 2 && block.level !== 3) return fail("invalid_payload", "heading level is not 1, 2, or 3");
      const text = readText(block);
      if (typeof text !== "string") return text;
      total += [...text].length;
      headings.push({ index, text });
    } else if (block.type === "quote") {
      if (!sameKeys(block, ["type", "text"])) return fail("invalid_payload", "unknown field");
      const text = readText(block);
      if (typeof text !== "string") return text;
      total += [...text].length;
    } else if (block.type === "toc") {
      if (!sameKeys(block, ["type"])) return fail("invalid_payload", "unknown field");
    } else if (block.type === "image") {
      if (!sameKeys(block, ["type", "media_id", "preset", "layout", "width_pct"])) return fail("invalid_payload", "unknown field");
      if (typeof block.media_id !== "string" || !/^[0-9a-zA-Z-]{1,80}$/.test(block.media_id)) {
        return fail("invalid_media_ref", "media id is not a safe id");
      }
      if (block.preset !== "thumb" && block.preset !== "content" && block.preset !== "full") return fail("invalid_payload", "preset is not thumb, content, or full");
      if (block.layout !== "left" && block.layout !== "center" && block.layout !== "right" && block.layout !== "full") {
        return fail("invalid_payload", "layout is not in the allowlist");
      }
      if (block.width_pct !== 25 && block.width_pct !== 50 && block.width_pct !== 75 && block.width_pct !== 100) {
        return fail("invalid_payload", "width_pct is not in the allowlist");
      }
      images.push({ media_id: block.media_id, preset: block.preset });
    } else if (block.type === "video") {
      if (!sameKeys(block, ["type", "provider", "id"])) return fail("invalid_payload", "unknown field");
      if (typeof block.provider !== "string" || typeof block.id !== "string") return fail("invalid_payload", "embed fields are missing");
      const embed = checkEmbed(block.provider, block.id);
      if (embed) return embed;
    } else {
      return fail("unknown_block", "block type is not in the allowlist");
    }
  }
  if (total > MAX_TEXT_TOTAL) return fail("invalid_payload", "document text is too long");
  const html = render(value.blocks, headings);
  const text = value.blocks.flatMap((block) => (isRecord(block) && typeof block.text === "string" ? [block.text] : [])).join("\n");
  return { ok: true, html, text, images };
}

export function embedSrc(provider: string, id: string): string | null {
  if (checkEmbed(provider, id)) return null;
  if (provider === "youtube") return `https://www.youtube-nocookie.com/embed/${id}`;
  if (provider === "rutube") return `https://rutube.ru/play/embed/${id}`;
  const [oid, vid] = id.split("_");
  return `https://vk.com/video_ext.php?oid=${oid}&id=${vid}`;
}

export const DOCUMENT_CSP = "default-src 'none'; img-src 'self'; style-src 'none'; script-src 'none'; frame-src https://www.youtube-nocookie.com https://vk.com https://rutube.ru";

function checkEmbed(provider: string, id: string): DocResult | null {
  if (provider !== "youtube" && provider !== "vk" && provider !== "rutube") {
    return fail("unknown_embed_provider", "provider is not in the allowlist");
  }
  if (unsafeId(id)) return fail("invalid_embed_id", "embed id is not a provider id");
  const ok = provider === "youtube"
    ? /^[A-Za-z0-9_-]{11}$/.test(id)
    : provider === "rutube"
      ? /^[a-fA-F0-9]{32}$/.test(id)
      : /^-?\d+_\d+$/.test(id);
  return ok ? null : fail("invalid_embed_id", "embed id is not a provider id");
}

function unsafeId(id: string): boolean {
  const lower = id.toLowerCase();
  return lower.includes("javascript") || /[:/\\"'\s<>]/.test(id);
}

function render(blocks: unknown[], headings: { index: number; text: string }[]): string {
  let html = "<article>";
  for (const [index, block] of blocks.entries()) {
    if (!isRecord(block)) continue;
    if (block.type === "paragraph" && typeof block.text === "string" && Array.isArray(block.marks)) {
      html += `<p>${inline(block.text, block.marks.filter((mark): mark is string => typeof mark === "string"))}</p>`;
    } else if (block.type === "heading" && typeof block.text === "string" && typeof block.level === "number") {
      html += `<h${block.level} id="h-${index}">${escapeText(block.text)}</h${block.level}>`;
    } else if (block.type === "quote" && typeof block.text === "string") {
      html += `<blockquote>${escapeText(block.text)}</blockquote>`;
    } else if (block.type === "toc") {
      html += `<nav class="toc"><ol>${headings.map((heading) => `<li><a href="#h-${heading.index}">${escapeText(heading.text)}</a></li>`).join("")}</ol></nav>`;
    } else if (block.type === "image") {
      html += `<figure data-layout="${block.layout}" data-preset="${block.preset}"><img src="/v1/media/${block.media_id}/derivatives/${block.preset}" alt="" width="${block.width_pct}%"></figure>`;
    } else if (block.type === "video" && typeof block.provider === "string" && typeof block.id === "string") {
      html += `<iframe src="${embedSrc(block.provider, block.id)}" title="video" loading="lazy" referrerpolicy="strict-origin" allow="fullscreen"></iframe>`;
    }
  }
  return `${html}</article>`;
}

function inline(text: string, marks: string[]): string {
  let html = escapeText(text);
  if (marks.includes("italic")) html = `<em>${html}</em>`;
  if (marks.includes("bold")) html = `<strong>${html}</strong>`;
  return html;
}

function escapeText(text: string): string {
  return text.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;").replaceAll('"', "&quot;").replaceAll("'", "&#39;");
}

function readText(block: Record<string, unknown>): string | DocResult {
  if (typeof block.text !== "string") return fail("invalid_payload", "text must be a string");
  if ([...block.text].length > MAX_TEXT) return fail("invalid_payload", "a text block is too long");
  return block.text;
}

function readMarks(block: Record<string, unknown>): string[] | DocResult {
  if (!Array.isArray(block.marks)) return fail("invalid_payload", "marks must be an array");
  const seen: string[] = [];
  for (const mark of block.marks) {
    if (typeof mark !== "string" || (mark !== "bold" && mark !== "italic") || seen.includes(mark)) {
      return fail("invalid_mark", "mark is not in the allowlist");
    }
    seen.push(mark);
  }
  return seen;
}

function sameKeys(value: Record<string, unknown>, allowed: string[]): boolean {
  return Object.keys(value).every((key) => allowed.includes(key)) && allowed.every((key) => key in value);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function depth(value: unknown, level: number): number {
  if (Array.isArray(value)) return value.reduce<number>((max, item) => Math.max(max, depth(item, level + 1)), level);
  if (isRecord(value)) return Object.values(value).reduce<number>((max, item) => Math.max(max, depth(item, level + 1)), level);
  return level;
}

function fail(code: string, detail: string): DocResult {
  return { ok: false, code, detail };
}
