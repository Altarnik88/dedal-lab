import assert from "node:assert/strict";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";
import { claimSlug, readSlugOwner, releaseSlug, slugLockPath } from "./slug-lock.ts";

async function dir(): Promise<string> {
  return mkdtemp(path.join(tmpdir(), "ua-slug-"));
}

test("competing claims have one owner and do not overwrite", async () => {
  const root = await dir();
  const results = await Promise.all(
    Array.from({ length: 12 }, (_, index) => claimSlug(root, "alpha-one", `page-${index}`)),
  );
  assert.equal(results.filter(Boolean).length, 1);
  const owner = await readSlugOwner(root, "alpha-one");
  assert.equal(owner, `page-${results.indexOf(true)}`);
  const again = await Promise.all(
    Array.from({ length: 12 }, (_, index) => claimSlug(root, "alpha-one", `other-${index}`)),
  );
  assert.equal(again.every((won) => won === false), true);
  assert.equal(await readSlugOwner(root, "alpha-one"), owner);
  await rm(root, { recursive: true, force: true });
});

test("release frees the slug for a later owner and does not drop a different owner", async () => {
  const root = await dir();
  assert.equal(await claimSlug(root, "alpha-one", "page-a"), true);
  await releaseSlug(root, "alpha-one", "page-b");
  assert.equal(await readSlugOwner(root, "alpha-one"), "page-a");
  await releaseSlug(root, "alpha-one", "page-a");
  assert.equal(await readSlugOwner(root, "alpha-one"), null);
  assert.equal(await claimSlug(root, "alpha-one", "page-c"), true);
  assert.equal(await readSlugOwner(root, "alpha-one"), "page-c");
  await rm(root, { recursive: true, force: true });
});

test("wrong-owner release does not free or replace the lock while other claims run", async () => {
  const root = await dir();
  assert.equal(await claimSlug(root, "alpha-one", "page-a"), true);
  let inspected = false;
  await releaseSlug(root, "alpha-one", "intruder", {
    afterInspection: async (owner) => {
      inspected = true;
      assert.equal(owner, "page-a");
      const claims = await Promise.all(
        Array.from({ length: 12 }, (_, index) => claimSlug(root, "alpha-one", `new-${index}`)),
      );
      assert.equal(claims.some(Boolean), false);
      assert.equal(await readSlugOwner(root, "alpha-one"), "page-a");
    },
  });
  assert.equal(inspected, true);
  assert.equal(await readSlugOwner(root, "alpha-one"), "page-a");
  assert.equal(await claimSlug(root, "alpha-one", "new-0"), false);
  await rm(root, { recursive: true, force: true });
});

test("owning release keeps the lock through inspection and then frees it", async () => {
  const root = await dir();
  assert.equal(await claimSlug(root, "alpha-one", "page-a"), true);
  await releaseSlug(root, "alpha-one", "page-a", {
    afterInspection: async (owner) => {
      assert.equal(owner, "page-a");
      const claims = await Promise.all(
        Array.from({ length: 12 }, (_, index) => claimSlug(root, "alpha-one", `new-${index}`)),
      );
      assert.equal(claims.some(Boolean), false);
      assert.equal(await readSlugOwner(root, "alpha-one"), "page-a");
    },
  });
  assert.equal(await readSlugOwner(root, "alpha-one"), null);
  assert.equal(await claimSlug(root, "alpha-one", "page-c"), true);
  assert.equal(await readSlugOwner(root, "alpha-one"), "page-c");
  await rm(root, { recursive: true, force: true });
});

test("an empty or unreadable lock is not claimed and not removed", async () => {
  const root = await dir();
  const lock = slugLockPath(root, "alpha-one");
  await mkdir(lock, { recursive: true });
  await writeFile(path.join(lock, "owner"), "");
  assert.equal(await claimSlug(root, "alpha-one", "page-x"), false);
  await releaseSlug(root, "alpha-one", "page-x");
  await releaseSlug(root, "alpha-one", "page-a");
  assert.equal(await claimSlug(root, "alpha-one", "page-y"), false);
  await writeFile(path.join(lock, "owner"), "{");
  assert.equal(await claimSlug(root, "alpha-one", "page-z"), false);
  await releaseSlug(root, "alpha-one", "page-z");
  assert.equal(await claimSlug(root, "alpha-one", "page-z"), false);
  await rm(root, { recursive: true, force: true });
});

test("a crash after claim and before the page write keeps the lock", async () => {
  const root = await dir();
  assert.equal(await claimSlug(root, "alpha-one", "page-crashed"), true);
  assert.equal(await claimSlug(root, "alpha-one", "page-next"), false);
  assert.equal(await readSlugOwner(root, "alpha-one"), "page-crashed");
  await rm(root, { recursive: true, force: true });
});
