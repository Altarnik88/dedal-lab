import { numberLocale, t } from "../i18n.ts";
import { formatMoney } from "../store.ts";
import { siteAsset } from "./site-assets.ts";
export interface DeskItem {
  sku: string;
  qty: number;
  title: string;
  unit_amount_minor?: number;
}

export interface DeskCompany {
  name?: string;
  inn?: string;
  kpp?: string;
  address?: string;
}

export interface DeskOrder {
  id: string;
  phase: string;
  phase_label?: string;
  version: number;
  request_number?: string;
  submitted_at?: string;
  source_legacy_rfq_id?: number | null;
  amount_minor?: number;
  contact?: { name?: string; phone?: string; email?: string };
  organization?: string;
  comment?: string;
  company?: DeskCompany;
  items?: DeskItem[];
  assignee_id?: string | null;
  assignee_name?: string | null;
}

export interface DeskMessage {
  id: string;
  author_kind: string;
  body: string;
  created_at: string;
}

export interface DeskEvent {
  kind: string;
  at: string;
  detail?: {
    from?: string | null;
    to?: string;
    author_kind?: string;
    version?: number;
  };
}

export interface DeskStatus {
  phase: string;
  label: string;
  tone: "new" | "work" | "ready" | "cancel";
  step: number;
}

export const STATUSES: DeskStatus[] = [
  { phase: "placed", label: t("orders.status.placed"), tone: "new", step: 1 },
  { phase: "accepted", label: t("orders.status.accepted"), tone: "work", step: 2 },
  { phase: "assembling", label: t("orders.status.invoiced"), tone: "work", step: 3 },
  { phase: "shipped", label: t("orders.status.ready"), tone: "ready", step: 4 },
  { phase: "delivered", label: t("orders.status.delivered"), tone: "ready", step: 5 },
  { phase: "cancelled", label: t("orders.status.cancelled"), tone: "cancel", step: 0 },
];

const ISSUED: DeskStatus = { phase: "delivered", label: t("orders.status.delivered"), tone: "ready", step: 5 };

export function statusOf(phase: string): DeskStatus {
  if (phase === "completed" || phase === "delivered") return ISSUED;
  const found = STATUSES.find((item) => item.phase === phase);
  if (found) return found;
  if (phase === "draft") return { phase, label: t("orders.status.draft"), tone: "new", step: 0 };
  return { phase, label: t("orders.status.other"), tone: "new", step: 0 };
}

export function humanNumber(order: Pick<DeskOrder, "id" | "request_number" | "source_legacy_rfq_id">): string {
  if (order.source_legacy_rfq_id) return t("orders.number", { n: order.source_legacy_rfq_id });
  if (order.request_number) return t("orders.number", { n: order.request_number });
  return t("orders.number", { n: order.id.replace(/-/g, "").slice(0, 8).toUpperCase() });
}

/** Date and time by the interface language: "Nov 24, 08:14" or the Russian equivalent; the year only when it is not this year. */
export function formatWhen(value: string | number | undefined, timeZone?: string): string {
  if (value === undefined || value === "") return "";
  const date =
    typeof value === "number"
      ? new Date(value > 1_000_000_000_000 ? value : value * 1000)
      : new Date(value);
  if (Number.isNaN(date.getTime())) return "";
  const sameYear = date.getFullYear() === new Date().getFullYear();
  return new Intl.DateTimeFormat(numberLocale(), {
    ...(timeZone ? { timeZone } : {}),
    day: "numeric",
    month: "short",
    ...(sameYear ? {} : { year: "numeric" }),
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  }).format(date);
}

export function formatMinor(minor: number | undefined): string {
  if (minor == null || !Number.isFinite(minor)) return "";
  return formatMoney(minor / 100);
}

export function lineAmount(item: DeskItem): number | undefined {
  if (item.unit_amount_minor == null) return undefined;
  return item.unit_amount_minor * item.qty;
}

export function visibleOrders(orders: readonly DeskOrder[], phase: string, query: string): DeskOrder[] {
  const needle = query.trim().toLowerCase();
  return orders.filter((order) => {
    if (phase && statusOf(order.phase).phase !== phase) return false;
    if (!needle) return true;
    const company = order.company;
    const hay = [
      humanNumber(order),
      formatWhen(order.submitted_at),
      order.contact?.name,
      order.contact?.phone,
      order.contact?.email,
      order.organization,
      order.comment,
      order.assignee_name,
      company?.name,
      company?.inn,
      company?.kpp,
      company?.address,
      ...(order.items ?? []).flatMap((item) => [item.sku, item.title, String(item.qty)]),
    ]
      .filter(Boolean)
      .join(" ")
      .toLowerCase();
    return hay.includes(needle);
  });
}

