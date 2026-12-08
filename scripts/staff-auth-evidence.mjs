import { execFileSync, spawn } from "node:child_process";
import { createHmac, randomBytes } from "node:crypto";
import { createServer } from "node:https";
import { request as httpRequest } from "node:http";
import { readFileSync, writeFileSync, mkdirSync, existsSync, chmodSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { chromium } from "playwright";
import { LOCALE, artifactsDir, pinLocale, tr } from "./lib/evidence.mjs";

const root = path.resolve(import.meta.dirname, "..");
// B01 evidence: release binaries with UA_PROFILE=production.
// A debug build refuses that profile (SEC-10). Build first:
//   cargo build --release --locked -p admin-bff --bin admin-bff --bin ua-staff-bootstrap
function releaseBin(name) {
  const file = path.join(root, "target/release", name);
  if (!existsSync(file)) {
    throw new Error(`missing ${file}; this script is release-only. cargo build --release --locked -p admin-bff --bin ${name}`);
  }
  return file;
}

const sha = execFileSync("git", ["rev-parse", "HEAD"], { cwd: root, encoding: "utf8" }).trim();
const short = sha.slice(0, 7);
const outDir = artifactsDir(`ua-sa-local-${short}`);
mkdirSync(outDir, { recursive: true });
const log = [];
const started = new Date().toISOString();
function note(line) {
  log.push(`${new Date().toISOString()} ${line}`);
}
note(`git rev-parse HEAD ${sha}`);
note(`git status before screenshots: ${JSON.stringify(execFileSync("git", ["status", "--porcelain"], { cwd: root, encoding: "utf8" }))}`);
note(`node ${process.version}`);
note(`playwright package 1.49.1`);

const work = mkdtempSync(path.join(tmpdir(), "ua-sa-"));
const sink = path.join(work, "sink");
mkdirSync(sink);
const password = `local-${randomBytes(9).toString("hex")}`;
const factorKey = randomBytes(32).toString("hex");
const passwordFile = path.join(work, "password.txt");
writeFileSync(passwordFile, password);
chmodSync(passwordFile, 0o600);
const dbName = `ua_sa_${randomBytes(4).toString("hex")}`;
try { execFileSync("dropdb", ["--if-exists", dbName], { stdio: "ignore" }); } catch { /* absent */ }
execFileSync("createdb", [dbName]);
const databaseUrl = `postgres://ubuntu@localhost/${dbName}?host=/var/run/postgresql`;

const bootstrap = spawn(releaseBin("ua-staff-bootstrap"), [
  "--login", "owner",
  "--password-file", passwordFile,
  "--sink-dir", sink,
], {
  cwd: root,
  env: { ...process.env, UA_DATABASE_URL: databaseUrl, UA_FACTOR_KEY: factorKey },
  stdio: ["ignore", "pipe", "pipe"],
});
let bootOut = "";
bootstrap.stdout.on("data", (chunk) => { bootOut += chunk.toString(); });
bootstrap.stderr.on("data", (chunk) => { bootOut += chunk.toString(); });
const bootCode = await new Promise((resolve) => bootstrap.on("exit", resolve));
if (bootCode !== 0) throw new Error(`bootstrap exit ${bootCode}`);
if (bootOut.includes("otpauth://") || bootOut.includes(password) || bootOut.includes(factorKey)) {
  throw new Error("bootstrap stdout contained secret material");
}
note("ua-staff-bootstrap exit 0; stdout had no otpauth URI, password, or factor key");

const fixtureRoot = path.join(work, "site");
mkdirSync(fixtureRoot);
const signing = "11".repeat(32);
const policy = JSON.stringify({ actors: { owner: ["page.read", "page.draft", "page.publish"] } });
const keys = JSON.stringify([{ id: "k", secret_hex: signing, not_before: 0, not_after: 9000000000 }]);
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
const origin = "https://localhost:8444";
const bff = spawn(releaseBin("admin-bff"), [], {
  cwd: root,
  env: {
    ...process.env,
    UA_PROFILE: "production",
    UA_DEV_LOGIN: "",
    UA_FACTOR_KEY: factorKey,
    UA_WEBAUTHN_RP_ID: "localhost",
    UA_WEBAUTHN_ORIGIN: origin,
    UA_CLIENT_IP_HEADER: "x-ua-client-ip",
    UA_SHELL_ORIGIN: origin,
    UA_FIXTURE_SOCKET: fixtureAddr,
    UA_SIGNING_KEY_ID: "k",
    UA_SIGNING_KEY: signing,
    UA_DATABASE_URL: databaseUrl,
    UA_BIND: "127.0.0.1:0",
  },
  stdio: ["ignore", "pipe", "pipe"],
});
bff.stderr.on("data", (chunk) => process.stderr.write(chunk));
const bffBind = await waitLine(bff, "ua-bff-listen ");
note(`bff listen ${bffBind}; profile production; dev login unset; factor key redacted`);

execFileSync("openssl", ["req", "-x509", "-newkey", "rsa:2048", "-keyout", path.join(work, "key.pem"), "-out", path.join(work, "cert.pem"), "-days", "1", "-nodes", "-subj", "/CN=localhost"], { stdio: "ignore" });
const dist = path.join(root, "packages/shell/dist");
const server = createServer({ key: readFileSync(path.join(work, "key.pem")), cert: readFileSync(path.join(work, "cert.pem")) }, (req, res) => {
  if ((req.url ?? "").startsWith("/api")) {
    const headers = { ...req.headers, host: bffBind, "x-ua-client-ip": req.socket.remoteAddress || "127.0.0.1" };
    const proxy = httpRequest({ hostname: "127.0.0.1", port: Number(bffBind.split(":").at(-1)), path: req.url, method: req.method, headers }, (upstream) => {
      const headers = { ...upstream.headers };
      res.writeHead(upstream.statusCode ?? 502, headers);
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
await new Promise((resolve) => server.listen(8444, "::", resolve));

function totp(secret, stepDelta = 0) {
  const counter = Math.floor(Date.now() / 1000 / 30) + stepDelta;
  const buf = Buffer.alloc(8);
  buf.writeBigUInt64BE(BigInt(counter));
  const mac = createHmac("sha1", secret).update(buf).digest();
  const offset = mac[19] & 0x0f;
  const bin = ((mac[offset] & 0x7f) << 24) | (mac[offset + 1] << 16) | (mac[offset + 2] << 8) | mac[offset + 3];
  return String(bin % 1000000).padStart(6, "0");
}
function base32Decode(value) {
  const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
  let buffer = 0;
  let bits = 0;
  const out = [];
  for (const char of value.replace(/=+$/g, "").toUpperCase()) {
    const index = alphabet.indexOf(char);
    if (index < 0) continue;
    buffer = (buffer << 5) | index;
    bits += 5;
    if (bits >= 8) {
      bits -= 8;
      out.push((buffer >> bits) & 0xff);
    }
  }
  return Buffer.from(out);
}
const uri = readFileSync(path.join(sink, "otpauth.txt"), "utf8").trim();
const secret = base32Decode(new URL(uri).searchParams.get("secret") ?? "");

const browser = await chromium.launch();
const shots = [];
try {
  const context = await browser.newContext({ ignoreHTTPSErrors: true });
  await pinLocale(context);
  const page = await context.newPage();
  page.on("response", (response) => {
    if (!response.url().includes("/api/auth/passkey") || response.request().method() !== "POST") return;
    void (async () => {
      const headers = await response.headersArray();
      const setCookies = headers.filter((header) => header.name.toLowerCase() === "set-cookie").map((header) => header.value.split("=")[0]);
      note(`passkey ${response.status()} set-cookie names ${setCookies.join(" | ")}`);
    })();
  });
  const client = await context.newCDPSession(page);
  await client.send("WebAuthn.enable");
  await client.send("WebAuthn.addVirtualAuthenticator", {
    options: {
      protocol: "ctap2",
      transport: "internal",
      hasResidentKey: true,
      hasUserVerification: true,
      isUserVerified: true,
      automaticPresenceSimulation: true,
    },
  });
  async function shot(name) {
    for (const width of [360, 1440]) {
      await page.setViewportSize({ width, height: width === 1440 ? 900 : 800 });
      const file = path.join(outDir, `${name}-${width}.png`);
      await page.screenshot({ path: file, fullPage: true });
      const overflow = await page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth + 1);
      if (overflow) throw new Error(`${name} overflows at ${width}`);
      shots.push(path.relative(root, file));
    }
  }
  await page.goto(origin);
  await page.getByRole("heading", { name: tr("Вход для сотрудников") }).waitFor();
  await shot("login");
  await page.getByLabel(tr("Логин")).fill("owner");
  await page.getByLabel(tr("Пароль")).fill(password);
  await page.getByRole("button", { name: tr("Войти") }).click();
  await page.getByRole("heading", { name: tr("Второй фактор") }).waitFor();
  await shot("factor");
  await page.getByRole("button", { name: tr("Код из приложения") }).click();
  let entered = false;
  for (const delta of [0, -1, 1]) {
    await page.getByLabel(tr("Код"), { exact: true }).fill(totp(secret, delta));
    await page.getByRole("button", { name: tr("Подтвердить") }).click();
    const outcome = await Promise.race([
      page.getByRole("button", { name: tr("Доступ"), exact: true }).waitFor({ timeout: 4000 }).then(() => "ok"),
      page.getByText(tr("Неверные данные.")).waitFor({ timeout: 4000 }).then(() => "bad"),
    ]).catch(() => "timeout");
    if (outcome === "ok") {
      entered = true;
      break;
    }
  }
  if (!entered) throw new Error("totp was rejected");
  await page.getByRole("button", { name: tr("Доступ"), exact: true }).click();
  await page.getByRole("heading", { name: tr("Факторы входа") }).waitFor();
  await shot("manage");
  await page.getByRole("button", { name: tr("Подключить приложение заново") }).click();
  await page.getByRole("heading", { name: tr("Подключение приложения") }).waitFor();
  await shot("enroll-totp");
  await page.getByRole("button", { name: tr("Доступ"), exact: true }).click();
  await page.getByRole("heading", { name: tr("Факторы входа") }).waitFor();
  await page.getByRole("button", { name: tr("Новые коды восстановления") }).click();
  await page.getByRole("heading", { name: tr("Коды восстановления") }).waitFor();
  await shot("recovery");
  await page.getByRole("button", { name: tr("Я сохранил коды") }).click();
  await page.getByRole("heading", { name: tr("Факторы входа") }).waitFor();
  await page.getByRole("button", { name: tr("Новый ключ доступа") }).click();
  await page.getByRole("heading", { name: tr("Новый ключ доступа") }).waitFor();
  await shot("enroll-passkey");
  await page.getByRole("button", { name: tr("Создать ключ") }).click();
  await page.getByRole("heading", { name: tr("Факторы входа") }).waitFor();
  await page.getByRole("button", { name: tr("Выйти") }).click();
  await page.getByRole("heading", { name: tr("Вход для сотрудников") }).waitFor();
  await page.getByLabel(tr("Логин")).fill("owner");
  await page.getByLabel(tr("Пароль")).fill(password);
  await page.getByRole("button", { name: tr("Войти") }).click();
  await page.getByRole("heading", { name: tr("Второй фактор") }).waitFor();
  await page.getByRole("button", { name: tr("Ключ доступа"), exact: true }).waitFor();
  await shot("choose");
  await page.getByRole("button", { name: tr("Ключ доступа"), exact: true }).click();
  await page.getByRole("button", { name: tr("Доступ"), exact: true }).waitFor();
  const cookies = await context.cookies(origin);
  const flags = cookies.map(({ name, secure, httpOnly, sameSite, path: cookiePath, domain }) => ({ name, secure, httpOnly, sameSite, path: cookiePath, domain }));
  const session = cookies.find((cookie) => cookie.name === "__Host-ua_session" && cookie.value);
  if (!session?.secure || !session.httpOnly || session.sameSite !== "Strict" || session.path !== "/") {
    throw new Error(`session cookie flags ${JSON.stringify(flags)}`);
  }
  note(`screenshots ${shots.length}`);
  note("virtual authenticator registered a passkey and completed a later login");
} finally {
  await browser.close();
  server.close();
  bff.kill();
  fixture.kill();
  try { execFileSync("dropdb", ["--if-exists", dbName], { stdio: "ignore" }); } catch { /* gone */ }
}
writeFileSync(path.join(outDir, "run.log"), [`started ${started}`, ...log, `finished ${new Date().toISOString()}`, `shots ${shots.length}`].join("\n") + "\n");
console.log(`staff screenshots ${shots.length} ${outDir}`);
