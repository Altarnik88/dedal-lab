import { afterEach, describe, expect, it, vi } from "vitest";
import { Api, ApiError } from "./api.ts";
import { commitMutation, createKeyStore } from "./mutation-key.ts";

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("UA2-P06 media upload", () => {
  it("ua2_p06_audit_has_no_client_filename and a 503 keeps the same key", async () => {
    const keys: string[] = [];
    vi.stubGlobal("fetch", async (_url: string, init?: RequestInit) => {
      const headers = new Headers(init?.headers);
      expect(headers.get("content-type")).toBe("image/jpeg");
      expect(headers.get("x-filename")).toBeNull();
      expect(JSON.stringify(init?.headers)).not.toContain("holiday.jpg");
      keys.push(headers.get("idempotency-key") ?? "");
      return new Response(JSON.stringify({ code: "audit_unavailable" }), {
        status: 503,
        headers: { "content-type": "application/problem+json" },
      });
    });
    const api = new Api("");
    api.csrf = "csrf";
    let n = 0;
    const store = createKeyStore(() => `key-${++n}`);
    const bytes = new Uint8Array([0xff, 0xd8, 0xff]);
    const mark = "media\nimage/jpeg\n3\n1";
    await expect(commitMutation(store, mark, (key) => api.uploadMedia(bytes, "image/jpeg", key))).rejects.toBeInstanceOf(ApiError);
    await expect(commitMutation(store, mark, (key) => api.uploadMedia(bytes, "image/jpeg", key))).rejects.toBeInstanceOf(ApiError);
    expect(keys).toEqual(["key-1", "key-1"]);
    await expect(
      commitMutation(store, "media\nimage/png\n3\n2", (key) => api.uploadMedia(bytes, "image/jpeg", key)),
    ).rejects.toBeInstanceOf(ApiError);
    expect(keys[2]).toBe("key-2");
  });

  it("reuses the archive key after a 503 and drops it after 200", async () => {
    const seen: string[] = [];
    let attempt = 0;
    vi.stubGlobal("fetch", async (_url: string, init?: RequestInit) => {
      const headers = new Headers(init?.headers);
      seen.push(headers.get("idempotency-key") ?? "");
      attempt += 1;
      const status = attempt === 1 ? 503 : 200;
      return new Response(JSON.stringify(status === 200 ? { id: "obj", status: "archived" } : { code: "audit_unavailable" }), {
        status,
        headers: { "content-type": "application/json" },
      });
    });
    const api = new Api("");
    api.csrf = "csrf";
    let n = 0;
    const store = createKeyStore(() => `arch-${++n}`);
    await expect(commitMutation(store, "archive\nobj", (key) => api.archiveMedia("obj", key))).rejects.toBeInstanceOf(ApiError);
    await commitMutation(store, "archive\nobj", (key) => api.archiveMedia("obj", key));
    expect(seen).toEqual(["arch-1", "arch-1"]);
  });

  it("ua2b_p05_reuses_the_derive_key_after_503_and_sends_no_filename", async () => {
    const seen: string[] = [];
    let attempt = 0;
    vi.stubGlobal("fetch", async (_url: string, init?: RequestInit) => {
      const headers = new Headers(init?.headers);
      expect(headers.get("x-filename")).toBeNull();
      expect(String(init?.body)).not.toContain("holiday.jpg");
      seen.push(headers.get("idempotency-key") ?? "");
      attempt += 1;
      const status = attempt === 1 ? 503 : 200;
      return new Response(JSON.stringify(status === 200 ? { id: "d", preset: "thumb", width: 2, height: 2 } : { code: "audit_unavailable" }), {
        status,
        headers: { "content-type": "application/json" },
      });
    });
    const api = new Api("");
    api.csrf = "csrf";
    let n = 0;
    const store = createKeyStore(() => `derive-${++n}`);
    const mark = "derive\nobj\nthumb\n0,0,1,1";
    const body = { preset: "thumb", crop: { x: 0, y: 0, w: 1, h: 1 } };
    await expect(commitMutation(store, mark, (key) => api.deriveMedia("obj", body, key))).rejects.toBeInstanceOf(ApiError);
    await commitMutation(store, mark, (key) => api.deriveMedia("obj", body, key));
    expect(seen).toEqual(["derive-1", "derive-1"]);
  });
});
