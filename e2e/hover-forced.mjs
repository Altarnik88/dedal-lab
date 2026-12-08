// Forced :hover on the Upload font button through CDP (transitions off): text colour vs the hover fill, and the font
// picker width at 390. Usage: node e2e/hover-forced.mjs <light|dark> <width>
import { signIn, go, OUT, sleep } from "./lib.mjs";
const theme = process.argv[2] ?? "dark";
const width = Number(process.argv[3] ?? 390);
const tag = `${theme}-${width}`;
const { browser, page } = await signIn({ width, height: 900, theme });
await go(page, "templates");
await page.locator(".subnav-tab").nth(1).click(); await sleep(1500);
await page.addStyleTag({ content: "*,*::before,*::after{transition:none!important}" });
const cdp = await page.context().newCDPSession(page);
await cdp.send("DOM.enable"); await cdp.send("CSS.enable");
const btn = page.locator(".font-upload button");
await btn.scrollIntoViewIfNeeded();
await page.evaluate(() => document.querySelector(".font-upload button").setAttribute("data-hv", "1"));
const { root } = await cdp.send("DOM.getDocument", { depth: -1 });
const { nodeId } = await cdp.send("DOM.querySelector", { nodeId: root.nodeId, selector: "[data-hv]" });
await cdp.send("CSS.forcePseudoState", { nodeId, forcedPseudoClasses: ["hover"] });
const c = await page.evaluate(() => { const b = document.querySelector("[data-hv]"); const cs = getComputedStyle(b); return { color: cs.color, size: cs.backgroundSize, image: cs.backgroundImage.slice(0, 60) }; });
await page.locator(".font-upload").screenshot({ path: `${OUT}/WF1-hover-upload-${tag}.png` });
console.log("hover Upload font:", JSON.stringify(c));
await cdp.send("CSS.forcePseudoState", { nodeId, forcedPseudoClasses: [] });
const w = await page.evaluate(() => { const r = document.querySelector(".font-choice").getBoundingClientRect(); const s = document.querySelector(".specimen").getBoundingClientRect(); return { picker: Math.round(r.width), specimen: Math.round(s.width), vw: innerWidth }; });
console.log("m-3 picker width:", JSON.stringify(w), width === 390 ? (w.picker >= w.specimen - 2 ? "ok full width" : "FAIL") : "");
await page.locator(".font-choice").scrollIntoViewIfNeeded(); await page.mouse.move(1, 1); await sleep(300);
await page.screenshot({ path: `${OUT}/m3-picker-${tag}.png` });
await browser.close();
