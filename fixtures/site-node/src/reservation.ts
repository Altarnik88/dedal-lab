import { createHash, randomUUID } from "node:crypto";
import { open, readFile, rename, unlink, writeFile } from "node:fs/promises";
import path from "node:path";

export interface Stored {
  bodyHash: string;
  phase: "reserved" | "done";
  status?: number;
  response?: unknown;
}

export type ReserveResult =
  | { kind: "owner" }
  | { kind: "replay"; status: number; response: unknown }
  | { kind: "mismatch" }
  | { kind: "pending" }
  | { kind: "unavailable" };

export function idemFile(
  dir: string,
  keyId: string,
  actor: string,
  method: string,
  pathAndQuery: string,
  idemKey: string,
): string {
  const name = createHash("sha256")
    .update([keyId, actor, method, pathAndQuery, idemKey].join("\n"))
    .digest("hex");
  return path.join(dir, `${name}.json`);
}

export async function reserve(
  file: string,
  bodyHash: string,
  fail: { left: number },
  waitMs = 2000,
): Promise<ReserveResult> {
  if (fail.left > 0) {
    fail.left -= 1;
    return { kind: "unavailable" };
  }
  const initial: Stored = { bodyHash, phase: "reserved" };
  try {
    const handle = await open(file, "wx", 0o600);
    await handle.writeFile(JSON.stringify(initial));
    await handle.close();
    return { kind: "owner" };
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "EEXIST") return { kind: "unavailable" };
  }
  const deadline = Date.now() + waitMs;
  for (;;) {
    const current = await readStored(file);
    if (!current) {
      try {
        const handle = await open(file, "wx", 0o600);
        await handle.writeFile(JSON.stringify(initial));
        await handle.close();
        return { kind: "owner" };
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code !== "EEXIST") return { kind: "unavailable" };
      }
    } else if (current.bodyHash !== bodyHash) {
      return { kind: "mismatch" };
    } else if (current.phase === "done" && current.status !== undefined) {
      return { kind: "replay", status: current.status, response: current.response ?? null };
    }
    if (Date.now() >= deadline) return { kind: "pending" };
    await new Promise((resolve) => setTimeout(resolve, 5));
  }
}

export async function complete(file: string, bodyHash: string, status: number, response: unknown): Promise<void> {
  const next: Stored = { bodyHash, phase: "done", status, response };
  const tmp = `${file}.${randomUUID()}.tmp`;
  await writeFile(tmp, JSON.stringify(next), { mode: 0o600 });
  await rename(tmp, file);
}

export async function abortReservation(file: string): Promise<void> {
  await unlink(file).catch(() => undefined);
}

async function readStored(file: string): Promise<Stored | null> {
  try {
    return JSON.parse(await readFile(file, "utf8")) as Stored;
  } catch {
    return null;
  }
}
