// Layout rules in the real editor (PLAN stage 1 evidence): split 6 -> 8 on item 03 at 1440 grows the photo,
// moves the info column right, pushes the specs down; item 09 and phone 390 stay as they were; a template
// type step reaches 03 and 09 but not 35 (another template).
// Needs a running stack (site-fixture + admin-bff + shell over https), described by a stack.json:
//   UA_STACK=<stack.json written by e2e/stack.mjs> node scripts/layout-evidence.mjs <out-dir>
import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { createRequire } from "node:module";
import os from "node:os";
import path from "node:path";
const require = createRequire(import.meta.url);
const { chromium } = require("playwright");

const stack = JSON.parse(readFileSync(process.env.UA_STACK ?? path.join(os.tmpdir(), "ua-e2e-stack", "stack.json"), "utf8"));
const out = process.argv[2] ?? "layout-evidence";
mkdirSync(out, { recursive: true });
const report = { steps: [], checks: [] };
const check = (name, ok, detail) => { report.checks.push({ name, ok, detail }); if (!ok) console.error("FAIL", name, JSON.stringify(detail)); };
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

const browser = await chromium.launch({ executablePath: process.env.CHROME });
const page = await browser.newPage({ ignoreHTTPSErrors: true, viewport: { width: 1600, height: 1000 } });
const errors = [];
page.on("pageerror", (e) => errors.push(String(e)));
page.on("console", (m) => { if (m.type() === "error") errors.push("console: " + m.text()); });

await page.goto(stack.origin, { waitUntil: "networkidle" });
await page.locator("input[name=actor]").fill("demo-owner");
await page.getByRole("button", { name: /Запросить код|Request code/ }).click();
await sleep(400);
await page.locator("input[name=code]").fill(readFileSync(stack.sink, "utf8").trim().split(" ").at(-1));
await page.getByRole("button", { name: /^(Войти|Sign in)$/ }).click();
const nav = page.getByRole("navigation").first();
await nav.waitFor();
spawnSync("psql", [stack.adminDb, "-c", "UPDATE sessions SET step_up_until = EXTRACT(EPOCH FROM NOW())::bigint + 600"], { stdio: "ignore" });
await page.getByRole("button", { name: /^(Редактор|Editor)/ }).first().click();

async function frame() {
  for (let i = 0; i < 100; i++) {
    for (const found of page.frames()) {
      if (found === page.mainFrame()) continue;
      try {
        // The live frame, not the "before" frame shown side by side.
        const owner = await found.frameElement();
        const live = await owner.evaluate((el) => el.classList.contains("ed-live-frame") && !el.classList.contains("ed-before-frame"));
        if (live && await found.evaluate(() => document.body?.dataset.edBridge === "1" && !!document.querySelector("[data-ua-node='pdp.hero']"))) return found;
      } catch { /* navigating */ }
    }
    await sleep(150);
  }
  throw new Error("preview frame with the bridge did not load");
}

async function measure() {
  const f = await frame();
  await f.evaluate(() => document.fonts.ready.then(() => true));
  return f.evaluate(() => {
    const box = (node) => { const el = document.querySelector(`[data-ua-node="${node}"]`); const r = el.getBoundingClientRect(); return { x: Math.round(r.x), y: Math.round(r.y + scrollY), w: Math.round(r.width), h: Math.round(r.height) }; };
    return { vw: document.documentElement.clientWidth, sku: document.getElementById("view-product")?.dataset.uaItem, template: document.getElementById("view-product")?.dataset.uaTemplate, gallery: box("pdp.gallery"), info: box("pdp.info"), title: box("pdp.title"), specs: box("pdp.specs"), titleFont: getComputedStyle(document.querySelector("[data-ua-node='pdp.title']")).fontSize, titleVar: getComputedStyle(document.querySelector("[data-ua-node='pdp.title']")).getPropertyValue("--ua-l-fs").trim() };
  });
}

async function settle(previous, key) {
  for (let i = 0; i < 40; i++) {
    const now = await measure();
    if (JSON.stringify(now[key]) !== JSON.stringify(previous[key])) { await sleep(300); return measure(); }
    await sleep(100);
  }
  return measure();
}

