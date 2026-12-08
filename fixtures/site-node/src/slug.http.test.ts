import assert from "node:assert/strict";
import { spawn, type ChildProcess } from "node:child_process";
import { randomUUID } from "node:crypto";
import { mkdtemp, readdir, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { contentSha256, sign, type SignInput } from "./signature.ts";

const packageRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const secret = Buffer.alloc(32, 0x11);

async function start(extra: Record<string, string> = {}): Promise<{ port: number; root: string; child: ChildProcess }> {
  const root = await mkdtemp(path.join(tmpdir(), "ua-slug-http-"));
  const child = spawn(process.execPath, ["--experimental-strip-types", "src/server.ts"], {
    cwd: packageRoot,
    env: {
      ...process.env,
      FIXTURE_ROOT: root,
      FIXTURE_PROTOCOL: "1.1.0",
      PORT: "0",
      FIXTURE_KEYS: JSON.stringify([{ id: "k", secret_hex: "11".repeat(32), not_before: 0, not_after: 9_000_000_000 }]),
      FIXTURE_POLICY: JSON.stringify({
        actors: { "demo-editor": ["page.read", "page.draft", "page.publish"], "demo-owner": ["page.read", "page.draft", "page.publish"] },
      }),
      ...extra,
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
  const port = await new Promise<number>((resolve, reject) => {
    let buf = "";
    child.stdout?.on("data", (chunk: Buffer) => {
      buf += chunk.toString();
      const line = buf.split("\n").find((item) => item.startsWith("ua-fixture-listen "));
      if (line) resolve(Number(line.slice("ua-fixture-listen ".length).split(":")[1]));
    });
    child.on("exit", (code) => reject(new Error(`fixture exited ${code}`)));
  });
  return { port, root, child };
}

async function stop(child: ChildProcess, root: string): Promise<void> {
  child.kill();
  await rm(root, { recursive: true, force: true });
}

async function call(port: number, method: string, pathAndQuery: string, payload: unknown, idem: string): Promise<{ status: number; body: Record<string, unknown> }> {
  const raw = Buffer.from(JSON.stringify(payload));
  const issuedAt = Math.floor(Date.now() / 1000);
  const nonce = randomUUID();
  const input: SignInput = {
    keyId: "k",
    issuedAt,
    expiresAt: issuedAt + 60,
    nonce,
    actor: "demo-editor",
    capability: "page.draft",
    method,
    authority: `http://127.0.0.1:${port}`,
    pathAndQuery,
    body: raw,
    idempotencyKey: idem,
  };
  const response = await fetch(`http://127.0.0.1:${port}${pathAndQuery}`, {
    method,
    headers: {
      "content-type": "application/json",
      "ua-key-id": "k",
      "ua-actor": "demo-editor",
      "ua-capability": "page.draft",
      "ua-nonce": nonce,
      "ua-issued-at": String(issuedAt),
      "ua-expires-at": String(issuedAt + 60),
      "ua-content-sha256": contentSha256(raw),
      "ua-signature": sign(secret, input),
      "idempotency-key": idem,
    },
    body: raw,
  });
  return { status: response.status, body: await response.json() as Record<string, unknown> };
}

test("rename frees the previous slug for a new page", async () => {
  const fixture = await start();
  try {
    const created = await call(fixture.port, "POST", "/v1/pages", { title: "A", slug: "alpha-one", body: "b" }, "create-old");
    assert.equal(created.status, 201, JSON.stringify(created.body));
    const id = created.body.id;
    const renamed = await call(
      fixture.port,
      "PATCH",
      `/v1/pages/${id}`,
      { expected_revision: 1, title: "A", slug: "renamed-slug", body: "b" },
      "rename",
    );
    assert.equal(renamed.status, 200, JSON.stringify(renamed.body));
    assert.equal(renamed.body.slug, "renamed-slug");
    const reused = await call(fixture.port, "POST", "/v1/pages", { title: "B", slug: "alpha-one", body: "b" }, "create-again");
    assert.equal(reused.status, 201, JSON.stringify(reused.body));
    assert.notEqual(reused.body.id, id);
    const files = (await readdir(path.join(fixture.root, "content"))).filter((name) => name.endsWith(".json"));
    assert.equal(files.length, 2);
  } finally {
    await stop(fixture.child, fixture.root);
  }
});

test("a fault after the slug claim does not keep the unused slug", async () => {
  const fixture = await start({ FIXTURE_FAIL_AFTER_SLUG: "1" });
  try {
    const failed = await call(fixture.port, "POST", "/v1/pages", { title: "A", slug: "alpha-one", body: "b" }, "fail-once");
    assert.equal(failed.status, 500, JSON.stringify(failed.body));
    const files = (await readdir(path.join(fixture.root, "content"))).filter((name) => name.endsWith(".json"));
    assert.equal(files.length, 0);
    const created = await call(fixture.port, "POST", "/v1/pages", { title: "A", slug: "alpha-one", body: "b" }, "after-fault");
    assert.equal(created.status, 201, JSON.stringify(created.body));
    assert.equal(created.body.slug, "alpha-one");
  } finally {
    await stop(fixture.child, fixture.root);
  }
});

test("concurrent creates of one slug keep a single page", async () => {
  const fixture = await start();
  try {
    const results = await Promise.all(
      Array.from({ length: 8 }, (_, index) =>
        call(fixture.port, "POST", "/v1/pages", { title: "A", slug: "alpha-one", body: "b" }, `race-${index}`),
      ),
    );
    const created = results.filter((result) => result.status === 201);
    const taken = results.filter((result) => result.status === 409 && result.body.code === "slug_taken");
    assert.equal(created.length, 1, JSON.stringify(results.map((result) => result.status)));
    assert.equal(taken.length, 7);
    const files = (await readdir(path.join(fixture.root, "content"))).filter((name) => name.endsWith(".json"));
    assert.equal(files.length, 1);
  } finally {
    await stop(fixture.child, fixture.root);
  }
});
