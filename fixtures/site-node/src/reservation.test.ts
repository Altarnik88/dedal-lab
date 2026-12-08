import assert from "node:assert/strict";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";
import { abortReservation, complete, idemFile, reserve } from "./reservation.ts";

async function dir(): Promise<string> {
  return mkdtemp(path.join(tmpdir(), "ua-idem-"));
}

test("24 parallel different payloads leave one owner and 23 mismatches", async () => {
  const root = await dir();
  const fail = { left: 0 };
  const results = await Promise.all(
    Array.from({ length: 24 }, (_, index) => {
      const file = idemFile(root, "k", "demo-editor", "POST", "/v1/pages", "same-key");
      return reserve(file, `hash-${index}`, fail, 50);
    }),
  );
  assert.equal(results.filter((item) => item.kind === "owner").length, 1);
  assert.equal(results.filter((item) => item.kind === "mismatch").length, 23);
  await rm(root, { recursive: true, force: true });
});

test("parallel same payload returns the stored response once", async () => {
  const root = await dir();
  const file = idemFile(root, "k", "demo-editor", "POST", "/v1/pages", "same-body");
  const fail = { left: 0 };
  let effects = 0;
  const results = await Promise.all(
    Array.from({ length: 8 }, async () => {
      const decision = await reserve(file, "hash-same", fail, 1000);
      if (decision.kind === "owner") {
        effects += 1;
        const response = { id: "page-1", revision: 1 };
        await complete(file, "hash-same", 201, response);
        return { status: 201, response };
      }
      return decision;
    }),
  );
  assert.equal(effects, 1);
  assert.equal(results.length, 8);
  for (const result of results) {
    if ("status" in result) assert.equal(result.status, 201);
    else assert.equal(result.kind, "replay");
  }
  await rm(root, { recursive: true, force: true });
});

test("a crashed reservation does not run a second effect", async () => {
  const root = await dir();
  const file = idemFile(root, "k", "demo-editor", "POST", "/v1/pages", "crashed");
  await writeFile(file, JSON.stringify({ bodyHash: "hash", phase: "reserved" }));
  const decision = await reserve(file, "hash", { left: 0 }, 20);
  assert.equal(decision.kind, "pending");
  await rm(root, { recursive: true, force: true });
});

test("reservation failure does not own the key and a retry can", async () => {
  const root = await dir();
  const file = idemFile(root, "k", "demo-editor", "POST", "/v1/pages", "retry");
  const fail = { left: 1 };
  assert.equal((await reserve(file, "hash", fail, 20)).kind, "unavailable");
  assert.equal((await reserve(file, "hash", fail, 20)).kind, "owner");
  await abortReservation(file);
  assert.equal((await reserve(file, "hash", fail, 20)).kind, "owner");
  await rm(root, { recursive: true, force: true });
});

test("stored file round trip", async () => {
  const root = await dir();
  const file = idemFile(root, "k", "a", "POST", "/v1/pages", "k1");
  assert.equal((await reserve(file, "h", { left: 0 }, 20)).kind, "owner");
  await complete(file, "h", 201, { id: "p", revision: 1 });
  const raw = JSON.parse(await readFile(file, "utf8")) as { phase: string; response: { id: string } };
  assert.equal(raw.phase, "done");
  assert.equal(raw.response.id, "p");
  await rm(root, { recursive: true, force: true });
});
