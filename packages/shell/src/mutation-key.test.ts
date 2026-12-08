import { describe, expect, it } from "vitest";
import { commitMutation, createKeyStore, fingerprint } from "./mutation-key.ts";

const body = { title: "T", slug: "s", body: "b" };

function store(): ReturnType<typeof createKeyStore> {
  let n = 0;
  return createKeyStore(() => `k-${n++}`);
}

describe("mutation key lifecycle", () => {
  it("reuses the key after 503 and after a transport failure, then drops it on success", async () => {
    const keys = store();
    const fp = fingerprint("POST", "/api/pages", body);
    const seen: string[] = [];
    await expect(commitMutation(keys, fp, async (key) => {
      seen.push(key);
      throw { status: 503 };
    })).rejects.toEqual({ status: 503 });
    await expect(commitMutation(keys, fp, async (key) => {
      seen.push(key);
      throw new Error("socket");
    })).rejects.toThrow("socket");
    await expect(commitMutation(keys, fp, async (key) => {
      seen.push(key);
      return { id: "p", revision: 1 };
    })).resolves.toEqual({ id: "p", revision: 1 });
    expect(seen).toEqual(["k-0", "k-0", "k-0"]);
    let after = "";
    await commitMutation(keys, fp, async (key) => {
      after = key;
    });
    expect(after).toBe("k-1");
  });

  it("does not reuse a key when the payload changes", async () => {
    const keys = store();
    const fp = fingerprint("POST", "/api/pages", body);
    await expect(commitMutation(keys, fp, async () => {
      throw { status: 503 };
    })).rejects.toEqual({ status: 503 });
    const edited = fingerprint("PATCH", "/api/pages/1", { ...body, title: "Other", expected_revision: 1 });
    let changed = "";
    await expect(commitMutation(keys, edited, async (key) => {
      changed = key;
      throw { status: 503 };
    })).rejects.toEqual({ status: 503 });
    expect(changed).toBe("k-1");
    expect(keys.keyFor(fp)).toBe("k-0");
  });

  it("drops the key after a determined 409", async () => {
    const keys = store();
    const fp = fingerprint("POST", "/api/pages/1/publish", { expected_revision: 2 });
    await expect(commitMutation(keys, fp, async () => {
      throw { status: 409 };
    })).rejects.toEqual({ status: 409 });
    let seen = "";
    await commitMutation(keys, fp, async (key) => {
      seen = key;
    });
    expect(seen).toBe("k-1");
  });
});
