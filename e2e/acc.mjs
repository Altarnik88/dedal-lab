// Accessibility and design sweep of the real admin: every screen of the side menu (plus shop, passport, menu,
// design system, fonts, order card, palette) at 1440, 390 and 360 px in both themes.
// Per screen: full axe-core rule set (AAA contrast is reported but not counted), a hover/active contrast check on every
// control (forced :hover through CDP), the 44 px touch target check on phones, console errors, leaked tokens.
//   UA_STACK=<stack.json> OUT=<dir> node e2e/acc.mjs        (exit code 1 when anything is counted)
import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { chromium, CHROME, AXE, stack } from "./lib.mjs";
const ORIGIN = process.env.ORIGIN ?? stack.origin;
const OUT = process.env.OUT ?? new URL("./out/acc", import.meta.url).pathname;
const REDUCED = process.env.REDUCED === "1";
mkdirSync(OUT, { recursive: true });
const H = (w) => (w < 768 ? 844 : 900);
const audit = () => {
  const vis = (el) => { const r = el.getBoundingClientRect(), cs = getComputedStyle(el); return r.width > 0 && r.height > 0 && cs.visibility !== "hidden" && cs.display !== "none" && !el.closest("[hidden],[inert]") && r.bottom > 0 && r.top < innerHeight && r.right > 0 && r.left < innerWidth; };
  const path = (e) => { const p = []; while (e && e.nodeType === 1 && p.length < 3) { p.unshift(e.tagName.toLowerCase() + (e.id ? "#" + e.id : "") + (e.classList.length ? "." + [...e.classList].slice(0, 2).join(".") : "")); e = e.parentElement; } return p.join(">"); };
  const all = [...document.querySelectorAll("body *")].filter(vis);
  const fonts = {}, shadows = [], radii = [], grads = [], teal = [], cyr = [];
  for (const el of all) {
    const cs = getComputedStyle(el);
    const hasText = [...el.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim());
    if (hasText && !el.closest("svg")) { const f = cs.fontFamily.split(",")[0].replace(/["']/g, "").trim(); (fonts[f] ||= []).push(path(el)); }
    if (cs.boxShadow !== "none" && cs.boxShadow) shadows.push({ el: path(el), shadow: cs.boxShadow.slice(0, 80) });
    if (cs.textShadow !== "none") shadows.push({ el: path(el), text: cs.textShadow.slice(0, 60) });
    if (cs.filter && cs.filter !== "none") shadows.push({ el: path(el), filter: cs.filter.slice(0, 60) });
    const br = parseFloat(cs.borderTopLeftRadius); if (br > 2 && !/%/.test(cs.borderTopLeftRadius)) radii.push({ el: path(el), r: cs.borderTopLeftRadius });
    if (/gradient/.test(cs.backgroundImage)) grads.push({ el: path(el), bg: cs.backgroundImage.slice(0, 80) });
    for (const prop of ["color", "backgroundColor", "borderTopColor", "borderBottomColor", "fill", "stroke"]) { const m = (cs[prop] || "").match(/rgba?\((\d+), (\d+), (\d+)/); if (m) { const [r, g, b] = [+m[1], +m[2], +m[3]]; if (g > r + 40 && b > r + 30 && Math.abs(g - b) < 40) teal.push({ el: path(el), prop, v: cs[prop] }); } }
  }
  const attrs = [...document.querySelectorAll("[title],[aria-label],[placeholder],[alt]")].map((e) => [e.title, e.getAttribute("aria-label"), e.getAttribute("placeholder"), e.getAttribute("alt")].filter(Boolean).join(" | "));
  const text = document.body.innerText + " " + attrs.join(" ");
  const small = [...document.querySelectorAll("button, a[href], input:not([type=hidden]), select, textarea, [role=button], [role=tab], [role=option], [role=switch], summary")].filter(vis).map((e) => { const r = e.getBoundingClientRect(); return { el: path(e), t: (e.getAttribute("aria-label") || e.textContent || e.placeholder || "").trim().slice(0, 24), w: Math.round(r.width), h: Math.round(r.height) }; }).filter((x) => x.h < 44 || x.w < 44);
  const over = [...document.querySelectorAll("body *")].filter((e) => { const r = e.getBoundingClientRect(); return r.width > 0 && r.right > innerWidth + 1 && getComputedStyle(e).position !== "fixed" && vis(e); }).slice(0, 6).map(path);
  return { fonts: Object.fromEntries(Object.entries(fonts).map(([k, v]) => [k, v.length + " e.g. " + v.slice(0, 2).join(" ; ")])), shadows: shadows.slice(0, 8), shadowCount: shadows.length, radii: radii.slice(0, 8), radiiCount: radii.length, grads: grads.slice(0, 5), teal: teal.slice(0, 5), tealCount: teal.length,
    cyr: (text.match(/[\u0400-\u04FF]/g) || []).length, emdash: (text.match(/[\u2014\u2013]/g) || []).length, small: small.slice(0, 14), smallCount: small.length, overflowX: document.documentElement.scrollWidth - innerWidth, over };
};
// R7 WF-1: hover and active contrast. axe never sees :hover, so force it through CDP on every
// visible button-like control, with transitions off, and measure text against the fill under it.
const HC_MARK = () => {
  const vis = (el) => { const r = el.getBoundingClientRect(), cs = getComputedStyle(el); return r.width > 0 && r.height > 0 && cs.visibility !== "hidden" && cs.display !== "none" && !el.closest("[hidden],[inert]") && r.bottom > 0 && r.top < innerHeight; };
  document.querySelectorAll("[data-hc]").forEach((e) => e.removeAttribute("data-hc"));
  const els = [...document.querySelectorAll("button, a.quiet, a.primary, a.ua-btn, .ua-btn, [role=button], [role=tab], summary")].filter(vis).filter((e) => (e.textContent || "").trim());
  els.forEach((e, i) => e.setAttribute("data-hc", String(i)));
  if (!document.getElementById("hc-still")) { const st = document.createElement("style"); st.id = "hc-still"; st.textContent = "*,*::before,*::after{transition:none!important;animation:none!important}"; document.head.append(st); }
  return els.length;
};
const HC_MEASURE = (i) => {
  const el = document.querySelector(`[data-hc="${i}"]`);
  const rgb = (v) => { const m = (v || "").match(/rgba?\(([\d.]+),\s*([\d.]+),\s*([\d.]+)(?:,\s*([\d.]+))?/); return m ? { r: +m[1], g: +m[2], b: +m[3], a: m[4] === undefined ? 1 : +m[4] } : null; };
  const lum = ({ r, g, b }) => { const f = (c) => { c /= 255; return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4; }; return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b); };
  const fill = (e) => { const cs = getComputedStyle(e); const g = cs.backgroundImage.match(/linear-gradient\((rgba?\([^)]*\))/); if (g && /^100%/.test(cs.backgroundSize)) { const c = rgb(g[1]); if (c && c.a > 0.5) return c; } const c = rgb(cs.backgroundColor); return c && c.a > 0.5 ? c : null; };
  // Measure at each text run of the control (not its centre): the text colour of the run's parent
  // against the first fill painted under that run. A run covered by something else (an open
  // overlay) cannot be hovered and is skipped, so is text drawn inside an SVG poster.
  const runs = [];
  const walk = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
  for (let n = walk.nextNode(); n && runs.length < 4; n = walk.nextNode()) {
    if (!n.textContent.trim() || n.parentElement.closest("svg")) continue;
    const range = document.createRange(); range.selectNodeContents(n);
    const r = range.getBoundingClientRect();
    if (r.width < 1 || r.height < 1 || r.bottom < 0 || r.top > innerHeight) continue;
    const stack = document.elementsFromPoint(r.left + Math.min(r.width / 2, 6), r.top + r.height / 2);
    if (!stack.length || !el.contains(stack[0]) && stack[0] !== el) continue;
    let bg = null; for (const e of stack) { bg = fill(e); if (bg) break; }
    bg ||= { r: 255, g: 255, b: 255, a: 1 };
    const fg = rgb(getComputedStyle(n.parentElement).color);
    const [a, b] = [lum(fg) + 0.05, lum(bg) + 0.05];
    runs.push({ fg: getComputedStyle(n.parentElement).color, bg: `rgb(${bg.r}, ${bg.g}, ${bg.b})`, ratio: Math.round((Math.max(a, b) / Math.min(a, b)) * 100) / 100 });
  }
  const worst = runs.sort((x, y) => x.ratio - y.ratio)[0] ?? { fg: "", bg: "", ratio: 99 };
  return { t: el.textContent.trim().slice(0, 24), cls: String(el.className).slice(0, 40), ...worst };
};
async function hoverCheck(page) {
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("DOM.enable"); await cdp.send("CSS.enable");
  const n = await page.evaluate(HC_MARK);
  const { root } = await cdp.send("DOM.getDocument", { depth: -1 });
  const fails = [];
  let checked = 0;
  for (let i = 0; i < n; i++) {
    const { nodeId } = await cdp.send("DOM.querySelector", { nodeId: root.nodeId, selector: `[data-hc="${i}"]` }).catch(() => ({ nodeId: 0 }));
    if (!nodeId) continue;
    for (const state of [["hover"], ["hover", "active"]]) {
      await cdp.send("CSS.forcePseudoState", { nodeId, forcedPseudoClasses: state });
      const m = await page.evaluate(HC_MEASURE, i);
      checked++;
      if (m.ratio < 4.5) fails.push({ state: state.join("+"), ...m });
    }
    await cdp.send("CSS.forcePseudoState", { nodeId, forcedPseudoClasses: [] });
  }
  await page.evaluate(() => { document.getElementById("hc-still")?.remove(); document.querySelectorAll("[data-hc]").forEach((e) => e.removeAttribute("data-hc")); });
  await cdp.detach();
  return { checked, fails };
}
// R8: every rendered interactive element on the whole page (scrolled or not) must be 44 x 44 px
// at phone widths. Hidden, inert and visually-hidden controls are left out.
const TARGETS = () => {
  const path = (e) => { const p = []; while (e && e.nodeType === 1 && p.length < 3) { p.unshift(e.tagName.toLowerCase() + (e.id ? "#" + e.id : "") + (e.classList.length ? "." + [...e.classList].slice(0, 2).join(".") : "")); e = e.parentElement; } return p.join(">"); };
  const shown = (e) => { const r = e.getBoundingClientRect(), cs = getComputedStyle(e); return r.width > 1 && r.height > 1 && cs.visibility !== "hidden" && cs.display !== "none" && !e.closest("[hidden],[inert],.visually-hidden") && cs.clipPath !== "inset(50%)" && !(e.tagName === "INPUT" && ["checkbox", "radio"].includes(e.type) && e.closest("label") && e.closest("label").getBoundingClientRect().height >= 44); };
  return [...document.querySelectorAll("button, a[href], input:not([type=hidden]), select, textarea, summary, [role=button], [role=tab], [role=option], [role=switch], [role=link], [tabindex]:not([tabindex='-1'])")]
    .filter(shown)
    .map((e) => { const r = e.getBoundingClientRect(); return { el: path(e), t: (e.getAttribute("aria-label") || e.textContent || e.placeholder || "").trim().slice(0, 30), w: Math.round(r.width), h: Math.round(r.height) }; })
    .filter((x) => x.h < 44 || x.w < 44);
};
const b = await chromium.launch({ executablePath: CHROME });
const rep = { leaked: [], console: [], hover: { checked: 0, fails: 0 }, small: {}, axe: 0, screens: {} };
let where = "start";
for (const theme of (process.env.THEMES || "light,dark").split(",")) {
  const ctx = await b.newContext({ ignoreHTTPSErrors: true, viewport: { width: 1440, height: 900 }, colorScheme: theme, reducedMotion: REDUCED ? "reduce" : "no-preference" });
  await ctx.route("**/*", (r) => { const u = new URL(r.request().url()); if (!["127.0.0.1", "localhost"].includes(u.hostname)) { rep.leaked.push(u.href); return r.abort(); } return r.continue(); });
  await ctx.addInitScript((t) => { try { localStorage.setItem("ua-theme", t); localStorage.setItem("ua-locale", "en"); } catch {} }, theme);
  const page = await ctx.newPage();
  page.on("console", (m) => { if (m.type() === "error") rep.console.push(`${theme} @${where}: ${m.text().slice(0, 160)} ${m.location()?.url ?? ""}`); });
  page.on("pageerror", (e) => rep.console.push(`${theme} pageerror ${String(e).slice(0, 160)}`));
  await page.goto(ORIGIN, { waitUntil: "networkidle" });
  await page.locator("input[name=actor]").fill("demo-owner");
  await page.getByRole("button", { name: /Request code/i }).click();
  await page.waitForTimeout(500);
  await page.locator("input[name=code]").fill(readFileSync(stack.sink, "utf8").trim().split(" ").at(-1));
  await page.getByRole("button", { name: /^Sign in$/i }).click();
  await page.locator(".site-head .head-menu").waitFor();
  await page.waitForTimeout(1800);
  const closeAll = async () => { for (let i = 0; i < 3; i++) { await page.keyboard.press("Escape"); await page.waitForTimeout(120); } };
  const go = async (key) => { await closeAll(); const top = page.locator(`.site-head .top-link[data-top=${key}]`); if (await top.isVisible().catch(() => false)) await top.click(); else { await page.locator(".site-head .head-menu").click(); await page.waitForTimeout(600); await page.locator(`#site-nav [data-nav=${key}]`).click(); } await page.waitForTimeout(1800); };
  const home = async () => { await closeAll(); await page.locator(".site-head .brand-mark").click(); await page.waitForTimeout(1800); };
  for (const w of [1440, 390, 360]) {
    await page.setViewportSize({ width: w, height: H(w) }); await page.waitForTimeout(400);
    const snap = async (name) => {
      await page.mouse.move(w - 2, H(w) - 2); await page.waitForTimeout(REDUCED ? 100 : 900);
      const key = `${name}-${theme}-${w}`; where = key; await page.screenshot({ path: `${OUT}/${key}.png` });
      await page.addScriptTag({ content: AXE }).catch(() => {});
      const ax = await page.evaluate(async () => { // R8: the FULL rule set, experimental rules included (label-content-name-mismatch is one).
        const rules = Object.fromEntries(window.axe.getRules().map((rule) => [rule.ruleId, { enabled: true }]));
        const r = await window.axe.run(document, { rules }); return r.violations.map((v) => ({ id: v.id, impact: v.impact, n: v.nodes.length, ex: v.nodes[0].target.join(" ").slice(0, 80) })); }).catch((e) => [{ id: "axe-error", ex: String(e).slice(0, 80) }]);
      const hover = await hoverCheck(page).catch((e) => ({ checked: 0, fails: [{ error: String(e).slice(0, 120) }] }));
      rep.hover.checked += hover.checked; rep.hover.fails += hover.fails.length;
      // AAA (1.4.6 enhanced contrast, 7:1) is reported but not counted: the project targets WCAG AA,
      // and passing AAA would mean darkening the live storefront palette (owner: do not restyle).
      const AA_ONLY = new Set(["color-contrast-enhanced"]);
      rep.axe += ax.filter((v) => !AA_ONLY.has(v.id)).length;
      rep.aaa = (rep.aaa ?? 0) + ax.filter((v) => AA_ONLY.has(v.id)).length;
      const targets = w < 768 ? await page.evaluate(TARGETS) : [];
      rep.small[w] = (rep.small[w] ?? 0) + targets.length;
      rep.screens[key] = { ...(await page.evaluate(audit)), axe: ax, hover, targets };
    };
    await home(); await snap("shop");
    await go("catalog"); await snap("catalog");
    await page.locator(".pc-i").first().click().catch(() => {}); await page.waitForTimeout(800); await snap("passport"); await closeAll();
    // R8: every admin screen in the side menu, whatever this role sees (the list is read from the DOM).
    await page.locator(".site-head .head-menu").click(); await page.waitForTimeout(700); await snap("menu"); await closeAll();
    const navKeys = await page.evaluate(() => [...document.querySelectorAll("#site-nav [data-nav]")].map((b) => b.getAttribute("data-nav")));
    rep.nav = navKeys;
    for (const k of navKeys) {
      if (["templates", "journal", "orders", "catalog"].includes(k)) continue;
      await go(k); await snap(`screen-${k}`);
      // The visual editor is a full-screen mode with its own bar: leave it by its close button.
      const exit = page.locator(".ed-bar button[aria-label=\"Close editor\"]").first();
      if (await exit.isVisible().catch(() => false)) { await exit.click(); await page.waitForTimeout(1200); }
    }
    await go("templates"); await snap("templates");
    await page.locator(".subnav-tab").nth(1).click().catch(() => {}); await page.waitForTimeout(1500); await snap("design-system");
    await page.locator(".font-catalog").scrollIntoViewIfNeeded().catch(() => {}); await snap("fonts");
    await go("journal"); await snap("journal-editor");
    await go("orders"); await snap("orders");
    await page.locator(".rq-card").first().click(); await page.waitForTimeout(1200); await snap("order");
    await closeAll();
    await home();
    // keyboard only palette
    await page.keyboard.press("Control+k"); await page.waitForTimeout(500); await page.keyboard.type("kettle"); await page.waitForTimeout(500); await snap("palette");
    const pal = await page.evaluate(() => { const a = document.activeElement; const o = document.querySelector("[role=option][aria-selected=true],[role=option].is-active,[role=option].is-sel"); const dlg = document.querySelector("[role=dialog],.ua-palette,.palette"); return { active: a?.tagName + "." + (a?.className || "") + " role=" + a?.getAttribute("role"), expanded: a?.getAttribute("aria-expanded"), ad: a?.getAttribute("aria-activedescendant"), selected: o?.textContent?.trim().slice(0, 40), inertHeader: !!document.querySelector(".site-head")?.closest("[inert]") || document.querySelector(".site-head")?.hasAttribute("inert"), mainInert: [...document.querySelectorAll("main,#app>*")].filter((e) => e.hasAttribute("inert")).length, dlg: dlg?.outerHTML.slice(0, 160) }; });
    await page.keyboard.press("ArrowDown"); await page.waitForTimeout(200);
    const pal2 = await page.evaluate(() => ({ ad: document.activeElement?.getAttribute("aria-activedescendant"), selected: document.querySelector("[role=option][aria-selected=true]")?.textContent?.trim().slice(0, 40) }));
    await page.keyboard.press("Enter"); await page.waitForTimeout(1500);
    const after = await page.evaluate(() => ({ hash: location.hash, title: document.querySelector("h1,h2")?.textContent?.trim().slice(0, 40), pal: !!document.querySelector(".ua-palette.is-open,.palette.is-open,[role=dialog]") }));
    rep.screens[`palette-kbd-${theme}-${w}`] = { pal, pal2, after };
    await snap("after-palette-enter"); await closeAll();
  }
  await ctx.close();
}
writeFileSync(`${OUT}/report.json`, JSON.stringify(rep, null, 2));
console.log(JSON.stringify({ leaked: rep.leaked.length, console: rep.console, axe: rep.axe, aaaReported: rep.aaa, hover: rep.hover, small: rep.small, screens: Object.keys(rep.screens).length }, null, 1));
await b.close();
const counted = rep.leaked.length + rep.console.length + rep.axe + rep.hover.fails + Object.values(rep.small).reduce((a, b) => a + b, 0);
process.exit(counted > 0 ? 1 : 0);
