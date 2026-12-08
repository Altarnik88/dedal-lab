import { describe, expect, it } from "vitest";
import { RAIL_PHASES, railState } from "./orders-desk.ts";

describe("order status rail", () => {
  it("has the five stations in order", () => {
    expect(RAIL_PHASES).toEqual(["placed", "accepted", "assembling", "shipped", "delivered"]);
  });

  it("offers exactly one next step per station", () => {
    expect(railState("placed")).toEqual({ index: 0, cancelled: false, next: "accepted", nextLabel: "orders.next.accepted" });
    expect(railState("accepted").next).toBe("assembling");
    expect(railState("assembling").next).toBe("shipped");
    expect(railState("shipped")).toMatchObject({ index: 3, next: "delivered", nextLabel: "orders.next.delivered" });
  });

  it("ends at delivered, also for the legacy completed phase", () => {
    expect(railState("delivered")).toMatchObject({ index: 4, next: null, nextLabel: null });
    expect(railState("completed")).toMatchObject({ index: 4, next: null });
  });

  it("has no next step for cancelled, draft and unknown orders", () => {
    expect(railState("cancelled")).toMatchObject({ cancelled: true, next: null, index: -1 });
    expect(railState("draft")).toMatchObject({ cancelled: false, next: null, index: -1 });
    expect(railState("weird")).toMatchObject({ next: null });
  });
});
