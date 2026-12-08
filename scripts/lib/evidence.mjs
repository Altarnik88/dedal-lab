// SPDX-License-Identifier: Apache-2.0
// Shared setup for the browser scripts (ui, media, document, editor, moderation, staff-auth, audit-retry).
//
// Output never goes under docs/: screenshots and traces land in `artifacts/` (git-ignored) or the
// directory named by UA_ARTIFACTS_DIR. The UI language comes from UA_LOCALE ("en" by default, or "ru").
// Selectors are written once with the Russian dictionary text and translated through `tr()`,
// so one script run works for either locale.
import { mkdirSync, readFileSync } from "node:fs";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "..", "..");

export const LOCALE = (process.env.UA_LOCALE ?? "en").toLowerCase();
if (LOCALE !== "en" && LOCALE !== "ru") throw new Error(`UA_LOCALE must be "en" or "ru", got "${LOCALE}"`);

export function artifactsDir(...parts) {
  const base = process.env.UA_ARTIFACTS_DIR ? path.resolve(process.env.UA_ARTIFACTS_DIR) : path.join(root, "artifacts");
  const dir = path.join(base, ...parts);
  mkdirSync(dir, { recursive: true });
  return dir;
}

function readDictionary(file) {
  const out = new Map();
  const source = readFileSync(path.join(root, "packages/shell/src/locales", file), "utf8");
  for (const match of source.matchAll(/^\s*"([^"]+)":\s*"((?:[^"\\]|\\.)*)",?\s*$/gm)) {
    out.set(match[1], JSON.parse(`"${match[2]}"`));
  }
  return out;
}

const en = readDictionary("en.ts");
const ru = readDictionary("ru.ts");
const templates = [];
for (const [key, ruText] of ru) {
  const enText = en.get(key);
  if (enText === undefined) continue;
  const names = [];
  const pattern = ruText
    .replace(/[.*+?^$()|[\]\\]/g, "\\$&")
    .replace(/\{(\w+)\}/g, (_all, name) => {
      names.push(name);
      return "(.+?)";
    });
  templates.push({ ruText, enText, names, regex: new RegExp(`^${pattern}$`) });
}

/** Translate a Russian dictionary string to the active locale. Unknown text (typed data) passes through. */
export function tr(ruText) {
  if (LOCALE === "ru") return ruText;
  const exact = templates.find((entry) => entry.ruText === ruText);
  if (exact) return exact.enText;
  for (const entry of templates) {
    const hit = entry.names.length ? entry.regex.exec(ruText) : null;
    if (!hit) continue;
    return entry.enText.replace(/\{(\w+)\}/g, (all, name) => {
      const index = entry.names.indexOf(name);
      return index >= 0 ? hit[index + 1] : all;
    });
  }
  return ruText;
}

/** Init script body for Playwright: pins the UI locale before the page boots. */
export function pinLocale(page) {
  return page.addInitScript((locale) => localStorage.setItem("ua-locale", locale), LOCALE);
}
