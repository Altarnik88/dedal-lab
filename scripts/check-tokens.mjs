// ART-L04, widened in R4-m-12: every shell CSS file (article, editor, journal, chrome, goods, theme)
// only uses defined --ua tokens, no raw hex colours and no raw z-index outside the layer tokens.
import { readFileSync, readdirSync } from "node:fs";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "..");
const dir = path.join(root, "packages/shell/src");
const files = readdirSync(dir, { recursive: true })
  .filter((name) => String(name).endsWith(".css"))
  .map((name) => path.join(dir, String(name)))
  .sort();
const sources = files.map((file) => ({ file, rel: path.relative(root, file), css: readFileSync(file, "utf8") }));
// Defined: declared anywhere in the shell CSS (tokens.css, plus component-local parameters).
const defined = new Set(sources.flatMap(({ css }) => [...css.matchAll(/(--ua-[a-z0-9-]+)\s*:/g)].map((match) => match[1])));
const report = {};
let uses = 0;
for (const { file, rel, css } of sources) {
  if (file.endsWith(path.join("theme", "tokens.css"))) continue;
  const used = [...css.matchAll(/var\((--ua-[a-z0-9-]+)\s*([,)])/g)];
  uses += used.length;
  // A parameter with a fallback (`var(--ua-wordmark-lines, 3)`) is set inline by the module that owns it.
  const missing = [...new Set(used.filter((match) => match[2] === ")" && !defined.has(match[1])).map((match) => match[1]))];
  const hex = css.split("\n").flatMap((line, index) => (/#[0-9a-fA-F]{3,8}\b/.test(line.replace(/url\([^)]*\)/g, "")) && !line.includes("ua-allow") ? [`${index + 1}`] : []));
  const zIndex = [...css.matchAll(/z-index:\s*([^;}]+)/g)].map((match) => match[1].trim()).filter((value) => value !== "auto" && !value.startsWith("var(--ua-layer-"));
  const absolute = rel.endsWith("article.css")
    ? [...css.matchAll(/([^{}]+)\{[^}]*position:\s*absolute/g)].map((match) => match[1].replace(/\s+/g, " ").trim()).filter((selector) => selector.includes(".uad-article") && !selector.includes("iframe"))
    : [];
  if (missing.length || hex.length || zIndex.length || absolute.length) report[rel] = { missing, hexLines: hex, zIndex, absolute };
}
if (Object.keys(report).length) {
  console.error(JSON.stringify(report, null, 2));
  process.exit(1);
}
console.log(`check-tokens 0 (${sources.length} files, ${defined.size} tokens, ${uses} uses)`);
