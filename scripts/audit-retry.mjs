// ua_p05_shell_retries_same_idempotency_key_after_audit_503
// Clicks the real draft-save control twice after one injected audit failure.
import { execFileSync, spawn } from "node:child_process";
import { createServer } from "node:https";
import { request as httpRequest } from "node:http";
import { mkdtempSync, readFileSync, readdirSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { chromium } from "playwright";
import { LOCALE, artifactsDir, pinLocale, tr } from "./lib/evidence.mjs";

const root = path.resolve(import.meta.dirname, "..");
const dist = path.join(root, "packages/shell/dist");
if (!existsSync(path.join(dist, "index.html"))) {
  throw new Error("shell dist is missing; run pnpm --filter @ua/shell build");
}
const databaseUrl = process.env.DATABASE_URL ?? "postgres://ubuntu@localhost/postgres?host=/var/run/postgresql";
const certDir = mkdtempSync(path.join(tmpdir(), "ua-retry-"));
const sink = path.join(certDir, "otp.txt");
const fixtureRoot = path.join(certDir, "site");
const origin = "https://127.0.0.1:8444";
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
    UA_DATABASE_URL: databaseUrl,
    UA_BIND: "127.0.0.1:0",
    UA_SHELL_ORIGIN: origin,
    UA_AUDIT_FAULTS: "3",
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
    const proxy = httpRequest({
      hostname: "127.0.0.1",
      port: Number(bffBind.split(":").at(-1)),
      path: req.url,
      method: req.method,
      headers: { ...req.headers, host: bffBind },
    }, (upstream) => {
      res.writeHead(upstream.statusCode ?? 502, upstream.headers);
      upstream.pipe(res);
    });
    req.pipe(proxy);
    proxy.on("error", () => {
      if (!res.headersSent) res.writeHead(502);
      res.end();
    });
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
await new Promise((resolve) => server.listen(8444, "127.0.0.1", resolve));

const browser = await chromium.launch();
try {
  const page = await browser.newPage({ ignoreHTTPSErrors: true });
  await pinLocale(page);
  const saves = [];
  page.on("response", (response) => {
    const request = response.request();
    if (request.method() !== "POST" || new URL(response.url()).pathname !== "/api/pages") return;
    saves.push({
      key: request.headers()["idempotency-key"] ?? "",
      status: response.status(),
      body: request.postData() ?? "",
    });
  });
  await page.goto(`${origin}/`);
  await page.fill("input[name=actor]", "demo-editor");
  await page.getByRole("button", { name: tr("Запросить код") }).click();
  const code = await readCode(sink);
  await page.fill("input[name=code]", code);
  await page.getByRole("button", { name: tr("Войти") }).click();
  await page.getByRole("button", { name: tr("Страницы") }).click();
  await page.getByRole("button", { name: tr("Новый черновик") }).click();
  const slug = `retry-${Date.now().toString(36)}`;
  await page.locator("input").nth(0).fill("Повтор");
  await page.locator("input").nth(1).fill(slug);
  await page.locator("textarea").fill("тот же текст");
  await page.getByRole("button", { name: tr("Сохранить черновик") }).click();
  await page.getByText(tr("Не подтверждено")).waitFor();
  if (saves.length !== 1 || saves[0].status !== 503) {
    throw new Error(`first save ${JSON.stringify(saves)}`);
  }
  await page.getByRole("button", { name: tr("Сохранить черновик") }).click();
  await waitFor(() => saves.length === 2 && saves[1].status === 201, `second save ${JSON.stringify(saves)}`);
  if (!saves[0].key || saves[0].key !== saves[1].key) {
    throw new Error(`idempotency keys differ ${saves[0].key} ${saves[1].key}`);
  }
  if (saves[0].body !== saves[1].body) throw new Error("retry changed the payload");
  const listed = await page.evaluate(async () => {
    const response = await fetch("/api/pages");
    return response.json();
  });
  const pageDoc = listed.pages.find((item) => item.slug === slug);
  if (!pageDoc) throw new Error(`page missing from list ${JSON.stringify(listed)}`);
  const files = readdirSync(path.join(fixtureRoot, "content")).filter((name) => name.endsWith(".json"));
  if (files.length !== 1) throw new Error(`fixture page files ${files.length}`);
  const audit = execFileSync("psql", [
    databaseUrl,
    "-v",
    "ON_ERROR_STOP=1",
    "-At",
    "-c",
    `SELECT revision::text || '|' || result FROM audit_events WHERE resource = 'page:${pageDoc.id}' AND result = 'created'`,
  ], { encoding: "utf8" }).trim();
  if (audit !== `${pageDoc.revision}|created`) {
    throw new Error(`audit row ${JSON.stringify(audit)} for revision ${pageDoc.revision}`);
  }
  console.log("ua_p05_shell_retries_same_idempotency_key_after_audit_503", saves[0].key, pageDoc.id, audit);
} finally {
  await browser.close();
  server.close();
  fixture.kill();
  bff.kill();
}

async function waitFor(predicate, message) {
  for (let attempt = 0; attempt < 50; attempt += 1) {
    if (predicate()) return;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(message);
}

async function readCode(file) {
  for (let attempt = 0; attempt < 40; attempt += 1) {
    try {
      const code = readFileSync(file, "utf8").trim().split(/\s+/).at(-1) ?? "";
      if (code.length >= 32) return code;
    } catch {
      // sink not written yet
    }
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  throw new Error("otp sink was not written");
}