async function shot(name) {
  await sleep(400);
  await page.screenshot({ path: `${out}/${name}.png` });
  const f = await frame();
  const handle = await f.frameElement();
  await handle.screenshot({ path: `${out}/${name}-frame.png` });
  report.steps.push(name);
}

async function viewport(width) {
  const button = page.getByRole("button", { name: width === 390 ? /Телефон, 390|Phone, 390/ : /Монитор, 1440|Monitor, 1440/ });
  let reached = false;
  for (let attempt = 0; attempt < 4 && !reached; attempt++) {
    await button.click();
    for (let i = 0; i < 20 && !reached; i++) {
      const f = await frame();
      reached = (await f.evaluate(() => document.documentElement.clientWidth).catch(() => 0)) === width;
      if (!reached) await sleep(150);
    }
  }
  if (!reached) throw new Error(`preview did not reach ${width} px`);
  await sleep(500);
}

async function pickCard(name) {
  const choice = page.locator(".ed-picker-card", { hasText: name }).first();
  for (let i = 0; i < 3 && !(await choice.isVisible().catch(() => false)); i++) {
    await page.locator(".ed-picker-btn").click();
    await sleep(700);
  }
  await choice.click();
  await sleep(1200);
  await frame();
}

async function layoutTab(selector) {
  const f = await frame();
  await f.locator(selector).dispatchEvent("click");
  await sleep(500);
  await page.getByRole("button", { name: /^(Сетка|Layout)$/ }).click();
  await page.locator(".ed-ly").waitFor();
}

const flat = (b) => JSON.stringify({ x: b.x, w: b.w, h: b.h });
const server = () => page.evaluate(async () => (await fetch("/api/editor/layout")).json());

// 1. Item 03 at 1440: before.
await viewport(1440);
await pickCard("Acme Hand Blender 600 W");
const before03 = await measure();
await shot("1440-03-before");
await viewport(390);
const phoneBefore = await measure();
await shot("390-03-before");
await viewport(1440);
await pickCard("Acme Ultrasonic Humidifier");
const before09 = await measure();
await shot("1440-09-before");
await pickCard("Acme Earbuds Case Charger");
const before35 = await measure();

// 2. Photo of 03 at item scope: split 6 -> 8 with the stepper (two steps, one history step).
await pickCard("Acme Hand Blender 600 W");
await layoutTab("#pdpGallery");
await page.locator(".ed-ly-scope button", { hasText: /Товар|Item/ }).click();
await page.locator(".ed-ly").waitFor();
const plus = page.locator(".ed-ly-step").last();
await plus.click();
await plus.click();
const after03 = await settle(before03, "gallery");
await sleep(600);
const hint = await page.locator(".ed-ly-hint").textContent();
const fromLabel = await page.locator(".ed-ly-from").first().textContent();
await shot("1440-03-after-split8");
const state1 = await server();
check("server stored one item rule split 8", state1.rules.some((r) => r.node === "pdp.hero" && r.scope.level === "item" && r.scope.key === "03" && r.set.prop === "split" && r.set.value === 8), state1.rules);
check("stepper clicks are one history step", state1.history.undo === 1, state1.history);
check("photo grows at 1440", after03.gallery.w > before03.gallery.w + 100, { before: before03.gallery, after: after03.gallery });
check("info column moves right", after03.info.x > before03.info.x + 100, { before: before03.info, after: after03.info });
check("info column is 4 of 12", Math.abs(after03.info.w / (after03.gallery.w + after03.info.w + 24) - 4 / 12) < 0.03, after03);
check("specs move down", after03.specs.y > before03.specs.y, { before: before03.specs.y, after: after03.specs.y });
check("hint shows split and px in words (token is in the tooltip since R3)", /^Photo 8 of 12 columns · \d+ px$/.test(hint ?? ""), hint);
check("hint px is the measured photo width", (hint ?? "").includes(`${after03.gallery.w} px`), { hint, w: after03.gallery.w });
await viewport(390);
const phoneAfter = await measure();
await shot("390-03-after-split8");
check("phone 390 unchanged by a desktop split", phoneBefore.vw === 390 && flat(phoneAfter.gallery) === flat(phoneBefore.gallery) && flat(phoneAfter.info) === flat(phoneBefore.info), { phoneBefore, phoneAfter });
await viewport(1440);
await pickCard("Acme Ultrasonic Humidifier");
const after09 = await measure();
await shot("1440-09-after-split8-on-03");
check("item 09 unchanged by an item 03 rule", flat(after09.gallery) === flat(before09.gallery), { before09: before09.gallery, after09: after09.gallery });

