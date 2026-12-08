// Ctrl+K / Cmd+K command palette (spec 3.6): combobox plus listbox, groups, Up and Down move, Enter
// runs, Esc closes; the rest of the page is inert while it is open.
import { t } from "../i18n.ts";

export interface PaletteItem {
  group: string;
  title: string;
  hint?: string;
  run: () => void;
}

/** Items whose title, hint or group contain every word of the query, in their original order. */
export function filterPalette(items: readonly PaletteItem[], query: string, limit = 40): PaletteItem[] {
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const hits = words.length === 0
    ? items
    : items.filter((item) => {
      const text = `${item.title} ${item.hint ?? ""} ${item.group}`.toLowerCase();
      return words.every((word) => text.includes(word));
    });
  return hits.slice(0, limit);
}

/** Selection after a key press; unknown keys keep it. Clamped to the list, never wraps. */
export function nextIndex(current: number, key: string, length: number): number {
  if (length <= 0) return 0;
  const last = length - 1;
  if (key === "ArrowDown") return Math.min(current + 1, last);
  if (key === "ArrowUp") return Math.max(current - 1, 0);
  if (key === "Home") return 0;
  if (key === "End") return last;
  return Math.min(Math.max(current, 0), last);
}

export function isPaletteShortcut(event: Pick<KeyboardEvent, "key" | "ctrlKey" | "metaKey" | "altKey">): boolean {
  return (event.ctrlKey || event.metaKey) && !event.altKey && event.key.toLowerCase() === "k";
}

export interface Palette {
  open(): void;
  close(): void;
  readonly element: HTMLElement;
}

export function createPalette(source: () => PaletteItem[], behind: () => (Element | null)[]): Palette {
  const root = document.createElement("div");
  root.className = "ua-palette";
  root.hidden = true;
  root.setAttribute("role", "dialog");
  root.setAttribute("aria-modal", "true");
  root.setAttribute("aria-label", t("palette.title"));
  const box = document.createElement("div");
  box.className = "ua-palette__box";
  const label = document.createElement("label");
  label.className = "ua-sr";
  label.htmlFor = "ua-palette-in";
  label.textContent = t("palette.label");
  const input = document.createElement("input");
  input.id = "ua-palette-in";
  input.className = "ua-palette__in";
  input.type = "text";
  input.autocomplete = "off";
  input.spellcheck = false;
  input.placeholder = t("palette.placeholder");
  input.setAttribute("role", "combobox");
  input.setAttribute("aria-expanded", "true");
  input.setAttribute("aria-controls", "ua-palette-list");
  input.setAttribute("aria-autocomplete", "list");
  const list = document.createElement("ul");
  list.id = "ua-palette-list";
  list.className = "ua-palette__list";
  list.setAttribute("role", "listbox");
  list.setAttribute("aria-label", t("palette.results"));
  const foot = document.createElement("p");
  foot.className = "ua-palette__foot";
  foot.setAttribute("aria-hidden", "true");
  for (const [keys, text] of [[["↑", "↓"], t("palette.move")], [["Enter"], t("palette.run")], [["Esc"], t("palette.close")]] as const) {
    const part = document.createElement("span");
    for (const key of keys) {
      const kbd = document.createElement("kbd");
      kbd.className = "ua-kbd";
      kbd.textContent = key;
      part.append(kbd);
    }
    part.append(document.createTextNode(` ${text}`));
    foot.append(part);
  }
  box.append(label, input, list, foot);
  root.append(box);
  document.body.append(root);

  let shown: PaletteItem[] = [];
  let selected = 0;
  let from: Element | null = null;
  let all: PaletteItem[] = [];

  const render = () => {
    shown = filterPalette(all, input.value);
    selected = nextIndex(selected, "", shown.length);
    list.replaceChildren();
    let group = "";
    shown.forEach((item, index) => {
      if (item.group !== group) {
        group = item.group;
        const head = document.createElement("li");
        head.className = "ua-palette__group";
        head.setAttribute("role", "presentation");
        head.textContent = group;
        list.append(head);
      }
      const option = document.createElement("li");
      option.id = `ua-palette-o${index}`;
      option.className = "ua-palette__opt";
      option.setAttribute("role", "option");
      option.setAttribute("aria-selected", String(index === selected));
      const title = document.createElement("span");
      title.textContent = item.title;
      option.append(title);
      if (item.hint) {
        const hint = document.createElement("span");
        hint.className = "ua-palette__hint";
        hint.textContent = item.hint;
        option.append(hint);
      }
      option.addEventListener("mousedown", (event) => event.preventDefault());
      option.addEventListener("click", () => runAt(index));
      list.append(option);
    });
    if (shown.length === 0) {
      const empty = document.createElement("li");
      empty.className = "ua-palette__group";
      empty.setAttribute("role", "presentation");
      empty.textContent = t("palette.empty");
      list.append(empty);
      input.removeAttribute("aria-activedescendant");
      return;
    }
    input.setAttribute("aria-activedescendant", `ua-palette-o${selected}`);
    list.querySelector(`#ua-palette-o${selected}`)?.scrollIntoView?.({ block: "nearest" });
  };
  const setInert = (on: boolean) => {
    for (const element of behind()) if (element instanceof HTMLElement) element.inert = on;
  };
  const close = () => {
    if (root.hidden) return;
    root.hidden = true;
    setInert(false);
    if (from instanceof HTMLElement && from.isConnected) from.focus();
  };
  const runAt = (index: number) => {
    const item = shown[index];
    if (!item) return;
    root.hidden = true;
    setInert(false);
    item.run();
  };
  const open = () => {
    if (!root.hidden) return;
    from = document.activeElement;
    all = source();
    input.value = "";
    selected = 0;
    root.hidden = false;
    setInert(true);
    render();
    input.focus();
  };
  input.addEventListener("input", () => {
    selected = 0;
    render();
  });
  input.addEventListener("keydown", (event) => {
    if (["ArrowDown", "ArrowUp"].includes(event.key) || (["Home", "End"].includes(event.key) && event.ctrlKey)) {
      event.preventDefault();
      selected = nextIndex(selected, event.key, shown.length);
      render();
    } else if (event.key === "Enter") {
      event.preventDefault();
      runAt(selected);
    } else if (event.key === "Escape") {
      event.preventDefault();
      close();
    } else if (event.key === "Tab") {
      event.preventDefault();
    }
  });
  root.addEventListener("click", (event) => {
    if (event.target === root) close();
  });
  document.addEventListener("keydown", (event) => {
    if (!isPaletteShortcut(event)) return;
    if (!document.querySelector(".desk")) return;
    event.preventDefault();
    if (root.hidden) open();
    else close();
  });
  return { open, close, element: root };
}
