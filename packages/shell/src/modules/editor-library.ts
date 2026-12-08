import { t } from "../i18n.ts";
export interface LibraryItem {
  id: string;
  name: string;
  group: string;
  tags: string[];
  used: boolean;
}

export interface LibraryOptions {
  title: string;
  items: LibraryItem[];
  groups: string[];
  groupLabel?: (group: string) => string;
  currentId: string;
  sample: string;
  rowHeight?: number;
  paint: (item: LibraryItem, node: HTMLElement, text: string) => void;
  decorate?: (item: LibraryItem, cell: HTMLElement, preview: HTMLElement) => void;
  onTry: (item: LibraryItem) => void;
  onApply: (item: LibraryItem) => void;
  onRevert: () => void;
  upload?: { accept: string; onFile: (file: File) => void };
}

const stars = new Set<string>();

export function openLibrary(options: LibraryOptions): () => void {
  document.querySelector(".ed-library")?.remove();
  const root = document.createElement("section");
  root.className = "ed-library";
  root.tabIndex = -1;
  const head = document.createElement("div");
  head.className = "ed-library-head";
  const title = document.createElement("p");
  title.textContent = options.title;
  const closer = document.createElement("button");
  closer.type = "button";
  closer.className = "ed-library-x";
  closer.setAttribute("aria-label", t("shell.close"));
  closer.append(closeIcon());
  head.append(title);
  if (options.upload) {
    const input = document.createElement("input");
    input.type = "file";
    input.accept = options.upload.accept;
    input.hidden = true;
    const upload = document.createElement("button");
    upload.type = "button";
    upload.className = "quiet";
    upload.textContent = t("media.upload");
    upload.addEventListener("click", () => input.click());
    input.addEventListener("change", () => {
      const file = input.files?.[0];
      if (file) options.upload?.onFile(file);
    });
    root.addEventListener("dragover", (event) => event.preventDefault());
    root.addEventListener("drop", (event) => {
      event.preventDefault();
      const file = event.dataTransfer?.files?.[0];
      if (file) options.upload?.onFile(file);
    });
    head.append(upload, input);
  }
  head.append(closer);
  const modes = document.createElement("div");
  modes.className = "ed-segment";
  let mode: "all" | "current" | "used" | "star" = "all";
  const modeButtons: HTMLButtonElement[] = [];
  for (const [id, label] of [["all", t("orders.all")], ["current", t("ed.current")], ["used", t("ed.used-on-the-site")], ["star", t("ed.favorites")]] as const) {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = label;
    button.dataset.mode = id;
    modeButtons.push(button);
    modes.append(button);
  }
  const groups = document.createElement("div");
  groups.className = "ed-library-chips";
  const activeGroups = new Set<string>();
  for (const name of options.groups) {
    const chip = document.createElement("button");
    chip.type = "button";
    chip.className = "ed-chip";
    chip.textContent = options.groupLabel?.(name) ?? name;
    chip.addEventListener("click", () => {
      if (activeGroups.has(name)) activeGroups.delete(name);
      else activeGroups.add(name);
      chip.classList.toggle("is-on", activeGroups.has(name));
      paint();
    });
    groups.append(chip);
  }
  const search = document.createElement("input");
  search.type = "search";
  search.placeholder = t("ed.find");
  search.addEventListener("input", () => paint());
  const count = document.createElement("p");
  count.className = "ed-status";
  const scroller = document.createElement("div");
  scroller.className = "ed-library-scroll";
  const sizer = document.createElement("div");
  const grid = document.createElement("div");
  grid.className = "ed-library-grid";
  sizer.append(grid);
  scroller.append(sizer);
  root.append(head, modes, groups, search, count, scroller);
  document.body.append(root);
  root.focus();

  let filtered: LibraryItem[] = options.items;
  let index = Math.max(0, options.items.findIndex((item) => item.id === options.currentId));
  const rowH = options.rowHeight ?? 86;

  const cols = () => (root.clientWidth < 460 ? 2 : 4);

  function visible(): LibraryItem[] {
    const needle = search.value.trim().toLowerCase();
    return options.items.filter((item) => {
      if (mode === "current" && item.id !== options.currentId) return false;
      if (mode === "used" && !item.used) return false;
      if (mode === "star" && !stars.has(item.id)) return false;
      if (activeGroups.size) {
        const groupOk = activeGroups.has(item.group) || item.tags.some((tag) => activeGroups.has(tag));
        if (!groupOk) return false;
      }
      if (needle && !item.name.toLowerCase().includes(needle)) return false;
      return true;
    });
  }

  function paint(): void {
    filtered = visible();
    count.textContent = `${filtered.length}`;
    modeButtons.forEach((button) => button.classList.toggle("is-on", button.dataset.mode === mode));
    const width = cols();
    const rows = Math.ceil(filtered.length / width);
    sizer.style.height = `${Math.max(rows, 1) * rowH}px`;
    const start = Math.max(0, Math.floor(scroller.scrollTop / rowH) - 1);
    const view = Math.ceil(scroller.clientHeight / rowH) + 3;
    const from = start * width;
    const slice = filtered.slice(from, (start + view) * width);
    grid.style.transform = `translateY(${start * rowH}px)`;
    grid.replaceChildren();
    for (const item of slice) {
      const cell = document.createElement("div");
      cell.className = "ed-library-cell";
      cell.dataset.id = item.id;
      const preview = document.createElement("button");
      preview.type = "button";
      preview.className = item.id === options.currentId ? "ed-library-preview is-on" : "ed-library-preview";
      preview.dataset.id = item.id;
      options.paint(item, preview, options.sample);
      preview.addEventListener("mouseenter", () => options.onTry(item));
      preview.addEventListener("focus", () => options.onTry(item));
      preview.addEventListener("click", () => {
        if (preview.disabled) return;
        options.onApply(item);
        close();
      });
      const star = document.createElement("button");
      star.type = "button";
      star.className = stars.has(item.id) ? "ed-star is-on" : "ed-star";
      star.setAttribute("aria-label", stars.has(item.id) ? t("ed.remove-from-favorites") : t("ed.add-to-favorites"));
      star.textContent = "★";
      star.addEventListener("click", (event) => {
        event.stopPropagation();
        if (stars.has(item.id)) stars.delete(item.id);
        else stars.add(item.id);
        paint();
      });
      const name = document.createElement("span");
      name.textContent = item.name;
      cell.append(preview, star, name);
      options.decorate?.(item, cell, preview);
      grid.append(cell);
    }
  }

  function move(step: number): void {
    if (!filtered.length) return;
    index = (index + step + filtered.length) % filtered.length;
    const item = filtered[index];
    if (!item) return;
    options.onTry(item);
    const width = cols();
    const row = Math.floor(index / width);
    scroller.scrollTop = row * rowH;
    paint();
  }

  function onKey(event: KeyboardEvent): void {
    if (!document.body.contains(root)) return;
    if (event.key === "Escape") {
      options.onRevert();
      close();
      event.preventDefault();
      return;
    }
    if (event.key === "ArrowRight") { move(1); event.preventDefault(); }
    if (event.key === "ArrowLeft") { move(-1); event.preventDefault(); }
    if (event.key === "ArrowDown") { move(cols()); event.preventDefault(); }
    if (event.key === "ArrowUp") { move(-cols()); event.preventDefault(); }
    if (event.key === "Enter") {
      const item = filtered[index];
      if (item) { options.onApply(item); close(); }
      event.preventDefault();
    }
  }

  function close(): void {
    window.removeEventListener("keydown", onKey);
    root.remove();
  }

  modes.addEventListener("click", (event) => {
    const button = (event.target as HTMLElement).closest("button");
    const next = button?.dataset.mode;
    if (next === "all" || next === "current" || next === "used" || next === "star") {
      mode = next;
      paint();
    }
  });
  closer.addEventListener("click", () => { options.onRevert(); close(); });
  scroller.addEventListener("scroll", () => paint());
  window.addEventListener("keydown", onKey);
  paint();
  return close;
}

function closeIcon(): SVGSVGElement {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("width", "20");
  svg.setAttribute("height", "20");
  svg.setAttribute("aria-hidden", "true");
  for (const d of ["M18 6 6 18", "M6 6 18 18"]) {
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", d);
    path.setAttribute("fill", "none");
    path.setAttribute("stroke", "currentColor");
    path.setAttribute("stroke-width", "2");
    path.setAttribute("stroke-linecap", "round");
    svg.append(path);
  }
  return svg;
}
