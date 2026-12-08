import { createHash, createHmac, timingSafeEqual } from "node:crypto";

export const SIG_VERSION = "ua-sig-v2";
export const MAX_LIFETIME_SECS = 60;

export interface SignInput {
  keyId: string;
  issuedAt: number;
  expiresAt: number;
  nonce: string;
  actor: string;
  capability: string;
  method: string;
  authority: string;
  pathAndQuery: string;
  body: Buffer;
  idempotencyKey: string;
}

export function contentSha256(body: Buffer): string {
  return createHash("sha256").update(body).digest("hex");
}

export function normalizeAuthority(scheme: string, host: string, port: number): string {
  const normalizedScheme = scheme.trim().toLowerCase();
  if (normalizedScheme !== "http" && normalizedScheme !== "https") {
    throw new Error("illegal field");
  }
  let bare = host.trim().replace(/\.$/, "").toLowerCase();
  if (bare.startsWith("[") && bare.endsWith("]")) bare = bare.slice(1, -1);
  if (bare.length === 0 || /[\n\r /\\@?#]/.test(bare)) throw new Error("illegal field");
  const canonical = bare.includes(":") ? `[${bare}]` : bare;
  return `${normalizedScheme}://${canonical}:${port}`;
}

export function canonical(input: SignInput): string {
  for (const field of [
    input.keyId,
    input.nonce,
    input.actor,
    input.capability,
    input.method,
    input.authority,
    input.pathAndQuery,
  ]) {
    if (field.length === 0 || field.includes("\n") || field.includes("\r")) {
      throw new Error("illegal field");
    }
  }
  if (input.idempotencyKey.includes("\n") || input.idempotencyKey.includes("\r")) {
    throw new Error("illegal field");
  }
  const span = input.expiresAt - input.issuedAt;
  if (span < 1 || span > MAX_LIFETIME_SECS) {
    throw new Error("lifetime");
  }
  return [
    SIG_VERSION,
    input.keyId,
    String(input.issuedAt),
    String(input.expiresAt),
    input.nonce,
    input.actor,
    input.capability,
    input.method,
    input.authority,
    input.pathAndQuery,
    contentSha256(input.body),
    input.idempotencyKey,
  ].join("\n") + "\n";
}

export function sign(secret: Buffer, input: SignInput): string {
  return createHmac("sha256", secret).update(canonical(input)).digest("hex");
}

export function verify(secret: Buffer, input: SignInput, signatureHex: string): boolean {
  const expected = Buffer.from(sign(secret, input), "hex");
  let got: Buffer;
  try {
    got = Buffer.from(signatureHex, "hex");
  } catch {
    return false;
  }
  if (got.length !== expected.length) {
    timingSafeEqual(expected, expected);
    return false;
  }
  return timingSafeEqual(got, expected);
}