// 3. Template scope: heading type step 5 for template goods reaches 03 and 09, not 35 (template accessory).
await layoutTab("#pdpTitle");
await page.locator(".ed-ly-scope button", { hasText: /Шаблон|Template/ }).click();
await page.locator(".ed-ly-steps button", { hasText: /^5$/ }).click();
const typed09 = await settle(after09, "titleFont");
await shot("1440-09-after-template-type5");
await pickCard("Acme Hand Blender 600 W");
const typed03 = await measure();
await shot("1440-03-after-template-type5");
await pickCard("Acme Earbuds Case Charger");
const typed35 = await measure();
await shot("1440-35-after-template-type5");
check("template type 5 reaches 09", typed09.titleVar.startsWith("clamp(28px,calc(22px + 1.8cqi)") && typed09.titleFont !== before09.titleFont, { before: before09.titleFont, after: typed09.titleFont, v: typed09.titleVar });
check("template type 5 reaches 03", typed03.titleVar === typed09.titleVar && typed03.titleFont === typed09.titleFont, { "03": typed03.titleFont, "09": typed09.titleFont });
// The selected heading also gets the unsaved View/Text preview of the old editor, so 35 is checked on the layout variable.
check("35 (template accessory) gets no layout rule", typed35.titleVar === "" && before35.titleVar === "" && flat(typed35.gallery) === flat(before35.gallery), { before: before35, after: typed35 });

// 3b. Template gap XL -> 2XL on 09: the photo/info gutter follows the space scale (32 px, then 48 px).
await pickCard("Acme Ultrasonic Humidifier");
const gutter = (m) => m.info.x - (m.gallery.x + m.gallery.w);
const gap0 = await measure();
await layoutTab("#view-product");
await page.locator(".ed-ly-scope button", { hasText: /Шаблон|Template/ }).click();
await page.locator(".ed-ly-steps button", { hasText: /^XL$/ }).click();
const gapXl = await settle(gap0, "info");
await sleep(900);
await page.locator(".ed-ly-steps button", { hasText: /^2XL$/ }).click();
const gap2xl = await settle(gapXl, "info");
await shot("1440-09-after-template-gap2xl");
check("gap XL -> 2XL is 32 -> 48 px", gutter(gap0) === 24 && gutter(gapXl) === 32 && gutter(gap2xl) === 48, { before: gutter(gap0), xl: gutter(gapXl), "2xl": gutter(gap2xl) });

// 4. Undo through the server: Ctrl+Z four times returns to the start (survives reload).
await pickCard("Acme Hand Blender 600 W");
for (let i = 0; i < 4; i++) {
  await page.keyboard.press("Control+z");
  await sleep(700);
}
await sleep(300);
await page.reload({ waitUntil: "networkidle" });
const state2 = await server();
check("four undos leave no rules, after reload", state2.rules.length === 0 && state2.history.redo === 4, state2);

const final = { report, measures: { before03, after03, phoneBefore, phoneAfter, before09, after09, before35, typed03, typed09, typed35, gap0, gapXl, gap2xl }, hint, fromLabel, errors };
writeFileSync(`${out}/layout-evidence.json`, JSON.stringify(final, null, 2));
const failed = report.checks.filter((c) => !c.ok).length;
console.log(JSON.stringify({ checks: report.checks.length, failed, hint, fromLabel, errors: errors.length }));
await browser.close();
process.exit(failed ? 1 : 0);
