// Shared helpers of the browser gates: stack description, sign in, navigation, axe.
// The gates need a running stack described by a stack.json (see stack.mjs):
//   { "origin": "https://127.0.0.1:8474", "sink": "<one-time code file>", "adminDb": "postgres://.../admin db" }
import { readFileSync, mkdirSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { createRequire } from "node:module";
import os from "node:os";
import path from "node:path";

const require = createRequire(import.meta.url);
export const { chromium } = require("playwright");
export const AXE = readFileSync(require.resolve("axe-core/axe.min.js"), "utf8");
export const STACK_FILE = process.env.UA_STACK ?? path.join(os.tmpdir(), "ua-e2e-stack", "stack.json");
export const stack = JSON.parse(readFileSync(STACK_FILE, "utf8"));
/** Set CHROME to a Chromium binary, or leave it unset to use the one `npx playwright install chromium` fetched. */
export const CHROME = process.env.CHROME || undefined;
export const OUT = process.env.OUT ?? path.join(path.dirname(new URL(import.meta.url).pathname), "out");
mkdirSync(OUT, { recursive: true });
export const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
export const psql = (sql) => spawnSync("psql", [stack.adminDb, "-tAc", sql], { encoding: "utf8" }).stdout.trim();
export const stepUp = (seconds = 7200) => psql(`UPDATE sessions SET step_up_until = EXTRACT(EPOCH FROM NOW())::bigint + ${seconds}`);

/** Sign in as the demo owner of the dev stack with a theme, a viewport and a locale. */
export async function signIn({ width = 1600, height = 1000, theme = "light", locale = "en" } = {}) {
  const browser = await chromium.launch({ executablePath: CHROME });
  const ctx = await browser.newContext({ ignoreHTTPSErrors: true, viewport: { width, height }, colorScheme: theme });
  await ctx.addInitScript(([t, l]) => { try { localStorage.setItem("ua-locale", l); localStorage.setItem("ua-theme", t); } catch {} }, [theme, locale]);
  const page = await ctx.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("console", (m) => { if (m.type() === "error") errors.push("console: " + m.text()); });
  await page.goto(stack.origin, { waitUntil: "networkidle" });
  await page.locator("input[name=actor]").fill(process.env.UA_ACTOR ?? "demo-owner");
  await page.getByRole("button", { name: /Запросить код|Request code/ }).click();
  await sleep(500);
  await page.locator("input[name=code]").fill(readFileSync(stack.sink, "utf8").trim().split(" ").at(-1));
  await page.getByRole("button", { name: /^(Войти|Sign in)$/ }).click();
  await page.locator(".site-head").waitFor(); await sleep(800);
  stepUp();
  return { browser, ctx, page, errors };
}

/** Open an admin screen by its key: the top link when it is shown, else through the menu. */
export async function go(page, key) {
  const top = page.locator(`.site-head .top-link[data-top=${key}]`);
  if (await top.isVisible().catch(() => false)) await top.click();
  else { await page.locator(".head-menu").click(); await sleep(400); await page.locator(`#site-nav [data-nav=${key}]`).click(); }
  await sleep(1200);
}

/** axe-core with the full rule set (experimental rules included). Returns "rule:count" strings. */
export async function axe(page, { include, skip = ["color-contrast-enhanced"] } = {}) {
  await page.addScriptTag({ content: AXE });
  return page.evaluate(async ({ inc, skip }) => {
    const rules = Object.fromEntries(window.axe.getRules().map((r) => [r.ruleId, { enabled: true }]));
    const r = await window.axe.run(inc ? { include: [inc] } : document, { rules });
    return r.violations.filter((v) => !skip.includes(v.id)).map((v) => `${v.id}:${v.nodes.length}`);
  }, { inc: include ?? null, skip });
}
