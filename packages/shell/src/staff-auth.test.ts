import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

describe("staff auth copy", () => {
  it("keeps the lazy sentinel and avoids long dashes", () => {
    const source = readFileSync("src/modules/staff-auth.ts", "utf8");
    expect(source).toContain("UA_STAFF_AUTH_CHUNK_SENTINEL");
    expect(source).not.toContain("\u2014");
    expect(source).not.toContain("\u2013");
  });
});