export function freshCount(orders: readonly DeskOrder[]): number {
  return orders.filter((order) => order.phase === "placed").length;
}

export type DeskAction = "phase" | "items" | "message" | "assignee";

export function assigneeLabel(
  assigneeId: string | null | undefined,
  assigneeName: string | null | undefined,
  staffId: string | null | undefined,
): string {
  const id = assigneeId?.trim() ?? "";
  if (!id) return t("orders.assignee.none");
  const mine = staffId?.trim() ?? "";
  if (mine && id.toLowerCase() === mine.toLowerCase()) return t("orders.assignee.you");
  const name = assigneeName?.trim() ?? "";
  return name || t("orders.assignee.other");
}

export function assigneeListText(
  order: Pick<DeskOrder, "assignee_id" | "assignee_name">,
  staffId: string | null | undefined,
): string {
  if (!order.assignee_id?.trim()) return "";
  return t("orders.assignee.line", { name: assigneeLabel(order.assignee_id, order.assignee_name, staffId) });
}

export function problemCode(payload: unknown): string {
  if (!payload || typeof payload !== "object") return "";
  const row = payload as { error?: unknown; code?: unknown };
  if (typeof row.error === "string" && row.error) return row.error;
  if (typeof row.code === "string" && row.code) return row.code;
  return "";
}

export function failureText(status: number, code: string, action: DeskAction): string {
  if (code === "cas_mismatch" || code === "version_conflict") {
    return t("orders.err.conflict");
  }
  if (code === "invalid_phase") return t("orders.err.transition");
  if (code === "duplicate_command") return t("orders.err.duplicate");
  if (code === "confirmed_lines_present") return t("orders.err.confirmed");
  if (code === "below_net_confirmed") {
    return t("orders.err.belowConfirmed");
  }
  if (code === "unavailable" || status === 503) {
    return t("orders.err.catalog");
  }
  if (code === "reauth_required" || status === 401) {
    return t("orders.err.reauth");
  }
  if (status === 404 || code === "not_found") return t("orders.err.notFound");
  if (code === "bad_request") {
    if (action === "items") return t("orders.err.badItems");
    if (action === "assignee") return t("orders.err.badAssignee");
    return t("orders.err.badRequest");
  }
  return t("orders.err.generic");
}

export function posterSrc(_sku: string, remote?: string | null): string {
  return siteAsset(remote);
}

export function journalLine(event: DeskEvent): string {
  const when = formatWhen(event.at);
  if (event.kind === "status") {
    const from = event.detail?.from ? statusOf(event.detail.from).label : "";
    const to = event.detail?.to ? statusOf(event.detail.to).label : "";
    const change = from ? `${from} → ${to}` : to;
    return [when, change].filter(Boolean).join("  ");
  }
  if (event.kind === "message") {
    const who = event.detail?.author_kind === "staff" ? t("orders.who.shop") : t("orders.who.customer");
    return [when, who].filter(Boolean).join("  ");
  }
  if (event.kind === "items") return [when, t("orders.items")].filter(Boolean).join("  ");
  if (event.kind === "assignee") {
    const set = Boolean((event.detail as { assignee_id?: string | null } | undefined)?.assignee_id);
    return [when, set ? t("orders.assignee.set") : t("orders.assignee.cleared")].filter(Boolean).join("  ");
  }
  return when;
}

export function commandId(): string {
  return crypto.randomUUID();
}

/** The five stations of the order rail (spec 3.4): New, In progress, Invoiced, Ready for pickup, Delivered. */
export const RAIL_PHASES = ["placed", "accepted", "assembling", "shipped", "delivered"] as const;

export interface RailState {
  /** Index of the current station, -1 for a draft or an unknown phase. */
  index: number;
  cancelled: boolean;
  /** The phase the one primary button moves the order to, or null at the end of the rail. */
  next: (typeof RAIL_PHASES)[number] | null;
  /** Locale key of that button. */
  nextLabel: string | null;
}

export function railState(phase: string): RailState {
  const cancelled = phase === "cancelled";
  const normal = phase === "completed" ? "delivered" : phase;
  const index = RAIL_PHASES.indexOf(normal as (typeof RAIL_PHASES)[number]);
  const next = cancelled || index < 0 ? null : (RAIL_PHASES[index + 1] ?? null);
  return { index, cancelled, next, nextLabel: next ? `orders.next.${next}` : null };
}
