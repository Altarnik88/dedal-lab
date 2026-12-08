// Font flow end to end in the UI with a font that is NOT installed on this machine: upload (progress, duplicate message),
// own face drawn, Use for text, draft preview, publish, the Journal renders it, delete is refused while in use, then
// restore the default text font and delete with the confirm.
//   node e2e/wfa.mjs <light|dark> <width> "<Family name>" <path to its .ttf, .otf, .woff or .woff2>
// Pick an open-license family you do not have installed (the first row checks it with fc-list).
import { spawnSync } from "node:child_process";
import { signIn, go, axe, chromium, CHROME, stack, OUT, sleep } from "./lib.mjs";
const theme = process.argv[2] ?? "light";
const width = Number(process.argv[3] ?? 1440);
const tag = `${theme}-${width}-${(process.argv[4] ?? "Family").replace(/ /g, "")}`;
const stepUp = () => spawnSync("psql", [stack.adminDb, "-c", "UPDATE sessions SET step_up_until = EXTRACT(EPOCH FROM NOW())::bigint + 290"], { stdio: "ignore" });
const FAMILY = process.argv[4] ?? "Family";
const TTF = process.argv[5] ?? process.env.UA_TEST_FONT;
if (!TTF) { console.error("usage: node e2e/wfa.mjs <theme> <width> \"<Family>\" <font file>"); process.exit(2); }
const installed = spawnSync("fc-list", [], { encoding: "utf8" }).stdout.includes(FAMILY);
const rows = [];
const row = (step, ok, proof) => { rows.push({ step, ok, proof }); console.log(`${ok ? "ok  " : "FAIL"} ${step}: ${proof}`); };
const { browser, page, errors } = await signIn({ width, height: 900, theme });
const faceRes = [];
page.on("response", (r) => { if (/\/fonts\/u-/.test(r.url())) faceRes.push(`${r.status()} ${r.url().split("/fonts/")[1]}`); });
await go(page, "templates");
await page.locator(".subnav-tab", { hasText: "Design system" }).click();
await sleep(1200);
const shot = (name) => page.screenshot({ path: `${OUT}/WFA-${name}-${tag}.png`, fullPage: false });
const pridiRow = () => page.locator(".font-row", { has: page.locator("h3", { hasText: new RegExp(`^${FAMILY}$`) }) });
row("test font not installed on this machine", !installed, `fc-list has ${FAMILY}: ${installed}`);
// 1. Upload twice (n-2 dedupe).
// m-5: progress while the intake works; m-1: the same file again says so.
const progress = [];
for (let i = 0; i < 2; i++) {
  const t0 = Date.now();
  await page.locator(".font-upload input[type=file]").setInputFiles(TTF);
  await sleep(150);
  progress.push(await page.evaluate(() => ({ line: document.querySelector(".font-progress")?.textContent ?? "", busy: document.querySelector(".font-upload button")?.getAttribute("aria-busy") === "true" })));
  if (i === 0) await shot("0-progress");
  await page.waitForFunction(() => !document.querySelector(".font-progress"), null, { timeout: 60000 });
  console.log(`c-5 upload ${i + 1} of ${FAMILY} in the UI: ${Date.now() - t0} ms`);
  await pridiRow().waitFor({ timeout: 30000 }); await sleep(1200);
}
row("m-5 progress while checking", progress[0].busy && /Checking .*\.ttf/.test(progress[0].line), progress[0].line);
const info = await page.evaluate(() => document.querySelector(".font-info")?.textContent ?? "");
row("m-1 same file again says so", new RegExp(`${FAMILY} is already in the library`).test(info), info);
await page.locator(".font-upload").scrollIntoViewIfNeeded(); await shot("0b-duplicate");
const faces = await page.evaluate(async () => (await (await fetch("/api/fonts")).json()));
const list = Array.isArray(faces) ? faces : (faces.fonts ?? faces.families ?? []);
const pridi = list.find((f) => f.family === FAMILY);
row("upload x2 = one face (n-2)", pridi && (pridi.files ?? pridi.faces ?? []).length === 1, `${FAMILY} files: ${(pridi?.files ?? pridi?.faces ?? []).length}`);
await pridiRow().scrollIntoViewIfNeeded();
const own = await pridiRow().evaluate(async (el, fam) => { await document.fonts.ready; const h = el.querySelector("h3"); return { font: getComputedStyle(h).fontFamily, loaded: [...document.fonts].some((f) => f.family.replace(/['"]/g, "") === fam && f.status === "loaded"), lic: el.textContent.match(/License in the file: [^.]*?(?=Use|Delete|$)/)?.[0] ?? el.textContent.slice(0, 200), bold: [...el.querySelectorAll(".font-weight")].map((w) => w.textContent).join(" / ") }; }, FAMILY);
row("m-2 no-bold warning", /fake bold/.test(own.bold), own.bold);
row("sample drawn in its own face", new RegExp(`^['"]?${FAMILY}`).test(own.font) && own.loaded && faceRes.some((x) => /^200 u-/.test(x)), `h3 font ${own.font}; FontFace loaded ${own.loaded}; ${faceRes[0] ?? "no u- request"}`);
row("declared license shown (n-3)", /OFL-1\.1/.test(own.lic), own.lic.trim());
await shot("1-uploaded");
// 2. Use for text -> specimen preview + picker pressed, live Journal unchanged.
await pridiRow().getByRole("button", { name: "Use for text" }).click();
await sleep(1500);
const prev = await page.evaluate(() => ({ now: document.querySelector(".specimen-now")?.textContent, pressed: [...document.querySelectorAll(".font-choice-item[aria-pressed=true]")].map((b) => b.textContent), title: getComputedStyle(document.querySelector(".specimen h3, .specimen h2, .specimen [class*=title]") ?? document.body).fontFamily }));
row("Use for text -> draft preview", prev.now?.includes(FAMILY) && prev.pressed.some((x) => x.includes(FAMILY)), `${prev.now}; picker pressed ${prev.pressed.join("|")}; specimen font ${prev.title}`);
const blockedUi = await pridiRow().evaluate((el) => ({ del: [...el.querySelectorAll("button")].some((b) => b.textContent === "Delete"), note: el.textContent.includes("In use for text"), label: el.querySelector(".font-current")?.tagName ?? "", deadButton: [...el.querySelectorAll("button")].some((b) => b.textContent === "Text font") }));
row("WF-1 in-use 'Text font' is a status, not a button", blockedUi.label === "SPAN" && !blockedUi.deadButton, `label ${blockedUi.label}, button ${blockedUi.deadButton}`);
await pridiRow().scrollIntoViewIfNeeded(); await shot("2-use-for-text");
const del409 = await page.evaluate(async (id) => { const s = await (await fetch("/api/session?probe=1")).json(); const r = await fetch(`/api/fonts/${id}`, { method: "DELETE", headers: { "x-csrf-token": s.csrf_token, "idempotency-key": crypto.randomUUID(), "content-type": "application/json" }, body: "{}" }); return `${r.status} ${(await r.json().catch(() => ({}))).code ?? ""}`; }, pridi?.id);
row("delete blocked while in draft (n-6)", !blockedUi.del && blockedUi.note && /^409/.test(del409), `no Delete button, note shown: ${blockedUi.note}; API DELETE ${del409}`);
const site = await chromium.launch({ executablePath: CHROME });
const base = `http://${stack.fixtureAddr}`;
const p = await site.newPage({ viewport: { width, height: 900 }, colorScheme: theme });
const journalFont = async () => { await p.goto(`${base}/journal`, { waitUntil: "networkidle" }); const href = await p.evaluate(() => document.querySelector(".uj-index a")?.getAttribute("href")); const res = []; const on = (r) => { if (/\/fonts\/u-/.test(r.url())) res.push(`${r.status()} ${r.url().split("/fonts/")[1]}`); }; p.on("response", on); await p.goto(`${base}${href}`, { waitUntil: "networkidle" }); await sleep(800); p.off("response", on); return { ...(await p.evaluate(async (fam) => { await document.fonts.ready; return { stack: getComputedStyle(document.body).fontFamily, pridi: [...document.fonts].some((x) => x.family.replace(/['"]/g, "") === fam && x.status === "loaded") }; }, FAMILY)), res }; };
const before = await journalFont();
await p.screenshot({ path: `${OUT}/WFA-3-journal-before-${tag}.png` });
row("Journal unchanged before Publish", !before.stack.includes(FAMILY), before.stack);
// 3. Publish.
stepUp();
await page.getByRole("button", { name: "Publish", exact: true }).first().click();
await sleep(2500);
const after = await journalFont();
await p.screenshot({ path: `${OUT}/WFA-3-journal-published-${tag}.png` });
row("Publish -> Journal renders the font", new RegExp(`^['"]?${FAMILY}['"]?,\\s*['"]?Manrope`).test(after.stack) && after.pridi && after.res.some((x) => /^200 u-/.test(x)), `${after.stack}; loaded ${after.pridi}; ${after.res.join(",")}`);
// 4. Back to Manrope in the draft; live still uses the font -> delete refused inline.
await page.locator(".font-choice-item", { hasText: "Manrope" }).click();
await sleep(1500);
await pridiRow().getByRole("button", { name: "Delete", exact: true }).click(); await sleep(400);
await pridiRow().locator("button.danger").click(); await sleep(1500);
const live409 = await pridiRow().evaluate((el) => (el.querySelector("[role=alert], .font-note")?.textContent ?? "") + (el.querySelector("button.danger") ? " [confirm still open]" : ""));
await pridiRow().scrollIntoViewIfNeeded(); await shot("4-delete-blocked-live");
row("delete blocked while live (409 inline)", /live site/.test(live409) && !/confirm still open/.test(live409) && (await pridiRow().count()) === 1, live409);
// 5. Publish Manrope, then delete with the confirm.
stepUp();
page.setDefaultTimeout(15000);
try {
await page.getByRole("button", { name: "Publish", exact: true }).first().click();
await sleep(2500);
await pridiRow().getByRole("button", { name: "Delete", exact: true }).click(); await sleep(400);
await shot("5-confirm");
await pridiRow().locator("button.danger").click(); await sleep(2000);
const gone = (await pridiRow().count()) === 0;
const back = await journalFont();
row("after publish: delete with confirm, Journal back to Manrope", gone && /^'?Manrope/.test(back.stack), `row gone ${gone}; Journal ${back.stack}`);
} catch (e) { await page.screenshot({ path: `${OUT}/WFA-debug-${tag}.png` }); row("step 5", false, String(e).split("\n")[0]); }
const ax = await axe(page);
row("axe on Design system", ax.length === 0, ax.join(",") || "0 violations");
// The two refused deletes above answer 409 on purpose; anything else is an error.
const other = errors.filter((e) => !/status of 409/.test(e));
row("no page errors (2 expected 409 refusals)", other.length === 0 && errors.length - other.length === 2, other.join(" | ") || `${errors.length - other.length} expected 409`);
await shot("6-final");
await site.close(); await browser.close();
console.log(JSON.stringify(rows));
process.exit(rows.every((r) => r.ok) ? 0 : 1);
