// Local stack for the browser gates: the site fixture and the admin BFF (dev login) on named PostgreSQL
// databases, and the built shell served over https with a throwaway certificate.
// Needs: cargo build --workspace, pnpm --filter @ua/shell build, openssl, psql, a PostgreSQL you may create databases in.
//   UA_PG=postgres://user:password@127.0.0.1:5432 node e2e/stack.mjs      (leave it running, gates read stack.json)
// Optional: UA_PORT (default 8474), CARGO_TARGET_DIR (default <repo>/target), UA_STACK_DIR (default <tmp>/ua-e2e-stack).
import { spawn, spawnSync } from "node:child_process";
import { createServer } from "node:https";
import { request as httpRequest } from "node:http";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const work = process.env.UA_STACK_DIR ?? path.join(os.tmpdir(), "ua-e2e-stack");
const target = process.env.CARGO_TARGET_DIR ?? path.join(root, "target");
const pg = process.env.UA_PG;
if (!pg) { console.error("Set UA_PG to a PostgreSQL server URL without a database name, e.g. postgres://user:password@127.0.0.1:5432"); process.exit(2); }
const port = Number(process.env.UA_PORT ?? 8474);
mkdirSync(work, { recursive: true });
const sink = path.join(work, "otp.txt");
for (const db of ["ua_e2e_site", "ua_e2e_admin"]) {
  spawnSync("psql", [`${pg}/postgres`, "-c", `DROP DATABASE IF EXISTS ${db} WITH (FORCE)`], { stdio: "ignore" });
  spawnSync("psql", [`${pg}/postgres`, "-c", `CREATE DATABASE ${db}`], { stdio: "ignore" });
}
// The dev site fixture trusts this fixed demo signing key (it is not a secret, the stack is local and throwaway).
const key = "11".repeat(32);
function waitLine(child, prefix) {
  return new Promise((resolve, reject) => {
    let buf = "";
    const on = (c) => { buf += c; const l = buf.split("\n").find((x) => x.includes(prefix)); if (l) { child.stdout.off("data", on); resolve(l.slice(l.indexOf(prefix) + prefix.length).trim()); } };
    child.stdout.on("data", on);
    child.on("exit", (code) => reject(new Error(`exit ${code} before ${prefix}\n${buf}`)));
  });
}
const fixture = spawn(path.join(target, "debug/site-fixture"), [], { env: { ...process.env, FIXTURE_PROTOCOL: "1.7.0", FIXTURE_DATABASE_URL: `${pg}/ua_e2e_site` }, stdio: ["ignore", "pipe", "pipe"] });
fixture.stderr.on("data", (c) => process.stderr.write("[fixture] " + c));
const fixtureAddr = await waitLine(fixture, "ua-fixture-listen ");
fixture.stdout.on("data", () => {});
const origin = `https://127.0.0.1:${port}`;
const bff = spawn(path.join(target, "debug/admin-bff"), [], {
  env: { ...process.env, UA_DEV_LOGIN: "1", UA_PROFILE: "development", UA_DATABASE_URL: `${pg}/ua_e2e_admin`, UA_SHELL_ORIGIN: origin, UA_OTP_SINK: sink,
    UA_FIXTURE_SOCKET: fixtureAddr, UA_FIXTURE_AUTHORITY: `http://${fixtureAddr}`, UA_SIGNING_KEY_ID: "k", UA_SIGNING_KEY: key, UA_BIND: "127.0.0.1:0" },
  stdio: ["ignore", "pipe", "pipe"],
});
bff.stderr.on("data", (c) => process.stderr.write("[bff] " + c));
const bffBind = await waitLine(bff, "ua-bff-listen ");
bff.stdout.on("data", () => {});
const bffPort = Number(bffBind.split(":").at(-1));
if (!existsSync(path.join(work, "cert.pem"))) spawnSync("openssl", ["req", "-x509", "-newkey", "rsa:2048", "-keyout", path.join(work, "key.pem"), "-out", path.join(work, "cert.pem"), "-days", "2", "-nodes", "-subj", "/CN=127.0.0.1"], { stdio: "ignore" });
const dist = path.join(root, "packages/shell/dist");
const types = { ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".woff2": "font/woff2", ".webp": "image/webp", ".png": "image/png", ".json": "application/json" };
createServer({ key: readFileSync(path.join(work, "key.pem")), cert: readFileSync(path.join(work, "cert.pem")) }, (req, res) => {
  const url = req.url ?? "/";
  if (url.startsWith("/api")) {
    const proxy = httpRequest({ hostname: "127.0.0.1", port: bffPort, path: url, method: req.method, headers: { ...req.headers, host: `127.0.0.1:${bffPort}` } }, (up) => { res.writeHead(up.statusCode ?? 502, up.headers); up.pipe(res); });
    req.pipe(proxy); proxy.on("error", () => { res.writeHead(502); res.end(); }); return;
  }
  const p = url.split("?")[0];
  let file = path.join(dist, p === "/" ? "/index.html" : decodeURIComponent(p));
  if (!file.startsWith(dist) || !existsSync(file)) file = path.join(dist, "index.html");
  res.writeHead(200, { "content-type": types[path.extname(file)] ?? "text/html" });
  res.end(readFileSync(file));
}).listen(port, "127.0.0.1", () => {
  writeFileSync(path.join(work, "stack.json"), JSON.stringify({ origin, sink, fixtureAddr, bffBind, adminDb: `${pg}/ua_e2e_admin` }));
  console.log("stack-ready", origin);
});
for (const signal of ["SIGTERM", "SIGINT"]) process.on(signal, () => { fixture.kill("SIGTERM"); bff.kill("SIGTERM"); setTimeout(() => process.exit(0), 300); });
