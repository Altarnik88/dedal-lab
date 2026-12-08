export type Block =
  | { type: "paragraph"; text: string; marks: string[] }
  | { type: "heading"; level: number; text: string }
  | { type: "quote"; text: string }
  | { type: "toc" }
  | { type: "image"; media_id: string; preset: string; layout: string; width_pct: number }
  | { type: "video"; provider: string; id: string };

const TEXT = 3;
const ELEMENT = 1;
const DROP = new Set(["script", "style", "svg", "iframe", "object", "embed", "link", "meta", "noscript", "template", "math", "canvas", "form", "img", "video", "audio", "source", "track"]);

export function sanitizeClipboard(html: string): Block[] {
  const parsed = new DOMParser().parseFromString(html, "text/html");
  const blocks: Block[] = [];
  const loose: Run[] = [];
  for (const child of parsed.body.childNodes) walk(child, blocks, loose, false, false);
  pushRuns(blocks, loose);
  return blocks;
}

export function plainTextBlocks(text: string): Block[] {
  if (!text) return [];
  return text.split("\n").map((line) => ({ type: "paragraph" as const, text: line, marks: [] }));
}

type Run = { text: string; bold: boolean; italic: boolean };

function walk(node: Node, blocks: Block[], loose: Run[], bold: boolean, italic: boolean): void {
  if (node.nodeType === TEXT) {
    const text = node.textContent ?? "";
    if (text) loose.push({ text, bold, italic });
    return;
  }
  if (node.nodeType !== ELEMENT) return;
  const element = node as Element;
  const tag = element.tagName.toLowerCase();
  if (DROP.has(tag)) return;
  if (tag === "a" && unsafeHref(element.getAttribute("href"))) return;
  if (tag === "p" || tag === "h1" || tag === "h2" || tag === "h3" || tag === "blockquote") {
    pushRuns(blocks, loose);
    const runs = inlineRuns(element, false, false);
    if (tag === "h1" || tag === "h2" || tag === "h3") {
      blocks.push({ type: "heading", level: Number(tag.slice(1)), text: runs.map((run) => run.text).join("") });
      return;
    }
    if (tag === "blockquote") {
      blocks.push({ type: "quote", text: runs.map((run) => run.text).join("") });
      return;
    }
    pushRuns(blocks, runs);
    return;
  }
  const nextBold = bold || tag === "strong" || tag === "b";
  const nextItalic = italic || tag === "em" || tag === "i";
  if (tag === "br") {
    loose.push({ text: "\n", bold, italic });
    return;
  }
  for (const child of element.childNodes) walk(child, blocks, loose, nextBold, nextItalic);
}

function inlineRuns(element: Element, bold: boolean, italic: boolean): Run[] {
  const runs: Run[] = [];
  for (const child of element.childNodes) collectInline(child, runs, bold, italic);
  return runs;
}

function collectInline(node: Node, runs: Run[], bold: boolean, italic: boolean): void {
  if (node.nodeType === TEXT) {
    const text = node.textContent ?? "";
    if (text) runs.push({ text, bold, italic });
    return;
  }
  if (node.nodeType !== ELEMENT) return;
  const element = node as Element;
  const tag = element.tagName.toLowerCase();
  if (DROP.has(tag)) return;
  if (tag === "a" && unsafeHref(element.getAttribute("href"))) return;
  if (tag === "br") {
    runs.push({ text: "\n", bold, italic });
    return;
  }
  const nextBold = bold || tag === "strong" || tag === "b";
  const nextItalic = italic || tag === "em" || tag === "i";
  if (tag === "p" || tag === "h1" || tag === "h2" || tag === "h3" || tag === "blockquote") {
    for (const child of element.childNodes) collectInline(child, runs, nextBold, nextItalic);
    return;
  }
  for (const child of element.childNodes) collectInline(child, runs, nextBold, nextItalic);
}

function pushRuns(blocks: Block[], runs: Run[]): void {
  let current: { text: string; marks: string[] } | null = null;
  const flush = (): void => {
    if (!current) return;
    blocks.push({ type: "paragraph", text: current.text, marks: current.marks });
    current = null;
  };
  for (const run of runs) {
    const marks = runMarks(run);
    if (current && sameMarks(current.marks, marks)) current.text += run.text;
    else {
      flush();
      current = { text: run.text, marks };
    }
  }
  flush();
  runs.splice(0, runs.length);
}

function runMarks(run: Run): string[] {
  const marks: string[] = [];
  if (run.bold) marks.push("bold");
  if (run.italic) marks.push("italic");
  return marks;
}

function sameMarks(left: string[], right: string[]): boolean {
  return left.length === right.length && left.every((mark, index) => mark === right[index]);
}

function unsafeHref(value: string | null): boolean {
  if (!value) return false;
  const trimmed = value.replace(/[\u0000-\u0020]+/g, "").toLowerCase();
  return trimmed.startsWith("javascript:") || trimmed.startsWith("data:") || trimmed.startsWith("vbscript:");
}
