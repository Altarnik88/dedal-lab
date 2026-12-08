// Seeds the dev stack through the real admin UI, like an editor would: uploads six placeholder drawings (e2e/pictures),
// creates four articles (Longread, Guide, Photo story, Review), checks them at 1440 and 390, publishes the layout
// release and the articles. The phone bar gate (wf2.mjs) and the journal checks need this first.
//   node e2e/seed-journal.mjs
import { signIn, go, sleep, psql } from "./lib.mjs";
const PICTURES = new URL("./pictures", import.meta.url).pathname;
let state;
{
const { browser, page, errors } = await signIn({ width: 1600, height: 1000 });
await go(page, "media");
const media = {};
for (const name of ["dawn", "room", "field", "steam", "bench", "arcs"]) {
  const before = psql("SELECT count(*) FROM media_luma");
  await page.locator("input[type=file]").setInputFiles(PICTURES + `/${name}.png`);
  await page.getByRole("button", { name: /^Upload$/ }).click();
  for (let i = 0; i < 60 && psql("SELECT count(*) FROM media_luma") === before; i++) await sleep(250);
  media[name] = psql("SELECT media_id FROM media_luma ORDER BY measured_at DESC LIMIT 1");
  console.log("uploaded", name, media[name]);
}
await go(page, "journal");
const ARTICLES = [
  { key: "a-12", preset: /Longread/, title: "Winter light at home", rubric: "home", pics: ["dawn", "room", "field"] },
  { key: "a-15", preset: /Guide in steps/, title: "How the Acme kettle is tested", rubric: "inside", pics: ["steam"] },
  { key: "a-18", preset: /Photo story/, title: "Workshop notes", rubric: "inside", pics: ["bench", "arcs", "room", "steam"] },
  // Not in the proto: the fourth preset, so the first journal layout release has a check for every preset.
  { key: "r-1", preset: /Review/, title: "The Acme lamp after a year", rubric: "home", pics: ["room", "dawn", "field"] },
];
const made = [];
for (const a of ARTICLES) {
  await page.getByRole("button", { name: /^New article$/ }).click(); await sleep(700);
  await page.locator(".jr-palette button", { hasText: a.preset }).click(); await sleep(200);
  await page.getByLabel("Title", { exact: true }).fill(a.title);
  await page.getByLabel("Rubric", { exact: true }).fill(a.rubric);
  // Picture picker: press slot i, then the thumbnail of the wanted media.
  const slots = page.locator(".jr-slot");
  const n = await slots.count(); for (let i = 0; i < Math.min(n, a.pics.length); i++) { await slots.nth(i).click(); await page.locator(`.jr-media[data-media="${media[a.pics[i]]}"]`).click(); }
  await page.getByRole("button", { name: /^Create article$/ }).click();
  for (let i = 0; i < 120 && await page.locator(".jr-new").isVisible().catch(() => false); i++) await sleep(250); await page.locator(".jr-frame iframe").first().waitFor(); await sleep(3000);
  made.push(a);
}
const pages = await page.evaluate(async () => (await (await fetch("/api/pages")).json()).pages);
for (const a of made) { const p = pages.find((x) => x.title === a.title); a.id = p?.id; a.slug = p?.slug; }
state = { media, articles: made };
console.log(JSON.stringify(made.map((a) => a.title)), errors);
await browser.close();

}
{
const { browser, page, errors } = await signIn({ width: 1600, height: 1100 });
await go(page, "journal");
const body = () => page.locator("main").first().innerText().catch(() => "");
const waitText = async (re, ms = 60000) => { for (let t = 0; t < ms; t += 250) { const s = await body(); const m = s.match(re); if (m) return m[0]; await sleep(250); } return null; };
const tab = (title) => page.locator(".jr-tabs button, [role=tab]", { hasText: title }).first();
const log = [];
for (const [i, a] of state.articles.entries()) {
  await tab(a.title).click(); await sleep(2500);
  const t0 = Date.now();
  await page.getByRole("button", { name: /^Check$/ }).click();
  await sleep(300);
  const verdict = await waitText(/No errors at 1440 and 390|\d+ errors? block publishing/);
  const entry = { key: a.key, title: a.title, verdict, checkMs: Date.now() - t0 };
  await sleep(600);
  if (i === 0) {
    // R4-W5: before every touched scope is checked, Publish layout is quiet and disabled and says what is missing.
    const pub = page.getByRole("button", { name: /^Publish layout$/ });
    entry.earlyPublish = { disabled: await pub.isDisabled(), why: await page.locator("#jr-why").textContent().catch(() => null) };
  }
  log.push(entry); console.log(JSON.stringify(entry));
}
await page.getByRole("button", { name: /^Publish layout$/ }).click();
const release = await waitText(/Layout release \d+ is live/, 20000);
console.log("release", release);
for (const a of state.articles) {
  await tab(a.title).click(); await sleep(1500);
  await page.getByRole("button", { name: /^Publish article$/ }).click();
  const pub = await waitText(new RegExp(`Article published: /journal/${a.slug}`), 30000);
  log.find((x) => x.key === a.key).published = pub; console.log(a.key, pub);
}
await tab(state.articles[0].title).click(); await sleep(1500);
await page.setViewportSize({ width: 390, height: 844 }); await sleep(2000);
console.log("errors", errors.length, errors.slice(0, 4));
await browser.close();

}
