import { mkdir, readFile, readdir, rename, rm, writeFile } from "node:fs/promises";
import path from "node:path";
import { randomUUID } from "node:crypto";

export interface MediaMeta {
  id: string;
  sha256: string;
  mime: string;
  width: number;
  height: number;
  byteLength: number;
  status: "stored" | "archived";
}

export async function ensureMedia(root: string): Promise<void> {
  await mkdir(path.join(root, "media", "objects"), { recursive: true });
  await mkdir(path.join(root, "media", "meta"), { recursive: true });
  await mkdir(path.join(root, "media", "tmp"), { recursive: true });
}

export async function writeMedia(root: string, meta: MediaMeta, bytes: Buffer): Promise<void> {
  const finalPath = path.join(root, "media", "objects", meta.sha256);
  const tmp = path.join(root, "media", "tmp", randomUUID());
  await writeFile(tmp, bytes);
  await rename(tmp, finalPath);
  const metaPath = path.join(root, "media", "meta", `${meta.id}.json`);
  const metaTmp = path.join(root, "media", "tmp", `${randomUUID()}.json`);
  await writeFile(metaTmp, JSON.stringify(meta));
  await rename(metaTmp, metaPath);
}

export async function readMedia(root: string, id: string): Promise<{ meta: MediaMeta; bytes: Buffer } | null> {
  if (!/^[0-9a-z-]{1,80}$/.test(id)) return null;
  try {
    const meta = JSON.parse(await readFile(path.join(root, "media", "meta", `${id}.json`), "utf8")) as MediaMeta;
    const bytes = await readFile(path.join(root, "media", "objects", meta.sha256));
    return { meta, bytes };
  } catch {
    return null;
  }
}

export async function listMedia(root: string): Promise<MediaMeta[]> {
  const dir = path.join(root, "media", "meta");
  let names: string[] = [];
  try {
    names = await readdir(dir);
  } catch {
    return [];
  }
  const items: MediaMeta[] = [];
  for (const name of names) {
    if (!name.endsWith(".json")) continue;
    const meta = JSON.parse(await readFile(path.join(dir, name), "utf8")) as MediaMeta;
    if (meta.status !== "archived") items.push(meta);
  }
  items.sort((a, b) => a.id.localeCompare(b.id));
  return items;
}

export async function mediaReferenced(root: string, mediaId: string): Promise<boolean> {
  let names: string[] = [];
  try {
    names = await readdir(path.join(root, "refs"));
  } catch {
    return false;
  }
  for (const name of names) {
    if (!name.endsWith(".json")) continue;
    const parsed = JSON.parse(await readFile(path.join(root, "refs", name), "utf8")) as { draft?: { media_id: string }[]; published?: { media_id: string }[] };
    if ([...(parsed.draft ?? []), ...(parsed.published ?? [])].some((item) => item.media_id === mediaId)) return true;
  }
  return false;
}

export async function archiveMedia(root: string, id: string): Promise<MediaMeta | null | "in_use"> {
  return withMediaLock(root, id, async () => {
  if (await mediaReferenced(root, id)) return "in_use";
  const found = await readMedia(root, id);
  if (!found) return null;
  found.meta.status = "archived";
  const metaPath = path.join(root, "media", "meta", `${id}.json`);
  const tmp = path.join(root, "media", "tmp", `${randomUUID()}.json`);
  await writeFile(tmp, JSON.stringify(found.meta));
  await rename(tmp, metaPath);
  return found.meta;
  });
}

export interface DerivativeMeta {
  id: string;
  mediaId: string;
  preset: string;
  cx: number;
  cy: number;
  cw: number;
  ch: number;
  sha256: string;
  mime: string;
  width: number;
  height: number;
}

export async function writeDerivative(root: string, meta: DerivativeMeta, bytes: Buffer): Promise<"archived" | "missing" | "exists" | "stored"> {
  return withMediaLock(root, meta.mediaId, async () => {
    const master = await readMedia(root, meta.mediaId);
    if (!master) return "missing";
    if (master.meta.status === "archived") return "archived";
    const dir = path.join(root, "media", "derivatives");
    await mkdir(dir, { recursive: true });
    const name = `${meta.mediaId}-${meta.preset}-${meta.cx}-${meta.cy}-${meta.cw}-${meta.ch}`;
    const finalPath = path.join(dir, `${name}.json`);
    try {
      await readFile(finalPath);
      return "exists";
    } catch {
      // not stored yet
    }
    const tmp = path.join(root, "media", "tmp", `${randomUUID()}.json`);
    await writeFile(tmp, JSON.stringify({ meta, bytes: bytes.toString("base64") }));
    await rename(tmp, finalPath);
    return "stored";
  });
}

export async function readDerivative(root: string, mediaId: string, preset: string, crop: { cx: number; cy: number; cw: number; ch: number }): Promise<{ meta: DerivativeMeta; bytes: Buffer } | null> {
  const name = `${mediaId}-${preset}-${crop.cx}-${crop.cy}-${crop.cw}-${crop.ch}.json`;
  try {
    const parsed = JSON.parse(await readFile(path.join(root, "media", "derivatives", name), "utf8")) as { meta: DerivativeMeta; bytes: string };
    return { meta: parsed.meta, bytes: Buffer.from(parsed.bytes, "base64") };
  } catch {
    return null;
  }
}

export async function listDerivatives(root: string, mediaId: string): Promise<DerivativeMeta[]> {
  const dir = path.join(root, "media", "derivatives");
  let names: string[] = [];
  try {
    names = await readdir(dir);
  } catch {
    return [];
  }
  const items: DerivativeMeta[] = [];
  for (const name of names) {
    if (!name.startsWith(`${mediaId}-`) || !name.endsWith(".json")) continue;
    const parsed = JSON.parse(await readFile(path.join(dir, name), "utf8")) as { meta: DerivativeMeta };
    items.push(parsed.meta);
  }
  items.sort((a, b) => `${a.preset}${a.cx}`.localeCompare(`${b.preset}${b.cx}`));
  return items;
}

export async function withMediaLocks<T>(root: string, ids: string[], fn: () => Promise<T>): Promise<T> {
  const unique = [...new Set(ids)].sort();
  const step = (index: number): Promise<T> => index >= unique.length ? fn() : withMediaLock(root, unique[index] ?? "", () => step(index + 1));
  return step(0);
}

async function withMediaLock<T>(root: string, id: string, fn: () => Promise<T>): Promise<T> {
  const locks = path.join(root, "media", "locks");
  await mkdir(locks, { recursive: true });
  const lock = path.join(locks, id);
  let held = false;
  for (let attempt = 0; attempt < 100; attempt += 1) {
    try {
      await mkdir(lock);
      held = true;
      break;
    } catch (error) {
      if ((error as { code?: string }).code !== "EEXIST") throw error;
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
  }
  if (!held) throw new Error("media lock was not acquired");
  try {
    return await fn();
  } finally {
    await rm(lock, { recursive: true, force: true });
  }
}
