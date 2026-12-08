// WF-2 at 390 (phone bar): after Check (both outcomes) the bar stays one line high and the status line sits
// on top of the real bar. Outcome "pass": an article-level edit, Check -> Publish ready.
// Needs the journal seeded first (node e2e/seed-journal.mjs). Usage: node e2e/wf2.mjs <light|dark> <en|ru> <pass|quiet>
// Outcome "quiet": a preset-level edit, Check on one article -> "Check first: ..." (Publish quiet).
import { signIn, go, axe, OUT, sleep } from "./lib.mjs";
const theme = process.argv[2] ?? "light";
const locale = process.argv[3] ?? "en";
const outcome = process.argv[4] ?? "pass";
const tag = `${outcome}-${theme}-390${locale === "en" ? "" : "-" + locale}`;
const rows = [];
const row = (step, ok, proof) => { rows.push({ step, ok, proof }); console.log(`${ok ? "ok  " : "FAIL"} ${step}: ${proof}`); };
const { browser, page, errors } = await signIn({ width: 390, height: 844, theme, locale });
await go(page, "journal");
await page.locator(".jr-frame iframe").first().waitFor({ timeout: 30000 }).catch(() => {}); await sleep(2000);
// One placement edit on the open article: the first outline block that offers a picture ratio.
const edit = async () => {
  const n = await page.locator(".jr-node").count();
  for (let i = 0; i < n; i++) {
    await page.locator(".jr-node").nth(i).click(); await sleep(600);
    const ratio = page.locator(".jr-panel button:not([aria-pressed=true])", { hasText: /^(3:2|16:9|4:5)$/ }).first();
    if (await ratio.count()) { await ratio.click(); await sleep(1500); return true; }
  }
  return false;
};
await edit();
// "quiet": a second article edited too, so a Check on it leaves the first one unchecked.
if (outcome === "quiet") { await page.locator(".jr-tabs button").nth(1).click(); await sleep(2500); await edit(); }
const m = () => page.evaluate(() => {
  const bar = document.querySelector(".ua-bar").getBoundingClientRect();
  const st = document.querySelector(".jr-phone-status");
  const r = st && !st.hidden ? st.getBoundingClientRect() : null;
  const pub = [...document.querySelectorAll(".ua-bar button")].at(-1);
  const lh = parseFloat(getComputedStyle(pub).lineHeight) || 12;
  return { barH: Math.round(bar.height), barTop: Math.round(bar.top), status: st?.hidden ? "" : st?.textContent, stTop: r && Math.round(r.top), stBottom: r && Math.round(r.bottom), pub: pub.textContent, pubName: pub.getAttribute("aria-label") ?? pub.textContent, pubQuiet: pub.getAttribute("aria-disabled") === "true", oneLine: pub.scrollHeight <= pub.clientHeight + 1 && pub.scrollWidth <= pub.clientWidth + 1, live: getComputedStyle(document.documentElement).getPropertyValue("--ua-bar-live") };
});
await page.evaluate(() => window.scrollTo(0, document.body.scrollHeight)); await sleep(300);
const a = await m();
row("after edit: status on top of the bar", a.status && a.stBottom <= a.barTop + 1, JSON.stringify(a));
await page.locator(".ua-bar button", { hasText: /^(Check|Проверить)$/ }).click();
let b = a;
for (let i = 0; i < 160; i++) { b = await m(); if (/No errors|errors? block|Check first|Ошибок нет|Сначала проверьте|ошиб/.test(b.status ?? "") && !/Checking|Проверяем/.test(b.status ?? "")) break; await sleep(250); }
await page.mouse.move(2, 2); await sleep(600);
b = await m();
const want = outcome === "pass" ? !b.pubQuiet && /No errors|Ошибок нет/.test(b.status) : b.pubQuiet && /Check first|Сначала проверьте/.test(b.status);
row(`Check outcome is "${outcome}"`, want, `${b.status} | publish ${b.pubQuiet ? "quiet" : "ready"}`);
row("bar one line high, Publish on one line", b.barH <= 62 && b.oneLine, `bar ${b.barH}px, "${b.pub}" (name "${b.pubName}"), --ua-bar-live ${b.live}`);
row("status line above the real bar", b.stBottom !== null && b.stBottom <= b.barTop + 1 && b.stTop >= 0, `status ${b.stTop}-${b.stBottom}, bar top ${b.barTop}`);
await page.screenshot({ path: `${OUT}/WF2-after-check-${tag}.png` });
const ax = await axe(page);
row("axe", ax.length === 0, ax.join(",") || "0");
row("no page errors", errors.length === 0, errors.join(" | ") || "none");
await browser.close();
process.exit(rows.every((r) => r.ok) ? 0 : 1);
