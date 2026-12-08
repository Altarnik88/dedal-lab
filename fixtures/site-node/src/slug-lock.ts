import { createHash } from "node:crypto";
import { mkdir, open, readFile, rmdir, unlink } from "node:fs/promises";
import path from "node:path";

// The lock is a directory named by the slug hash. claimSlug publishes it with
// mkdir, which fails if the directory exists, then writes owner/pageId.
// releaseSlug for any other id only reads that file. It does not rename,
// unlink, or remove the directory, so it cannot free the name or replace a
// claim. An empty or unreadable owner file is not a free slug.
// The owning release removes the owner file and then rmdir. rmdir does not
// delete a directory that has gained a file. A crash after mkdir and before
// the owner file leaves the directory; later claims fail closed.

export interface SlugLockHooks {
  afterInspection?(owner: string | null): Promise<void>;
}

export function slugLockPath(dir: string, slug: string): string {
  return path.join(dir, createHash("sha256").update(slug).digest("hex"));
}

export async function readSlugOwner(dir: string, slug: string): Promise<string | null> {
  return readOwner(slugLockPath(dir, slug));
}

export async function claimSlug(dir: string, slug: string, pageId: string): Promise<boolean> {
  const lock = slugLockPath(dir, slug);
  try {
    await mkdir(lock);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "EEXIST") throw error;
    return (await readOwner(lock)) === pageId;
  }
  try {
    const handle = await open(path.join(lock, "owner"), "wx", 0o600);
    await handle.writeFile(JSON.stringify({ pageId }));
    await handle.close();
  } catch (error) {
    await unlink(path.join(lock, "owner")).catch(() => undefined);
    await rmdir(lock).catch(() => undefined);
    if ((error as NodeJS.ErrnoException).code === "EEXIST") return false;
    throw error;
  }
  return (await readOwner(lock)) === pageId;
}

export async function releaseSlug(
  dir: string,
  slug: string,
  pageId: string,
  hooks?: SlugLockHooks,
): Promise<void> {
  const lock = slugLockPath(dir, slug);
  const owner = await readOwner(lock);
  await hooks?.afterInspection?.(owner);
  if (owner !== pageId) return;
  await unlink(path.join(lock, "owner")).catch((error: NodeJS.ErrnoException) => {
    if (error.code !== "ENOENT") throw error;
  });
  try {
    await rmdir(lock);
  } catch (error) {
    const code = (error as NodeJS.ErrnoException).code;
    if (code === "ENOENT" || code === "ENOTEMPTY") return;
    throw error;
  }
}

async function readOwner(lock: string): Promise<string | null> {
  try {
    const parsed = JSON.parse(await readFile(path.join(lock, "owner"), "utf8")) as { pageId?: unknown };
    return typeof parsed.pageId === "string" && parsed.pageId.length > 0 ? parsed.pageId : null;
  } catch {
    return null;
  }
}
