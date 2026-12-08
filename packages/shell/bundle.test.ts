import { gzipSync } from "node:zlib";
import { readFileSync, readdirSync, statSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";

const dist = path.resolve("dist");

describe("UA-P04 bundle", () => {
  it("ua2_p05_media_chunk_is_separate and ua3b_p09_editor_chunk_stays_within_120kb and ua4_p04_moderation_chunk_stays_within_40kb", () => {
    const assets = readdirSync(path.join(dist, "assets"));
    const pages = assets.filter((name) => name.includes("pages") && name.endsWith(".js"));
    const media = assets.filter((name) => name.includes("media") && name.endsWith(".js"));
    const document = assets.filter((name) => name.includes("document") && name.endsWith(".js"));
    // The article editor (Lexical) and the visual editor are separate lazy routes with their own budgets.
    const editor = assets.filter((name) => (name.includes("editor") || name.includes("lexical")) && !name.includes("visual-editor") && name.endsWith(".js"));
    const visual = assets.filter((name) => name.includes("visual-editor") && name.endsWith(".js"));
    const moderation = assets.filter((name) => name.includes("moderation") && name.endsWith(".js"));
    const staff = assets.filter((name) => name.includes("staff-auth") && name.endsWith(".js"));
    const products = assets.filter((name) => name.includes("products") && name.endsWith(".js"));
    const templates = assets.filter((name) => name.includes("templates") && name.endsWith(".js"));
    expect(pages.length).toBeGreaterThan(0);
    expect(media.length).toBeGreaterThan(0);
    expect(document.length).toBeGreaterThan(0);
    expect(editor.length).toBeGreaterThan(0);
    expect(moderation.length).toBeGreaterThan(0);
    expect(staff.length).toBeGreaterThan(0);
    expect(products.length).toBeGreaterThan(0);
    expect(templates.length).toBeGreaterThan(0);
    const html = readFileSync(path.join(dist, "index.html"), "utf8");
    const entryName = /assets\/(index-[^"]+\.js)/.exec(html)?.[1];
    expect(entryName).toBeTruthy();
    const entry = readFileSync(path.join(dist, "assets", entryName ?? ""), "utf8");
    expect(entry).not.toContain("UA_PAGES_CHUNK_SENTINEL");
    expect(entry).not.toContain("UA_MEDIA_CHUNK_SENTINEL");
    expect(entry).not.toContain("UA_DOCUMENT_CHUNK_SENTINEL");
    expect(entry).not.toContain("UA_EDITOR_CHUNK_SENTINEL");
    expect(entry).not.toContain("UA_MODERATION_CHUNK_SENTINEL");
    expect(entry).not.toContain("UA_STAFF_AUTH_CHUNK_SENTINEL");
    expect(entry).not.toContain("UA_PRODUCTS_CHUNK_SENTINEL");
    expect(entry).not.toContain("UA_TEMPLATES_CHUNK_SENTINEL");
    expect(html).not.toContain(pages[0] ?? "missing");
    expect(html).not.toContain(media[0] ?? "missing");
    expect(html).not.toContain(document[0] ?? "missing");
    expect(html).not.toContain(editor[0] ?? "missing");
    expect(html).not.toContain(moderation[0] ?? "missing");
    expect(html).not.toContain(staff[0] ?? "missing");
    expect(html).not.toContain(products[0] ?? "missing");
    expect(html).not.toContain(templates[0] ?? "missing");
    const mediaGzip = gzipSync(readFileSync(path.join(dist, "assets", media[0] ?? ""))).length;
    expect(mediaGzip).toBeLessThanOrEqual(40 * 1024);
    const documentGzip = gzipSync(readFileSync(path.join(dist, "assets", document[0] ?? ""))).length;
    expect(documentGzip).toBeLessThanOrEqual(50 * 1024);
    const documentSource = readFileSync(path.join(dist, "assets", document[0] ?? ""), "utf8");
    expect(documentSource).not.toContain("UA_EDITOR_CHUNK_SENTINEL");
    let editorGzip = 0;
    for (const name of editor) editorGzip += gzipSync(readFileSync(path.join(dist, "assets", name))).length;
    expect(editorGzip).toBeLessThanOrEqual(120 * 1024);
    expect(visual.length).toBeGreaterThan(0);
    let visualGzip = 0;
    for (const name of visual) visualGzip += gzipSync(readFileSync(path.join(dist, "assets", name))).length;
    expect(visualGzip).toBeLessThanOrEqual(40 * 1024);
    const moderationGzip = gzipSync(readFileSync(path.join(dist, "assets", moderation[0] ?? ""))).length;
    expect(moderationGzip).toBeLessThanOrEqual(40 * 1024);
    const staffGzip = gzipSync(readFileSync(path.join(dist, "assets", staff[0] ?? ""))).length;
    expect(staffGzip).toBeLessThanOrEqual(40 * 1024);
    let total = gzipSync(Buffer.from(html)).length;
    for (const name of assets) {
      if (!name.endsWith(".js") && !name.endsWith(".css")) continue;
      if (name.includes("pages") || name.includes("media") || name.includes("document") || name.includes("editor") || name.includes("lexical") || name.includes("moderation") || name.includes("staff-auth") || name.includes("products") || name.includes("templates")) continue;
      const file = path.join(dist, "assets", name);
      if (!statSync(file).isFile()) continue;
      total += gzipSync(readFileSync(file)).length;
    }
    expect(total).toBeLessThanOrEqual(150 * 1024);
  });
});
