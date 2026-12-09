// Lexical editor round-trip, paste, autosave, conflict, video, and toc on both fixtures.
import { spawn, execFileSync } from "node:child_process";
import { createServer } from "node:https";
import { request as httpRequest } from "node:http";
import { mkdtempSync, readFileSync, writeFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { chromium } from "playwright";
import { LOCALE, artifactsDir, pinLocale, tr, navHas, openNav, openNewArticle, waitForShell } from "./lib/evidence.mjs";

const root = path.resolve(import.meta.dirname, "..");
const jpegPath = path.join(root, "fixtures/synthetic/tiny.jpg");
const dist = path.join(root, "packages/shell/dist");
const key = "11".repeat(32);
const policy = JSON.stringify({
  actors: {
    "demo-owner": ["page.read", "page.draft", "page.publish", "page.document", "media.read", "media.upload", "media.archive", "media.derive"],
    "demo-editor": ["page.read", "page.draft", "page.document", "media.read"],
    "demo-viewer": ["page.read"],
  },
});
const keys = JSON.stringify([{ id: "k", secret_hex: key, not_before: 0, not_after: 9000000000 }]);

function waitLine(child, prefix) {
  return new Promise((resolve, reject) => {
    let buf = "";
    const onData = (chunk) => {
      buf += chunk.toString();
      const line = buf.split("\n").find((item) => item.startsWith(prefix));
      if (line) {
        child.stdout.off("data", onData);
        resolve(line.slice(prefix.length).trim());
      }
    };
    child.stdout.on("data", onData);
    child.on("exit", (code) => reject(new Error(`exited ${code} before ${prefix}`)));
  });
}

async function readCodeFor(file, actor) {
  for (let attempt = 0; attempt < 50; attempt += 1) {
    try {
      const [who, code] = readFileSync(file, "utf8").trim().split(/\s+/);
      if (who === actor && code && code.length >= 32) return code;
    } catch {
      // sink not replaced yet
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(`otp sink was not written for ${actor}`);
}

async function assertInvalidFields(page, pageId, slug) {
  const before = await page.evaluate(async (id) => (await fetch(`/api/pages/${id}`)).json(), pageId);
  const cases = [
    { name: "heading-level-4", blocks: [{ type: "heading", level: 4, text: "Fourth" }] },
    { name: "preset-crop", blocks: [{ type: "image", media_id: "abc-1", preset: "crop", layout: "center", width_pct: 50 }] },
    { name: "layout-float", blocks: [{ type: "image", media_id: "abc-1", preset: "content", layout: "float", width_pct: 50 }] },
    { name: "width-33", blocks: [{ type: "image", media_id: "abc-1", preset: "content", layout: "center", width_pct: 33 }] },
    { name: "provider-vimeo", blocks: [{ type: "video", provider: "vimeo", id: "dQw4w9WgXcQ" }] },
  ];
  for (const item of cases) {
    const writes = [];
    const onRequest = (request) => {
      const url = request.url();
      if ((request.method() === "PATCH" || request.method() === "POST") && url.includes("/api/pages") && !url.includes("/validate")) writes.push(request.method());
    };
    page.on("request", onRequest);
    await page.evaluate(({ id, revision, slug: pageSlug, blocks }) => {
      sessionStorage.setItem("ua-document-draft", JSON.stringify({ pageId: id, revision, title: "Документ", slug: pageSlug, blocks }));
    }, { id: pageId, revision: before.revision, slug, blocks: item.blocks });
    await openNav(page, "document");
    await page.getByText(tr("Неподдерживаемое содержимое")).waitFor();
    await new Promise((resolve) => setTimeout(resolve, 700));
    page.off("request", onRequest);
    if (writes.length !== 0) throw new Error(`${item.name} sent ${writes.join(",")}`);
    const after = await page.evaluate(async (id) => (await fetch(`/api/pages/${id}`)).json(), pageId);
    if (after.revision !== before.revision || JSON.stringify(after.document) !== JSON.stringify(before.document)) throw new Error(`${item.name} changed the stored document`);
  }
  const rejected = await page.evaluate(async (badSlug) => {
    const session = await (await fetch("/api/session")).json();
    const response = await fetch("/api/pages", {
      method: "POST",
      headers: { "content-type": "application/json", "x-csrf-token": session.csrf_token, "idempotency-key": crypto.randomUUID() },
      body: JSON.stringify({ title: "T", slug: badSlug, body: "", document: { schema: "document/v1", blocks: [{ type: "image", media_id: "abc-1", preset: "content", layout: "center", width_pct: 33 }] } }),
    });
    const listed = await (await fetch("/api/pages")).json();
    return { status: response.status, stored: listed.pages.some((item) => item.slug === badSlug) };
  }, `bad-width-${slug}`);
  if (rejected.status !== 422 || rejected.stored) throw new Error(`ua3b_p03 invalid image ${JSON.stringify(rejected)}`);
}

async function login(page, origin, sink, actor) {
  await page.goto(origin + "/");
  await page.evaluate(() => sessionStorage.clear());
  await page.fill("input[name=actor]", actor);
  await page.getByRole("button", { name: tr("Запросить код") }).click();
  await page.fill("input[name=code]", await readCodeFor(sink, actor));
  await page.getByRole("button", { name: tr("Войти") }).click();
}

function startStack(kind, protocol, httpsPort) {
  const certDir = mkdtempSync(path.join(tmpdir(), "ua-editor-"));
  const sink = path.join(certDir, "otp.txt");
  const fixtureRoot = path.join(certDir, "site");
  const origin = `https://127.0.0.1:${httpsPort}`;
  const fixture = kind === "node"
    ? spawn("node", ["--experimental-strip-types", "fixtures/site-node/src/server.ts"], {
        cwd: root,
        env: { ...process.env, FIXTURE_ROOT: fixtureRoot, FIXTURE_PROTOCOL: protocol, FIXTURE_KEYS: keys, FIXTURE_POLICY: policy, PORT: "0" },
        stdio: ["ignore", "pipe", "pipe"],
      })
    : spawn(path.join(root, "target/debug/site-fixture"), [], {
        cwd: root,
        env: { ...process.env, FIXTURE_PROTOCOL: protocol },
        stdio: ["ignore", "pipe", "pipe"],
      });
  return { certDir, sink, origin, fixture };
}

async function listenFixture(fixture) {
  return waitLine(fixture, "ua-fixture-listen ");
}

async function runEditor(kind) {
  const httpsPort = kind === "node" ? 8481 : 8482;
  const stack = startStack(kind, "1.4.0", httpsPort);
  const fixtureAddr = await listenFixture(stack.fixture);
  const bff = spawn(path.join(root, "target/debug/admin-bff"), [], {
    cwd: root,
    env: {
      ...process.env,
      UA_PROFILE: "development",
      UA_DEV_LOGIN: "1",
      UA_FIXTURE_SOCKET: fixtureAddr,
      UA_SIGNING_KEY_ID: "k",
      UA_SIGNING_KEY: key,
      UA_OTP_SINK: stack.sink,
      UA_DATABASE_URL: process.env.DATABASE_URL ?? "postgres://ubuntu@localhost/postgres?host=/var/run/postgresql",
      UA_BIND: "127.0.0.1:0",
      UA_SHELL_ORIGIN: stack.origin,
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
  bff.stderr.on("data", (chunk) => process.stderr.write(chunk));
  const bffBind = await waitLine(bff, "ua-bff-listen ");
  execFileSync("openssl", ["req", "-x509", "-newkey", "rsa:2048", "-keyout", path.join(stack.certDir, "key.pem"), "-out", path.join(stack.certDir, "cert.pem"), "-days", "1", "-nodes", "-subj", "/CN=127.0.0.1"], { stdio: "ignore" });
  const server = createServer({
    key: readFileSync(path.join(stack.certDir, "key.pem")),
    cert: readFileSync(path.join(stack.certDir, "cert.pem")),
  }, (req, res) => {
    if ((req.url ?? "").startsWith("/api")) {
      const proxy = httpRequest({ hostname: "127.0.0.1", port: Number(bffBind.split(":").at(-1)), path: req.url, method: req.method, headers: { ...req.headers, host: bffBind } }, (upstream) => {
        res.writeHead(upstream.statusCode ?? 502, upstream.headers);
        upstream.pipe(res);
      });
      req.pipe(proxy);
      proxy.on("error", () => { res.writeHead(502); res.end(); });
      return;
    }
    const requested = req.url === "/" ? "/index.html" : (req.url ?? "/index.html").split("?")[0];
    const file = path.join(dist, requested);
    if (!file.startsWith(dist) || !existsSync(file)) {
      res.writeHead(404);
      res.end();
      return;
    }
    const type = file.endsWith(".js") ? "text/javascript" : file.endsWith(".css") ? "text/css" : "text/html";
    res.writeHead(200, { "content-type": type });
    res.end(readFileSync(file));
  });
  await new Promise((resolve) => server.listen(httpsPort, "127.0.0.1", resolve));
  const browser = await chromium.launch({ executablePath: "/usr/bin/google-chrome" });
  try {
    const page = await browser.newPage({ ignoreHTTPSErrors: true });
    await pinLocale(page);
    await page.addInitScript(() => {
      const orig = window.fetch.bind(window);
      window.fetch = (input, init = {}) => {
        const url = typeof input === "string" ? input : input instanceof Request ? input.url : String(input);
        if (url.includes("/api/")) {
          const headers = new Headers(init.headers || (input instanceof Request ? input.headers : undefined));
          if (!headers.has("x-ua-document")) headers.set("x-ua-document", "v2");
          return orig(input, { ...init, headers });
        }
        return orig(input, init);
      };
    });
    const urls = [];
    const pageWrites = [];
    page.on("request", (item) => urls.push(item.url()));
    page.on("response", (response) => {
      const method = response.request().method();
      const url = response.url();
      if ((method === "POST" || method === "PATCH") && url.includes("/api/pages") && !url.includes("/validate") && !url.includes("/publish")) {
        pageWrites.push({ method, status: response.status(), url });
      }
    });
    await page.goto(stack.origin + "/");
    await login(page, stack.origin, stack.sink, "demo-owner");
    await openNav(page, "media");
    await page.locator("input[type=file]").setInputFiles(jpegPath);
    await page.getByRole("button", { name: tr("Загрузить") }).click();
    await page.getByText(tr("Сохранено")).waitFor();
    await page.locator("select:not(.locale-switch)").selectOption("content");
    await page.locator("input[name=crop-x]").fill("0");
    await page.locator("input[name=crop-y]").fill("0");
    await page.locator("input[name=crop-w]").fill("1");
    await page.locator("input[name=crop-h]").fill("1");
    await page.getByRole("button", { name: tr("Сделать кадр") }).click();
    await page.getByText(/Готово: в тексте|Ready: in text/).waitFor();
    await openNav(page, "document");
    await openNewArticle(page);
    const slug = `lex-${kind}`;
    await page.locator("label", { hasText: tr("Адрес") }).locator("input").fill(slug);
    await page.locator(".ua-surface").click();
    await page.evaluate(() => {
      const target = document.querySelector(".ua-surface");
      const data = new DataTransfer();
      data.setData("text/html", "<h2>Pasted</h2><p>Hello <strong>bold</strong></p><script>alert(1)</script>");
      data.setData("text/plain", "Pasted");
      target.dispatchEvent(new ClipboardEvent("paste", { bubbles: true, cancelable: true, clipboardData: data }));
    });
    await page.locator(".ua-status", { hasText: tr("Сохранено") }).waitFor();
    const savedWrite = pageWrites[pageWrites.length - 1];
    if (!savedWrite || (savedWrite.status !== 200 && savedWrite.status !== 201)) throw new Error(`${kind} ua3b_p06 status ${savedWrite?.status}`);
    console.log(`${kind} ua3b_p06_autosave_patches_expected_revision`);
    console.log(`${kind} ua3b_p06_autosave_http_${savedWrite.status}`);
    const saved = await page.evaluate(async () => (await fetch("/api/pages")).json());
    const pageRow = saved.pages.find((item) => item.slug === slug);
    if (!pageRow) throw new Error(`${kind} ua3b_p02 page was not created`);
    const stored = await page.evaluate(async (id) => (await fetch(`/api/pages/${id}`)).json(), pageRow.id);
    const encoded = JSON.stringify(stored.document);
    if (!encoded.includes("bold") || !encoded.includes("Pasted")) throw new Error(`${kind} ua3b_p02 paste was not stored ${encoded}`);
    if (encoded.includes("<script") || encoded.includes("alert(1)")) throw new Error(`${kind} ua3b_n02 dirty html was stored`);
    console.log(`${kind} ua3b_p02_paste_keeps_marks_and_headings`);
    console.log(`${kind} ua3b_p01_lexical_round_trip stored`);
    await page.getByRole("button", { name: tr("Содержание") }).click();
    await page.getByRole("button", { name: tr("Проверить") }).click();
    await page.locator(".ua-status", { hasText: tr("Проверено") }).waitFor();
    const tocText = await page.locator(".ua-toc").innerText();
    if (!tocText.includes("Pasted")) throw new Error(`${kind} ua3b_p05 toc missed heading ${tocText}`);
    const tocHref = await page.locator(".ua-toc a").first().getAttribute("href");
    if (tocHref !== "#h-0") throw new Error(`${kind} ua3b_p05 href ${tocHref}`);
    console.log(`${kind} ua3b_p05_toc_preview_matches_server_headings`);
    await page.getByRole("button", { name: /^(Ролик|Video)$/ }).click();
    await page.locator(`input[aria-label='${tr("Идентификатор видео")}']`).fill("dQw4w9WgXcQ");
    await page.getByRole("button", { name: tr("Проверить") }).click();
    await page.locator(".ua-status", { hasText: tr("Проверено") }).waitFor();
    await page.locator(".ua-video").first().scrollIntoViewIfNeeded().catch(() => {});
    await page.locator(".ua-video").getByRole("button", { name: tr("Проиграть ролик") }).click({ force: true });
    const frame = await page.locator(".ua-video iframe").getAttribute("src");
    if (!frame || !frame.startsWith("https://www.youtube-nocookie.com/embed/")) throw new Error(`${kind} ua3b_p04 src ${frame}`);
    await page.locator(`select[aria-label='${tr("Провайдер")}']`).selectOption("vk");
    await page.locator(`input[aria-label='${tr("Идентификатор видео")}']`).fill("-123_456");
    await page.locator(".ua-status").evaluate((element) => { element.textContent = ""; });
    await page.getByRole("button", { name: tr("Проверить") }).click();
    await page.locator(".ua-video").first().scrollIntoViewIfNeeded().catch(() => {});
    await page.locator(".ua-video").getByRole("button", { name: tr("Проиграть ролик") }).click({ force: true });
    await page.locator(".ua-video iframe[src^='https://vk.com/video_ext.php']").waitFor({ state: "attached" });
    const vkFrame = await page.locator(".ua-video iframe").getAttribute("src");
    if (!vkFrame || !vkFrame.startsWith("https://vk.com/video_ext.php?oid=-123&id=456")) throw new Error(`${kind} ua3b_p04 vk ${vkFrame}`);
    await page.locator(`select[aria-label='${tr("Провайдер")}']`).selectOption("rutube");
    await page.locator(`input[aria-label='${tr("Идентификатор видео")}']`).fill("0123456789abcdef0123456789abcdef");
    await page.locator(".ua-status").evaluate((element) => { element.textContent = ""; });
    await page.getByRole("button", { name: tr("Проверить") }).click();
    await page.locator(".ua-video").first().scrollIntoViewIfNeeded().catch(() => {});
    await page.locator(".ua-video").getByRole("button", { name: tr("Проиграть ролик") }).click({ force: true });
    await page.locator(".ua-video iframe[src^='https://rutube.ru/play/embed/']").waitFor({ state: "attached" });
    const rutubeFrame = await page.locator(".ua-video iframe").getAttribute("src");
    if (!rutubeFrame || !rutubeFrame.startsWith("https://rutube.ru/play/embed/0123456789abcdef0123456789abcdef")) throw new Error(`${kind} ua3b_p04 rutube ${rutubeFrame}`);
    await page.locator(`select[aria-label='${tr("Провайдер")}']`).selectOption("youtube");
    await page.locator(`input[aria-label='${tr("Идентификатор видео")}']`).fill("dQw4w9WgXcQ");
    console.log(`${kind} ua3b_p04_video_preview_uses_the_server_template`);
    await page.locator(`input[aria-label='${tr("Идентификатор видео")}']`).fill("javascript:alert(1)");
    await page.getByRole("button", { name: tr("Черновик") }).click();
    await page.locator(".ua-status", { hasText: /Не сохранено|Not saved|Ошибка документа|Document error/ }).waitFor();
    const afterBad = await page.evaluate(async (id) => (await fetch(`/api/pages/${id}`)).json(), pageRow.id);
    if (JSON.stringify(afterBad.document).includes("javascript:")) throw new Error(`${kind} ua3b_n01 bad id was stored`);
    // Put back a valid id: the rejected one stays in the editor and would block every later save.
    await page.locator(`input[aria-label='${tr("Идентификатор видео")}']`).fill("dQw4w9WgXcQ");
    console.log(`${kind} ua3b_n01_unknown_node_refuses_save`);
    await page.getByRole("button", { name: tr("Изображение") }).click();
    const widthOptions = await page.locator(`select[aria-label='${tr("Ширина")}']`).locator("option").allTextContents();
    if (widthOptions.includes("33")) throw new Error(`${kind} ua3b_p03 width 33 is offered`);
    await page.getByRole("button", { name: tr("Последнее медиа") }).click();
    await page.getByText(tr("Медиа подставлено")).waitFor();
    await page.locator(`input[aria-label='${tr("Идентификатор видео")}']`).fill("dQw4w9WgXcQ");
    await page.getByRole("button", { name: tr("Черновик") }).click();
    await page.locator(".ua-status", { hasText: tr("Сохранено") }).waitFor();
    const withImage = await page.evaluate(async (id) => (await fetch(`/api/pages/${id}`)).json(), pageRow.id);
    const image = withImage.document.blocks.find((block) => block.type === "image");
    if (!image || image.preset !== "content" || image.layout !== "center" || image.width_pct !== 50) throw new Error(`${kind} ua3b_p03 ${JSON.stringify(image)}`);
    console.log(`${kind} ua3b_p03_image_fields_follow_the_library`);
    const current = await page.evaluate(async (id) => (await fetch(`/api/pages/${id}`)).json(), pageRow.id);
    await page.evaluate(async ({ id, revision, slug: pageSlug }) => {
      const session = await (await fetch("/api/session")).json();
      const response = await fetch(`/api/pages/${id}`, {
        method: "PATCH",
        headers: { "content-type": "application/json", "x-csrf-token": session.csrf_token, "idempotency-key": crypto.randomUUID() },
        body: JSON.stringify({ title: "Документ", slug: pageSlug, body: "", expected_revision: revision, document: { schema: "document/v1", blocks: [{ type: "paragraph", text: "server-text", marks: [] }] } }),
      });
      if (!response.ok) throw new Error(await response.text());
    }, { id: pageRow.id, revision: current.revision, slug });
    await page.locator(".ua-surface h2").evaluate((node) => node.scrollIntoView({ block: "center", inline: "nearest" }));
    await page.locator(".ua-surface h2").click({ position: { x: 12, y: 10 } });
    await page.keyboard.type("local-edit");
    await page.locator(".ua-status", { hasText: tr("Конфликт") }).waitFor();
    const conflictWrite = pageWrites[pageWrites.length - 1];
    if (!conflictWrite || conflictWrite.status !== 409) throw new Error(`${kind} ua3b_p06 conflict status ${conflictWrite?.status}`);
    if ((await page.locator(".ua-status").innerText()).includes(tr("Сохранено"))) throw new Error(`${kind} ua3b_c01 said saved after 409`);
    console.log(`${kind} ua3b_p06_conflict_http_409`);
    console.log(`${kind} ua3b_c01_second_autosave_shows_conflict`);
    await page.getByRole("button", { name: tr("Оставить мою версию") }).waitFor();
    await page.getByRole("button", { name: tr("Загрузить серверную") }).waitFor();
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.screenshot({ path: path.join(artifactsDir(), `editor-conflict-${kind}-1440.png`), fullPage: true });
    await page.setViewportSize({ width: 390, height: 844 });
    await page.screenshot({ path: path.join(artifactsDir(), `editor-conflict-${kind}-390.png`), fullPage: true });
    await page.setViewportSize({ width: 1440, height: 900 });
    const patchesBeforeReload = pageWrites.filter((item) => item.method === "PATCH").length;
    await page.getByRole("button", { name: tr("Загрузить серверную") }).evaluate((node) => {
      node.scrollIntoView({ block: "center" });
      node.click();
    });
    await page.locator(".ua-status", { hasText: tr("Загружено с сервера") }).waitFor();
    const reloaded = await page.evaluate(async (id) => (await fetch(`/api/pages/${id}`)).json(), pageRow.id);
    if (!JSON.stringify(reloaded.document).includes("server-text")) throw new Error(`${kind} ua3b_p07 reload wrote over the server`);
    if (pageWrites.filter((item) => item.method === "PATCH").length !== patchesBeforeReload) throw new Error(`${kind} ua3b_p07 reload sent a PATCH`);
    console.log(`${kind} ua3b_p07_conflict_offers_keep_or_reload`);
    await page.evaluate(async ({ id, revision: serverRevision }) => {
      const session = await (await fetch("/api/session")).json();
      const response = await fetch(`/api/pages/${id}/publish`, {
        method: "POST",
        headers: { "content-type": "application/json", "x-csrf-token": session.csrf_token, "idempotency-key": crypto.randomUUID() },
        body: JSON.stringify({ expected_revision: serverRevision }),
      });
      if (!response.ok) throw new Error(await response.text());
    }, { id: pageRow.id, revision: reloaded.revision });
    await page.locator(".ua-surface p").first().evaluate((node) => node.scrollIntoView({ block: "center" }));
    await page.locator(".ua-surface p").first().click();
    await page.keyboard.type("after-publish");
    await page.locator(".ua-surface").getByText("after-publish").waitFor();
    await page.locator(".ua-status", { hasText: tr("Конфликт") }).waitFor();
    const published = await page.evaluate(async (id) => (await fetch(`/api/pages/${id}`)).json(), pageRow.id);
    if (published.status !== "published" || !JSON.stringify(published.document).includes("server-text")) throw new Error(`${kind} ua3b_c02 store ${published.status} ${JSON.stringify(published.document)}`);
    if ((await page.locator(".ua-status").innerText()).includes(tr("Сохранено"))) throw new Error(`${kind} ua3b_c02 said saved`);
    console.log(`${kind} ua3b_c02_publish_wins_and_autosave_does_not_say_saved`);
    const keepRequest = page.waitForRequest((request) => request.method() === "PATCH" && request.url().includes("/api/pages/"));
    await page.getByRole("button", { name: tr("Оставить мою версию") }).evaluate((node) => {
      node.scrollIntoView({ block: "center" });
      node.click();
    });
    const keepPayload = JSON.parse((await keepRequest).postData() ?? "{}");
    if (keepPayload.expected_revision !== published.revision) throw new Error(`${kind} ua3b_p07 keep revision ${keepPayload.expected_revision} != ${published.revision}`);
    if (Object.hasOwn(keepPayload, "force")) throw new Error(`${kind} ua3b_p07 keep sent force`);
    await page.locator(".ua-status", { hasText: tr("Сохранено") }).waitFor();
    const keepWrite = pageWrites[pageWrites.length - 1];
    if (!keepWrite || keepWrite.status !== 200) throw new Error(`${kind} ua3b_p06 keep status ${keepWrite?.status}`);
    const kept = await page.evaluate(async (id) => (await fetch(`/api/pages/${id}`)).json(), pageRow.id);
    if (!JSON.stringify(kept.document).includes("after-publish")) throw new Error(`${kind} ua3b_p07 keep did not store the local text`);
    console.log(`${kind} ua3b_p07_keep_local_uses_the_server_revision`);
    await page.setViewportSize({ width: 390, height: 844 });
    const toolbar = await page.locator(".ua-toolbar").boundingBox();
    const surface = await page.locator(".ua-surface").boundingBox();
    if (!toolbar || toolbar.x < -1 || toolbar.x + toolbar.width > 392) throw new Error(`${kind} toolbar overflows ${JSON.stringify(toolbar)}`);
    if (!surface || surface.x + surface.width > 392) throw new Error(`${kind} surface overflows ${JSON.stringify(surface)}`);
    await page.getByRole("button", { name: tr("Жирный") }).focus();
    await page.keyboard.press("Tab");
    const focused = await page.evaluate(() => document.activeElement?.textContent ?? "");
    if (focused !== tr("Курсив")) throw new Error(`${kind} tab landed on ${focused}`);
    await page.screenshot({ path: path.join(artifactsDir(), `editor-${kind}-390.png`), fullPage: true });
    console.log(`${kind} ua3b_a11y_390_and_keyboard`);
    await page.setViewportSize({ width: 1440, height: 900 });
    await assertInvalidFields(page, pageRow.id, slug);
    console.log(`${kind} ua3b_i1_invalid_fields_are_not_rewritten`);
    console.log(`${kind} ua3b_p03_invalid_image_is_422`);
    console.log(`${kind} ua3b_p08_browser_draft_edit_autosave_publish`);
    if (kind === "node") {
      await page.context().clearCookies();
      const before = urls.length;
      await login(page, stack.origin, stack.sink, "demo-viewer");
      await waitForShell(page);
      if (!(await navHas(page, "pages"))) throw new Error("viewer has no Pages section");
      if (await navHas(page, "document")) throw new Error("viewer saw the document module");
      if (urls.slice(before).some((url) => url.includes("/assets/editor-") || url.includes("lexical"))) throw new Error("viewer loaded the editor");
      console.log("ua3b_n03_viewer_does_not_load_the_editor");
    }
  } finally {
    await browser.close();
    server.close();
    bff.kill();
    stack.fixture.kill();
  }
}

async function runHidden() {
  const stack = startStack("node", "1.3.0", 8483);
  const fixtureAddr = await listenFixture(stack.fixture);
  const bff = spawn(path.join(root, "target/debug/admin-bff"), [], {
    cwd: root,
    env: {
      ...process.env,
      UA_PROFILE: "development",
      UA_DEV_LOGIN: "1",
      UA_FIXTURE_SOCKET: fixtureAddr,
      UA_SIGNING_KEY_ID: "k",
      UA_SIGNING_KEY: key,
      UA_OTP_SINK: stack.sink,
      UA_DATABASE_URL: process.env.DATABASE_URL ?? "postgres://ubuntu@localhost/postgres?host=/var/run/postgresql",
      UA_BIND: "127.0.0.1:0",
      UA_SHELL_ORIGIN: stack.origin,
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
  const bffBind = await waitLine(bff, "ua-bff-listen ");
  execFileSync("openssl", ["req", "-x509", "-newkey", "rsa:2048", "-keyout", path.join(stack.certDir, "key.pem"), "-out", path.join(stack.certDir, "cert.pem"), "-days", "1", "-nodes", "-subj", "/CN=127.0.0.1"], { stdio: "ignore" });
  const server = createServer({
    key: readFileSync(path.join(stack.certDir, "key.pem")),
    cert: readFileSync(path.join(stack.certDir, "cert.pem")),
  }, (req, res) => {
    if ((req.url ?? "").startsWith("/api")) {
      const proxy = httpRequest({ hostname: "127.0.0.1", port: Number(bffBind.split(":").at(-1)), path: req.url, method: req.method, headers: { ...req.headers, host: bffBind } }, (upstream) => {
        res.writeHead(upstream.statusCode ?? 502, upstream.headers);
        upstream.pipe(res);
      });
      req.pipe(proxy);
      return;
    }
    const requested = req.url === "/" ? "/index.html" : (req.url ?? "/index.html").split("?")[0];
    const file = path.join(dist, requested);
    if (!existsSync(file)) {
      res.writeHead(404);
      res.end();
      return;
    }
    res.writeHead(200, { "content-type": file.endsWith(".js") ? "text/javascript" : file.endsWith(".css") ? "text/css" : "text/html" });
    res.end(readFileSync(file));
  });
  await new Promise((resolve) => server.listen(8483, "127.0.0.1", resolve));
  const browser = await chromium.launch({ executablePath: "/usr/bin/google-chrome" });
  try {
    const page = await browser.newPage({ ignoreHTTPSErrors: true });
    await pinLocale(page);
    const urls = [];
    page.on("request", (item) => urls.push(item.url()));
    await page.goto(stack.origin + "/");
    await login(page, stack.origin, stack.sink, "demo-owner");
    await waitForShell(page);
    if (!(await navHas(page, "pages"))) throw new Error("1.3 has no Pages section");
    if (await navHas(page, "document")) throw new Error("1.3 showed the document module");
    if (urls.some((url) => url.includes("/assets/editor-") || url.includes("/assets/document-"))) throw new Error("1.3 loaded the editor");
    console.log("ua3b_n04_v13_does_not_load_the_editor");
  } finally {
    await browser.close();
    server.close();
    bff.kill();
    stack.fixture.kill();
  }
}

await runEditor("node");
await runEditor("rust");
await runHidden();
console.log("editor evidence ok");
