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


/**
 * Navigation in the storefront-style header. Sections are top links (from 1100 px wide) or, on narrower
 * screens and for sections that have no top link, entries of the Menu drawer (a button .head-menu that
 * opens #site-menu, which holds #site-nav [data-nav=<key>]). Every helper takes the section key
 * ("pages", "media", "document", ...), so it does not depend on the label or the language.
 */
const menuButton = (page) => page.locator(".site-head .head-menu");
const menuOpen = async (page) => (await menuButton(page).getAttribute("aria-expanded")) === "true";

export async function openMenu(page) {
  if (!(await menuOpen(page))) {
    await menuButton(page).click();
    await page.locator("#site-menu #site-nav").waitFor({ state: "visible" });
  }
}

export async function closeMenu(page) {
  if (await menuOpen(page)) {
    await page.keyboard.press("Escape");
    await page.waitForTimeout(300);
  }
}

/** Wait until the signed-in shell is on screen. */
export async function waitForShell(page) {
  await menuButton(page).waitFor();
}

/** Open a section by its key: the top link when it is shown, otherwise through the Menu drawer. */
export async function openNav(page, key) {
  await waitForShell(page);
  const top = page.locator('.site-head .top-link[data-top="' + key + '"]');
  if (await top.isVisible().catch(() => false)) {
    await closeMenu(page);
    await top.click();
  } else {
    await openMenu(page);
    await page.locator('#site-nav [data-nav="' + key + '"]').click();
  }
  await page.waitForTimeout(500);
}

/** True when the signed-in user has this section in the navigation (top link or Menu drawer). */
export async function navHas(page, key) {
  await waitForShell(page);
  await openMenu(page);
  const n = await page.locator('#site-nav [data-nav="' + key + '"]').count();
  await closeMenu(page);
  return n > 0;
}

/** The Articles section opens on a list of articles. Start a new one when the editor is not open yet. */
export async function openNewArticle(page) {
  const surface = page.locator(".ua-surface");
  if (await surface.isVisible().catch(() => false)) return;
  await page.getByRole("button", { name: /^(Новая статья|New article)$/ }).click();
  await surface.waitFor();
}
