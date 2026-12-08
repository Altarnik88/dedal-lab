// Orders from the 4-second poll, shared by the header badge, the shop hero, the palette and the orders
// screen. Kept apart from orders.ts so the shell can read them without loading the orders screen.
import type { Api } from "../api.ts";
import { freshCount, type DeskOrder } from "./orders-desk.ts";

type Listener = (orders: DeskOrder[]) => void;

let latest: DeskOrder[] = [];
let polling = false;
let requested: string | null = null;
const listeners = new Set<Listener>();

export function currentOrders(): DeskOrder[] {
  return latest;
}

/** Subscribes to every poll; returns the unsubscribe function. */
export function onOrders(listener: Listener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Stores a fresh list and tells every listener except the one that fetched it. */
export function setOrders(orders: DeskOrder[], skip?: Listener): void {
  latest = orders;
  for (const listener of listeners) if (listener !== skip) listener(latest);
}

export function replaceOrder(order: DeskOrder): void {
  const index = latest.findIndex((row) => row.id === order.id);
  if (index >= 0) latest[index] = order;
}

/** The order the orders screen opens in its drawer on the next mount (palette, shop hero). */
export function requestOrder(id: string): void {
  requested = id;
}

export function takeRequestedOrder(): string | null {
  const id = requested;
  requested = null;
  return id;
}

/** New orders, the oldest first: the one the shop hero and the bottom bar point at. */
export function oldestNew(orders: readonly DeskOrder[]): DeskOrder | undefined {
  return orders
    .filter((order) => order.phase === "placed")
    .sort((left, right) => String(left.submitted_at ?? "").localeCompare(String(right.submitted_at ?? "")))[0];
}

export function watch(api: Api, badge: HTMLElement): void {
  const paint = (orders: DeskOrder[]) => {
    const fresh = freshCount(orders);
    badge.hidden = fresh === 0;
    badge.textContent = String(fresh);
  };
  const pull = async () => {
    try {
      const body = await api.orders();
      setOrders(body.orders);
      paint(latest);
    } catch {
      paint(latest);
    }
  };
  if (polling) {
    paint(latest);
    return;
  }
  polling = true;
  void pull();
  window.setInterval(() => void pull(), 4000);
}
