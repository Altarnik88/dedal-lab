// Owner upload, list, and archive in the browser against both fixtures.
// The media chunk is requested only after «Медиа» is opened.
import { spawn } from "node:child_process";
import { createServer } from "node:https";
import { request as httpRequest } from "node:http";
import { mkdtempSync, readFileSync, writeFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { chromium } from "playwright";
import { LOCALE, artifactsDir, pinLocale, tr } from "./lib/evidence.mjs";

const root = path.resolve(import.meta.dirname, "..");
const jpegPath = path.join(root, "fixtures/synthetic/tiny.jpg");
if (!existsSync(jpegPath)) throw new Error("fixtures/synthetic/tiny.jpg is missing");
const dist = path.join(root, "packages/shell/dist");
if (!existsSync(path.join(dist, "index.html"))) throw new Error("shell dist is missing");

const key = "11".repeat(32);
const policy = JSON.stringify({
  actors: {
    "demo-owner": ["page.read", "page.draft", "page.publish", "media.read", "media.upload", "media.archive", "media.derive"],
    "demo-editor": ["page.read", "page.draft", "media.read"],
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

async function runFixture(kind) {
  const certDir = mkdtempSync(path.join(tmpdir(), "ua-media-"));
  const sink = path.join(certDir, "otp.txt");
  const fixtureRoot = path.join(certDir, "site");
  const httpsPort = kind === "node" ? 8461 : 8462;
  const origin = `https://127.0.0.1:${httpsPort}`;
  const fixture = kind === "node"
    ? spawn("node", ["--experimental-strip-types", "fixtures/site-node/src/server.ts"], {
        cwd: root,
        env: {
          ...process.env,
          FIXTURE_ROOT: fixtureRoot,
          FIXTURE_PROTOCOL: "1.3.0",
          FIXTURE_KEYS: keys,
          FIXTURE_POLICY: policy,
          PORT: "0",
        },
        stdio: ["ignore", "pipe", "pipe"],
      })
    : spawn(path.join(root, "target/debug/site-fixture"), [], {
        cwd: root,
        env: { ...process.env, FIXTURE_PROTOCOL: "1.3.0" },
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
      UA_DATABASE_URL: process.env.DATABASE_URL ?? "postgres://ubuntu@localhost/postgres?host=/var/run/postgresql",
      UA_BIND: "127.0.0.1:0",
      UA_SHELL_ORIGIN: origin,
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
  bff.stderr.on("data", (chunk) => process.stderr.write(chunk));
  const bffBind = await waitLine(bff, "ua-bff-listen ");
  const { execFileSync } = await import("node:child_process");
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
    const page = await browser.newPage({ ignoreHTTPSErrors: true });
    await pinLocale(page);
    const urls = [];
    page.on("request", (item) => urls.push(item.url()));
    await page.goto(origin + "/");
    await page.fill("input[name=actor]", "demo-owner");
    await page.getByRole("button", { name: tr("Запросить код") }).click();
    const code = await readCodeFor(sink, "demo-owner");
    await page.fill("input[name=code]", code);
    await page.getByRole("button", { name: tr("Войти") }).click();
    await page.getByRole("button", { name: tr("Медиа") }).waitFor();
    if (urls.some((url) => url.includes("/assets/media-"))) {
      throw new Error(`${kind} loaded the media chunk before it was opened`);
    }
    await page.getByRole("button", { name: tr("Медиа") }).click();
    await page.locator("input[type=file]").setInputFiles(jpegPath);
    await page.getByRole("button", { name: tr("Загрузить") }).click();
    await page.getByText(tr("Сохранено")).waitFor();
    await page.getByRole("listitem").first().waitFor();
    if (urls.some((url) => url.includes("/assets/media-")) === false) {
      throw new Error(`${kind} did not request the media chunk after open`);
    }
    await page.locator("select").selectOption("thumb");
    await page.locator("input[name=crop-x]").fill("0");
    await page.locator("input[name=crop-y]").fill("0");
    await page.locator("input[name=crop-w]").fill("1");
    await page.locator("input[name=crop-h]").fill("1");
    await page.getByRole("button", { name: tr("Производная") }).click();
    await page.getByText(tr("Готово thumb")).waitFor();
    await page.getByRole("button", { name: tr("В архив") }).click();
    await page.getByText(tr("В архиве")).waitFor();
    await page.getByRole("button", { name: tr("В архив") }).waitFor({ state: "detached" });
    if (!urls.some((url) => url.includes("/assets/media-"))) {
      throw new Error(`${kind} did not request the media chunk after open`);
    }
    const trace = { kind, media: urls.filter((url) => url.includes("/assets/media-")) };
    writeFileSync(path.join(artifactsDir(), `media-lazy-${kind}.json`), JSON.stringify(trace, null, 2));
    console.log(`${kind} media upload derive crop list archive ok`);
  } finally {
    await browser.close();
    server.close();
    bff.kill();
    fixture.kill();
  }
}

await runFixture("node");
await runFixture("rust");
