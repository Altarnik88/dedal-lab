import { execFileSync, spawn } from "node:child_process";
import { createServer } from "node:https";
import { request as httpRequest } from "node:http";
import { readFileSync, writeFileSync, mkdirSync, existsSync } from "node:fs";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { chromium } from "playwright";
import { LOCALE, artifactsDir, pinLocale, tr, navHas, openNav, waitForShell } from "./lib/evidence.mjs";

const root = path.resolve(import.meta.dirname, "..");
const outDir = artifactsDir();
mkdirSync(outDir, { recursive: true });
const certDir = mkdtempSync(path.join(tmpdir(), "ua-tls-"));
const sink = path.join(certDir, "otp.txt");
const fixtureRoot = path.join(certDir, "site");
mkdirSync(fixtureRoot);

const key = "11".repeat(32);
const policy = JSON.stringify({
  actors: {
    "demo-owner": ["page.read", "page.draft", "page.publish"],
    "demo-editor": ["page.read", "page.draft"],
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

const fixture = spawn("node", ["--experimental-strip-types", "fixtures/site-node/src/server.ts"], {
  cwd: root,
  env: { ...process.env, FIXTURE_ROOT: fixtureRoot, FIXTURE_PROTOCOL: "1.1.0", FIXTURE_KEYS: keys, FIXTURE_POLICY: policy, PORT: "0" },
  stdio: ["ignore", "pipe", "pipe"],
});
const fixtureAddr = await waitLine(fixture, "ua-fixture-listen ");

try { execFileSync("createdb", ["ua_shot"], { stdio: "ignore" }); } catch { /* exists */ }

const bff = spawn(path.join(root, "target/debug/admin-bff"), [], {
  cwd: root,
  env: {
    ...process.env,
    UA_PROFILE: "development",
    UA_DEV_LOGIN: "1",
    UA_FIXTURE_SOCKET: fixtureAddr,
    UA_SIGNING_KEY_ID: "k",
    UA_SIGNING_KEY: key,
    UA_OTP_SINK: sink,
    UA_DATABASE_URL: process.env.DATABASE_URL ?? "postgres://ubuntu@localhost/ua_shot?host=/var/run/postgresql",
    UA_BIND: "127.0.0.1:0",
    UA_SHELL_ORIGIN: "https://127.0.0.1:8443",
  },
  stdio: ["ignore", "pipe", "pipe"],
});
bff.stderr.on("data", (chunk) => process.stderr.write(chunk));
const bffBind = await waitLine(bff, "ua-bff-listen ");

execFileSync("openssl", ["req", "-x509", "-newkey", "rsa:2048", "-keyout", path.join(certDir, "key.pem"), "-out", path.join(certDir, "cert.pem"), "-days", "1", "-nodes", "-subj", "/CN=127.0.0.1"], { stdio: "ignore" });

const dist = path.join(root, "packages/shell/dist");
const httpsPort = 8443;
const server = createServer({ key: readFileSync(path.join(certDir, "key.pem")), cert: readFileSync(path.join(certDir, "cert.pem")) }, (req, res) => {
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

async function readCodeFor(actor) {
  for (let attempt = 0; attempt < 50; attempt += 1) {
    try {
      const [who, code] = readFileSync(sink, "utf8").trim().split(/\s+/);
      if (who === actor && code && code.length >= 32) return code;
    } catch {
      // the sink is replaced only after the BFF accepts the start request
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(`otp sink was not written for ${actor}`);
}

const browser = await chromium.launch();
try {
const context = await browser.newContext({ ignoreHTTPSErrors: true });
await pinLocale(context);
const page = await context.newPage();
const requests = [];
let pagesOpened = false;
page.on("request", (item) => {
  requests.push({ url: item.url(), at: Date.now(), resourceType: item.resourceType(), beforePages: !pagesOpened });
});

async function shot(name, width) {
  await page.setViewportSize({ width, height: width === 1440 ? 900 : 844 });
  await page.screenshot({ path: path.join(outDir, `${name}-${width}.png`), fullPage: true });
}

await page.goto("https://127.0.0.1:8443/");
const beforePages = () => requests.filter((item) => item.url.includes("/assets/pages-") && item.beforePages).length;
const before = beforePages();
await shot("login", 1440);
await shot("login", 390);
await page.fill("input[name=actor]", "demo-viewer");
await page.getByRole("button", { name: tr("Запросить код") }).click();
const viewerCode = await readCodeFor("demo-viewer");
await page.fill("input[name=code]", viewerCode);
await page.getByRole("button", { name: tr("Войти") }).click();
await waitForShell(page);
if (!(await navHas(page, "pages"))) throw new Error("viewer has no Pages section");
if (beforePages() !== before) throw new Error("pages chunk loaded before the module was opened");
const startupBytes = requests.filter((item) => item.beforePages).reduce((sum, item) => sum + item.url.length, 0);
void startupBytes;
pagesOpened = true;
await openNav(page, "pages");
await page.getByRole("button", { name: tr("Попросить черновик") }).click();
await page.getByText(/Сервер отказал|The server refused/).waitFor();
const cookies = await context.cookies("https://127.0.0.1:8443/");
const session = cookies.find((cookie) => cookie.name === "__Host-ua_session");
if (!session) throw new Error("browser did not store __Host-ua_session over HTTPS");
if (!session.secure || !session.httpOnly || session.sameSite !== "Strict" || session.path !== "/") {
  throw new Error(`cookie attributes ${JSON.stringify(session)}`);
}
const missingCsrf = await page.evaluate(async () => {
  const response = await fetch("/api/pages", {
    method: "POST",
    headers: { "content-type": "application/json", "idempotency-key": "browser-no-csrf" },
    body: JSON.stringify({ title: "T", slug: "browser-no-csrf", body: "b" }),
  });
  return response.status;
});
if (missingCsrf !== 403) throw new Error(`browser missing CSRF status ${missingCsrf}`);
await shot("denied", 1440);
await shot("denied", 390);

await context.clearCookies();
await page.goto("https://127.0.0.1:8443/");
await page.fill("input[name=actor]", "demo-owner");
await page.getByRole("button", { name: tr("Запросить код") }).click();
const ownerCode = await readCodeFor("demo-owner");
await page.fill("input[name=code]", ownerCode);
await page.getByRole("button", { name: tr("Войти") }).click();
await openNav(page, "pages");
await page.getByRole("button", { name: tr("Новый черновик") }).click();
await page.locator("input").nth(0).fill("Конфликт");
await page.locator("input").nth(1).fill("konflikt");
await page.locator("textarea").fill("текст");
const saved = page.waitForResponse((response) => response.url().includes("/api/pages") && response.request().method() === "POST");
await page.getByRole("button", { name: tr("Сохранить черновик") }).click();
const savedResponse = await saved;
if (!savedResponse.ok()) {
  throw new Error(`save failed ${savedResponse.status()} ${await savedResponse.text()}`);
}
const publish = page.getByRole("button", { name: tr("Опубликовать") });
await page.evaluate(async () => {
  const session = await fetch("/api/session").then((response) => response.json());
  const pages = await fetch("/api/pages").then((response) => response.json());
  const page = pages.pages[0];
  await fetch(`/api/pages/${page.id}/publish`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-csrf-token": session.csrf_token, "idempotency-key": "shot-publish" },
    body: JSON.stringify({ expected_revision: page.revision }),
  });
});
await publish.click();
await page.getByText(/Конфликт записи|Write conflict/).waitFor();
await shot("conflict", 1440);
await shot("conflict", 390);

const pagesBefore = requests.filter((item) => item.url.includes("/assets/pages-") && item.beforePages);
const pagesAfter = requests.filter((item) => item.url.includes("/assets/pages-") && !item.beforePages);
writeFileSync(path.join(outDir, "network.json"), JSON.stringify({
  pagesBefore,
  pagesAfter,
  startup: requests.filter((item) => item.beforePages).map(({ url, at, resourceType }) => ({ url, at, resourceType })),
}, null, 2));
if (pagesBefore.length !== 0) throw new Error("pages chunk was preloaded");
if (pagesAfter.length < 1) throw new Error("pages chunk was not requested after open");

console.log("screenshots written", outDir);
} finally {
  await browser.close();
  server.close();
  bff.kill();
  fixture.kill();
}
