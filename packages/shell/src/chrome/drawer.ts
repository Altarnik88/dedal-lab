// Right-side drawers from the storefront (menu 430 px, cart 528 px): one scrim, Esc closes the top one,
// Tab stays inside, the desk behind is inert, focus returns to the opener.
import { t } from "../i18n.ts";

export interface Drawer {
  readonly element: HTMLElement;
  readonly heading: HTMLHeadingElement;
  readonly aside: HTMLElement;
  readonly body: HTMLElement;
  readonly foot: HTMLElement;
  open(opener?: Element | null): void;
  close(returnFocus?: boolean): void;
  isOpen(): boolean;
}

const stack: Drawer[] = [];
let scrim: HTMLElement | null = null;

function ensureScrim(): HTMLElement {
  if (scrim?.isConnected) return scrim;
  scrim = document.createElement("div");
  scrim.className = "ua-scrim";
  scrim.setAttribute("aria-hidden", "true");
  scrim.addEventListener("click", () => stack.at(-1)?.close(true));
  document.body.append(scrim);
  return scrim;
}

function sync(): void {
  const open = stack.length > 0;
  document.body.classList.toggle("ua-dr-open", open);
  ensureScrim().classList.toggle("is-open", open);
  const desk = document.querySelector<HTMLElement>(".desk");
  if (desk) desk.inert = open;
  const bar = document.querySelector<HTMLElement>(".ua-bar");
  if (bar) bar.inert = open;
}

// Esc closes the top drawer even when focus fell out of it (for example after a repaint).
if (typeof document !== "undefined") {
  document.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || event.defaultPrevented) return;
    const top = stack.at(-1);
    if (!top || top.element.inert) return;
    event.preventDefault();
    top.close(true);
  });
}

export function closeAllDrawers(): void {
  for (const drawer of [...stack].reverse()) drawer.close(false);
}

export function createDrawer(options: { id: string; wide?: boolean; onClose?: () => void }): Drawer {
  const aside = document.createElement("div");
  aside.id = options.id;
  aside.className = `ua-drawer${options.wide ? " ua-drawer--wide" : ""}`;
  aside.setAttribute("role", "dialog");
  aside.setAttribute("aria-modal", "true");
  aside.setAttribute("aria-labelledby", `${options.id}-h`);
  aside.inert = true;
  const head = document.createElement("div");
  head.className = "ua-drawer__h";
  const heading = document.createElement("h2");
  heading.id = `${options.id}-h`;
  heading.tabIndex = -1;
  const close = document.createElement("button");
  close.type = "button";
  close.className = "ua-btn ua-btn--quiet ua-drawer__x";
  close.textContent = t("shell.close");
  head.append(heading, close);
  const body = document.createElement("div");
  body.className = "ua-drawer__b";
  const foot = document.createElement("div");
  foot.className = "ua-drawer__f";
  foot.hidden = true;
  aside.append(head, body, foot);
  document.body.append(aside);
  let opener: Element | null = null;

  const drawer: Drawer = {
    element: aside,
    heading,
    aside,
    body,
    foot,
    isOpen: () => stack.includes(drawer),
    open(from) {
      if (!stack.includes(drawer)) {
        opener = from ?? document.activeElement;
        stack.push(drawer);
      }
      aside.inert = false;
      aside.classList.add("is-open");
      sync();
      heading.focus({ preventScroll: true });
    },
    close(returnFocus = true) {
      const index = stack.indexOf(drawer);
      if (index < 0) return;
      stack.splice(index, 1);
      aside.classList.remove("is-open");
      aside.inert = true;
      sync();
      options.onClose?.();
      if (returnFocus && opener instanceof HTMLElement && opener.isConnected) opener.focus();
    },
  };
  close.addEventListener("click", () => drawer.close(true));
  aside.addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      drawer.close(true);
      return;
    }
    if (event.key !== "Tab") return;
    const items = [...aside.querySelectorAll<HTMLElement>("a[href], button, input, select, textarea, [tabindex]:not([tabindex='-1'])")]
      .filter((item) => !item.hasAttribute("disabled") && item.offsetParent !== null);
    const first = items[0];
    const last = items.at(-1);
    if (!first || !last) return;
    if (event.shiftKey && (document.activeElement === first || document.activeElement === heading)) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  });
  return drawer;
}
