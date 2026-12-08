import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";
import assert from "node:assert/strict";
import { archiveMedia, ensureMedia, listMedia, readMedia, writeMedia, type MediaMeta } from "./media-store.ts";

test("overlapping archives of one id do not lose the temp file", async () => {
  const root = await mkdtemp(path.join(tmpdir(), "ua-media-"));
  try {
    await ensureMedia(root);
    const meta: MediaMeta = {
      id: "obj-1",
      sha256: "ab",
      mime: "image/jpeg",
      width: 2,
      height: 2,
      byteLength: 3,
      status: "stored",
    };
    await writeMedia(root, meta, Buffer.from([1, 2, 3]));
    let enoent = 0;
    for (let round = 0; round < 40; round += 1) {
      meta.status = "stored";
      await writeMedia(root, meta, Buffer.from([1, 2, 3]));
      const results = await Promise.allSettled([archiveMedia(root, meta.id), archiveMedia(root, meta.id), archiveMedia(root, meta.id)]);
      for (const result of results) {
        if (result.status === "rejected") {
          const code = (result.reason as { code?: string }).code;
          if (code === "ENOENT") enoent += 1;
          else throw result.reason;
        }
      }
    }
    assert.equal(enoent, 0);
    const listed = await listMedia(root);
    assert.equal(listed.length, 0);
    const stored = await readMedia(root, meta.id);
    assert.equal(stored?.meta.status, "archived");
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});
