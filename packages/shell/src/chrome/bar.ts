// Mobile bottom bar (spec 3.7, under 768 px): the palette and the one primary action of the screen,
// plus a secondary when the screen has one. In-page duplicates carry .ua-bar-dup and hide meanwhile.
import { t } from "../i18n.ts";

export interface BarAction {
  label: string;
  /** A shorter visible label for the phone bar; the full label stays the accessible name (R7 m-4). */
  short?: string;
  run: () => void;
  disabled?: boolean;
  /** Spec 3.3: a primary with nothing to do stays focusable but quiet (aria-disabled), never a second brass. */
  quiet?: boolean;
  ariaDisabled?: boolean;
  ariaLabel?: string;
  busy?: boolean;
}

let bar: HTMLElement | null = null;
let find: (() => void) | null = null;
let actions: BarAction[] = [];

/** The actions of the current screen, for the "This screen" group of the palette. */
export function barActions(): BarAction[] {
  return actions.filter((action) => !action.disabled && !action.ariaDisabled);
}

export function initBar(onFind: () => void): void {
  find = onFind;
  if (!bar?.isConnected) {
    bar = document.createElement("nav");
    bar.className = "ua-bar";
    bar.setAttribute("aria-label", t("bar.label"));
    document.body.append(bar);
    // Things pinned above the bar read its real height, not the 60 px minimum (R7 WF-2).
    const root = document.documentElement;
    const measure = () => root.style.setProperty("--ua-bar-live", `${bar?.offsetHeight ?? 0}px`);
    if (typeof ResizeObserver !== "undefined") new ResizeObserver(measure).observe(bar);
    measure();
  }
  setBar();
}

function button(action: BarAction, kind: string): HTMLButtonElement {
  const item = document.createElement("button");
  item.type = "button";
  item.className = `ua-btn ${kind}`;
  item.textContent = action.short ?? action.label;
  item.disabled = action.disabled === true;
  if (action.ariaDisabled) item.setAttribute("aria-disabled", "true");
  const name = action.ariaLabel ?? (action.short ? action.label : "");
  if (name) item.setAttribute("aria-label", name);
  if (action.busy) item.setAttribute("aria-busy", "true");
  item.addEventListener("click", action.run);
  return item;
}

/** Sets the bar for the current screen; no arguments leave only the palette button. */
export function setBar(primary?: BarAction, secondary?: BarAction): void {
  actions = [primary, secondary].filter((action): action is BarAction => Boolean(action));
  if (!bar) return;
  const search = document.createElement("button");
  search.type = "button";
  search.className = "ua-btn ua-btn--quiet ua-bar__find";
  search.setAttribute("aria-label", t("palette.title"));
  search.setAttribute("aria-haspopup", "dialog");
  search.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="10.5" cy="10.5" r="6.5"/><path d="M15.5 15.5 21 21"/></svg>';
  search.addEventListener("click", () => find?.());
  const items: HTMLElement[] = [search];
  if (secondary) items.push(button(secondary, "ua-btn--quiet"));
  if (primary) items.push(button(primary, primary.quiet ? "ua-btn--quiet" : "ua-btn--accent"));
  bar.replaceChildren(...items);
  // The bar sits after the screen in the DOM, so phone tab order starts at the top toolbar (acceptance m4).
  if (bar.parentElement === document.body && bar.nextElementSibling) document.body.append(bar);
  document.body.classList.add("ua-has-bar");
  document.body.classList.toggle("ua-bar-primary", Boolean(primary));
}
