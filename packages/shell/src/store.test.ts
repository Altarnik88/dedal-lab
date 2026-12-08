import { describe, expect, it } from "vitest";
import { setStore, store } from "./store.ts";

describe("store config", () => {
  it("keeps a valid accent and ignores anything else", () => {
    setStore({ name: "Acme Store", currency: "usd", accent: "#1b2a4a" });
    expect(store()).toEqual({ name: "Acme Store", currency: "USD", accent: "#1B2A4A" });
    setStore({ accent: "navy" });
    expect(store().accent).toBe("#1B2A4A");
  });
});
