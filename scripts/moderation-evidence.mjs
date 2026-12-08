// Staff queue: list, detail, next, decide. A honeypot refusal stores nothing.
import { spawn, execFileSync } from "node:child_process";
import { createServer } from "node:https";
import { request as httpRequest } from "node:http";
import { mkdtempSync, readFileSync, existsSync, mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { chromium } from "playwright";
import { LOCALE, artifactsDir, pinLocale, tr } from "./lib/evidence.mjs";

const root = path.resolve(import.meta.dirname, "..");
const dist = path.join(root, "packages/shell/dist");
const evidence = artifactsDir();
const key = "11".repeat(32);
const policy = JSON.stringify({
  actors: {
    "demo-owner": ["page.read", "page.draft", "page.publish", "page.document", "media.read", "media.upload", "media.archive", "media.derive", "moderation.read", "moderation.decide", "moderation.submit"],
    "demo-editor": ["page.read", "page.draft", "moderation.read"],
    "demo-viewer": ["page.read"],
    "guest-1": ["moderation.submit"],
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

function startFixture(kind, protocol, certDir) {
  const fixtureRoot = path.join(certDir, "site");
  return kind === "node"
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
}

async function login(page, origin, sink) {
  await page.goto(origin + "/");
  await page.evaluate(() => sessionStorage.clear());
  await page.fill("input[name=actor]", "demo-owner");
  await page.getByRole("button", { name: tr("Запросить код") }).click();
  await page.fill("input[name=code]", await readCodeFor(sink, "demo-owner"));
  await page.getByRole("button", { name: tr("Войти") }).click();
  await page.getByRole("button", { name: tr("Страницы") }).waitFor();
}

async function withStack(kind, protocol, httpsPort, run) {
  const certDir = mkdtempSync(path.join(tmpdir(), "ua-moderation-"));
  const sink = path.join(certDir, "otp.txt");
  const origin = `https://127.0.0.1:${httpsPort}`;
  const fixture = startFixture(kind, protocol, certDir);
  fixture.stderr.on("data", (chunk) => process.stderr.write(chunk));
  const fixtureAddr = await waitLine(fixture, "ua-fixture-listen ");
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
      UA_DATABASE_URL: process.env.DATABASE_URL ?? "postgres://ubuntu@localhost/postgres?host=/var/run/postgresql",
      UA_BIND: "127.0.0.1:0",
      UA_SHELL_ORIGIN: origin,
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
  bff.stderr.on("data", (chunk) => process.stderr.write(chunk));
  const bffBind = await waitLine(bff, "ua-bff-listen ");
  execFileSync("openssl", ["req", "-x509", "-newkey", "rsa:2048", "-keyout", path.join(certDir, "key.pem"), "-out", path.join(certDir, "cert.pem"), "-days", "1", "-nodes", "-subj", "/CN=127.0.0.1"], { stdio: "ignore" });
  const server = createServer({
    key: readFileSync(path.join(certDir, "key.pem")),
    cert: readFileSync(path.join(certDir, "cert.pem")),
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
  const browser = await chromium.launch();
  try {
    await run({ origin, sink, browser });
  } finally {
    await browser.close();
    server.close();
    bff.kill();
    fixture.kill();
  }
}

async function issueToken(page) {
  const issued = await page.evaluate(async () => {
    const session = await (await fetch("/api/session")).json();
    const response = await fetch("/api/moderation/form-token", { headers: { "x-csrf-token": session.csrf_token } });
    return { status: response.status, payload: await response.json() };
  });
  if (issued.status !== 200 || !issued.payload.token) throw new Error(`form token ${issued.status} ${JSON.stringify(issued.payload)}`);
  return issued.payload.token;
}

async function submit(page, body, extra = {}) {
  return page.evaluate(async ({ body, extra }) => {
    const session = await (await fetch("/api/session")).json();
    const response = await fetch("/api/moderation/items", {
      method: "POST",
      headers: { "content-type": "application/json", "x-csrf-token": session.csrf_token, "idempotency-key": crypto.randomUUID() },
      body: JSON.stringify({ author: "guest-1", body, filled_ms: 0, client_key: "ip-fixture-1", ...extra }),
    });
    return { status: response.status, payload: await response.json() };
  }, { body, extra });
}

async function runQueue(kind) {
  const httpsPort = kind === "node" ? 8491 : 8492;
  await withStack(kind, "1.5.0", httpsPort, async ({ origin, sink, browser }) => {
    const page = await browser.newPage({ ignoreHTTPSErrors: true, viewport: { width: 1440, height: 900 } });
    await pinLocale(page);
    const urls = [];
    page.on("request", (item) => urls.push(item.url()));
    await login(page, origin, sink);
    const honeypot = await submit(page, "clean", { company_website: ["https://spam.example"] });
    if (honeypot.status !== 422 || honeypot.payload.code !== "honeypot_triggered") throw new Error(`${kind} honeypot ${honeypot.status} ${JSON.stringify(honeypot.payload)}`);
    const firstToken = await issueToken(page);
    const secondToken = await issueToken(page);
    await new Promise((resolve) => setTimeout(resolve, 3200));
    const first = await submit(page, "первая запись", { form_token: firstToken });
    const second = await submit(page, "вторая запись", { form_token: secondToken });
    if (first.status !== 201 || second.status !== 201) throw new Error(`${kind} submit ${first.status} ${second.status}`);
    const before = await page.evaluate(async () => (await fetch("/api/moderation/items")).json());
    if (before.items.length !== 2) throw new Error(`${kind} stored ${before.items.length}`);
    await page.getByRole("button", { name: tr("Очередь") }).click();
    await page.getByRole("heading", { name: tr("Очередь") }).waitFor();
    if (!urls.some((url) => url.includes("moderation"))) throw new Error(`${kind} moderation chunk was not requested`);
    const seen = new Set();
    seen.add((await page.locator(".ua-item").innerText()).trim());
    await page.getByRole("button", { name: tr("Следующий") }).click();
    await page.locator(".ua-status", { hasText: tr("Следующий") }).waitFor();
    seen.add((await page.locator(".ua-item").innerText()).trim());
    if (!seen.has("первая запись") || !seen.has("вторая запись")) throw new Error(`${kind} next missed an item ${[...seen].join("|")}`);
    mkdirSync(evidence, { recursive: true });
    await page.screenshot({ path: path.join(evidence, `moderation-${kind}-1440.png`) });
    await page.setViewportSize({ width: 390, height: 844 });
    await page.screenshot({ path: path.join(evidence, `moderation-${kind}-390.png`) });
    await page.getByRole("button", { name: tr("Одобрить") }).click();
    await page.getByText(tr("Решение записано")).waitFor();
    const after = await page.evaluate(async () => (await fetch("/api/moderation/items")).json());
    if (after.items.length !== 1) throw new Error(`${kind} pending after decide ${after.items.length}`);
    console.log(`${kind} ua4_p01_pending_item_lists_and_gets`);
    console.log(`${kind} ua4_p04_moderation_queue_next_and_decide`);
  });
}

async function runHidden(kind) {
  const httpsPort = kind === "node" ? 8493 : 8494;
  await withStack(kind, "1.4.0", httpsPort, async ({ origin, sink, browser }) => {
    const page = await browser.newPage({ ignoreHTTPSErrors: true });
    await pinLocale(page);
    const urls = [];
    page.on("request", (item) => urls.push(item.url()));
    await login(page, origin, sink);
    if (await page.getByRole("button", { name: tr("Очередь") }).count() !== 0) throw new Error(`${kind} showed the queue on protocol 1.4`);
    if (urls.some((url) => url.includes("moderation"))) throw new Error(`${kind} requested the moderation chunk`);
    console.log(`${kind} ua4_n03_v14_fixture_hides_moderation`);
  });
}

await runQueue("node");
await runQueue("rust");
await runHidden("node");
await runHidden("rust");
console.log("moderation evidence ok");
