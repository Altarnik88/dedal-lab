import { describe, expect, it } from "vitest";
import { setStore } from "../store.ts";
import { storeLabel } from "./brand.ts";

describe("brand label", () => {
  it("shows the store's own name, trimmed", () => {
    setStore({ name: "  Acme Store  " });
    expect(storeLabel()).toBe("Acme Store");
  });

  it("falls back to the admin's product name when the store has none", () => {
    setStore({ name: "   " });
    expect(storeLabel()).toBe("Site Admin");
  });
});
