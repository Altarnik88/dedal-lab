import { t } from "../i18n.ts";
import { describe, expect, it } from "vitest";
import {
  assigneeLabel,
  assigneeListText,
  failureText,
  formatMinor,
  formatWhen,
  freshCount,
  humanNumber,
  statusOf,
  visibleOrders,
  type DeskOrder,
} from "./orders-desk.ts";

const orders: DeskOrder[] = [
  {
    id: "11111111-1111-4111-8111-111111111041",
    phase: "placed",
    version: 1,
    request_number: "1041",
    submitted_at: "2026-11-24T08:14:00Z",
    amount_minor: 3_500_000,
    contact: { name: "Тест Синтетический", phone: "+7 900 000-00-11" },
    items: [{ sku: "07", qty: 2, title: "Acme Desk Fan 25 cm", unit_amount_minor: 1_500_000 }],
  },
  {
    id: "22222222-2222-4222-8222-222222222042",
    phase: "cancelled",
    version: 2,
    request_number: "1042",
    submitted_at: "2026-11-24T07:40:00Z",
    organization: "ООО Синтетика Тест",
    company: { inn: "GB123456789" },
    contact: { name: "Анна Синтетическая" },
    items: [{ sku: "32", qty: 1, title: "Acme Wired Headphones", unit_amount_minor: 950_000 }],
  },
  {
    id: "33333333-3333-4333-8333-333333333043",
    phase: "accepted",
    version: 2,
    source_legacy_rfq_id: 42,
    contact: { name: "Пётр Синтетический" },
    items: [],
  },
];

describe("request desk", () => {
  it("uses a human number and the local clock", () => {
    const first = orders[0];
    const legacy = orders[2];
    if (!first || !legacy) throw new Error("seed");
    expect(humanNumber(first)).toBe("#1041");
    expect(humanNumber(legacy)).toBe("#42");
    const year = new Date().getFullYear();
    expect(formatWhen(`${year}-11-24T08:14:00Z`, "UTC")).toBe("Nov 24, 08:14");
    expect(formatWhen("2020-11-24T08:14:00Z", "UTC")).toBe("Nov 24, 2020, 08:14");
    expect(formatMinor(3_500_000)).toBe("$35,000");
    expect(formatMinor(12_345)).toBe("$123.45");
  });

  it("filters by status and search", () => {
    expect(visibleOrders(orders, "placed", "").map((order) => order.request_number)).toEqual(["1041"]);
    const firm = orders[1];
    if (!firm) throw new Error("seed");
    expect(visibleOrders(orders, "", "синтетика").map((order) => order.id)).toEqual([firm.id]);
    expect(visibleOrders(orders, "cancelled", "desk fan")).toEqual([]);
    expect(freshCount(orders)).toBe(1);
  });

  it("names the executor as none, you, or someone else", () => {
    const mine = "11111111-1111-4111-8111-111111111111";
    const other = "22222222-2222-4222-8222-222222222222";
    expect(assigneeLabel(null, null, mine)).toBe(t("orders.assignee.none"));
    expect(assigneeLabel("", "Анна", mine)).toBe(t("orders.assignee.none"));
    expect(assigneeLabel(undefined, undefined, mine)).toBe(t("orders.assignee.none"));
    expect(assigneeLabel(mine, "Анна", mine)).toBe(t("orders.assignee.you"));
    expect(assigneeLabel(mine.toUpperCase(), null, mine)).toBe(t("orders.assignee.you"));
    expect(assigneeLabel(other, "Анна Синтетическая", mine)).toBe("Анна Синтетическая");
    expect(assigneeLabel(other, null, mine)).toBe(t("orders.assignee.other"));
    expect(assigneeLabel(other, "  ", mine)).toBe(t("orders.assignee.other"));
    expect(assigneeListText({ assignee_id: null, assignee_name: null }, mine)).toBe("");
    expect(assigneeListText({ assignee_id: mine, assignee_name: "Анна" }, mine)).toBe(t("orders.assignee.line", { name: t("orders.assignee.you") }));
    expect(assigneeListText({ assignee_id: other, assignee_name: "Анна Синтетическая" }, mine)).toBe(
      t("orders.assignee.line", { name: "Анна Синтетическая" }),
    );
  });

  it("paints work in brass, issued in green, and a conflict in words", () => {
    expect(statusOf("accepted").tone).toBe("work");
    expect(statusOf("assembling").label).toBe(t("orders.status.invoiced"));
    expect(statusOf("delivered").tone).toBe("ready");
    expect(statusOf("completed").label).toBe(t("orders.status.delivered"));
    expect(statusOf("cancelled").tone).toBe("cancel");
    expect(failureText(409, "cas_mismatch", "phase")).toBe(
      t("orders.err.conflict"),
    );
    expect(failureText(404, "not_found", "items")).toBe(t("orders.err.notFound"));
    expect(failureText(400, "bad_request", "items")).toBe(
      t("orders.err.badItems"),
    );
    expect(failureText(409, "below_net_confirmed", "items")).toBe(
      t("orders.err.belowConfirmed"),
    );
    expect(failureText(503, "unavailable", "items")).toBe(
      t("orders.err.catalog"),
    );
    expect(failureText(401, "reauth_required", "items")).toBe(t("orders.err.reauth"));
    expect(failureText(400, "bad_request", "assignee")).toBe(t("orders.err.badAssignee"));
    expect(failureText(409, "cas_mismatch", "assignee")).toBe(
      t("orders.err.conflict"),
    );
  });
});

describe("statusOf fallback", () => {
  it("never shows a raw phase key", () => {
    expect(statusOf("draft").label).toBe(t("orders.status.draft"));
    expect(statusOf("weird_internal").label).toBe(t("orders.status.other"));
  });
});
