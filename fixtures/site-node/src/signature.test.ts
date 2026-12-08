import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { contentSha256, sign, verify, type SignInput } from "./signature.ts";

test("ua signature vector matches the committed HMAC", () => {
  const vector = JSON.parse(readFileSync(new URL("../../../protocol/vectors/signature-v2.json", import.meta.url), "utf8")) as {
    key_id: string;
    secret_hex: string;
    issued_at: number;
    expires_at: number;
    nonce: string;
    actor: string;
    capability: string;
    method: string;
    authority: string;
    path_and_query: string;
    idempotency_key: string;
    content_sha256: string;
    signature: string;
    rejects_v1_signature: string;
  };
  const body = Buffer.alloc(0);
  const input: SignInput = {
    keyId: vector.key_id,
    issuedAt: vector.issued_at,
    expiresAt: vector.expires_at,
    nonce: vector.nonce,
    actor: vector.actor,
    capability: vector.capability,
    method: vector.method,
    authority: vector.authority,
    pathAndQuery: vector.path_and_query,
    body,
    idempotencyKey: vector.idempotency_key,
  };
  assert.equal(contentSha256(body), vector.content_sha256);
  const secret = Buffer.from(vector.secret_hex, "hex");
  assert.equal(sign(secret, input), vector.signature);
  assert.equal(verify(secret, input, vector.rejects_v1_signature), false);
  assert.equal(verify(secret, { ...input, idempotencyKey: "other" }, vector.signature), false);
  assert.equal(verify(secret, { ...input, authority: "https://other.example:443" }, vector.signature), false);
});
