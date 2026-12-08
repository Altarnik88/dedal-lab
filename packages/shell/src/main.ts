import { Api } from "./api.ts";
import { LOCALES, locale, setLocale, t, type MessageKey } from "./i18n.ts";
import { setStore, store } from "./store.ts";
import { menuFromManifest, openModule, type ModuleDesc } from "./menu.ts";
import { mountWorkshop } from "./modules/workshop.ts";
import { applyAccent, initTheme, themeToggle, type ThemePref } from "./theme/theme.ts";
import { brandMark, storeLabel, wordmarkBand } from "./theme/brand.ts";
import { closeAllDrawers, createDrawer } from "./chrome/drawer.ts";
import { barActions, initBar, setBar } from "./chrome/bar.ts";
import { createPalette, type PaletteItem } from "./chrome/palette.ts";
import { requestPage } from "./chrome/intent.ts";
import { humanNumber, statusOf } from "./modules/orders-desk.ts";
import { currentOrders, requestOrder, watch as watchOrders } from "./modules/orders-live.ts";
import type { CatalogListItem, PageDoc } from "./api.ts";

const api = new Api("");
const app = document.querySelector("#app");
if (!app) throw new Error("missing app root");

document.documentElement.lang = locale();
initTheme();
void boot(app);

async function boot(root: Element): Promise<void> {
  const org = await api.store();
  if (org) setStore(org);
  const accent = store().accent;
  if (accent) applyAccent(document.documentElement, accent);
  document.title = store().name ? `${store().name} · ${t("brand.name")}` : t("brand.name");
  const session = await api.session();
  if (!session) {
    const mode = await api.authMode();
    if (mode === "staff") {
      const staff = await import("./modules/staff-auth.ts");
      await staff.mountUnauthenticated(root, api, () => boot(root));
      return;
    }
    renderLogin(root);
    return;
  }
  const shell = document.createElement("div");
  shell.className = "desk";
  const top = document.createElement("header");
  top.className = "site-head";
  const main = document.createElement("main");
  main.id = "main";
  const nav = document.createElement("nav");
  nav.id = "site-nav";
  nav.setAttribute("aria-label", t("shell.sections"));
  const tops = new Map<string, HTMLButtonElement>();
  const markTop = (id: string) => {
    for (const [key, link] of tops) {
      if (key === id) link.setAttribute("aria-current", "page");
      else link.removeAttribute("aria-current");
    }
  };
  const resetMain = () => {
    main.removeAttribute("class");
    main.removeAttribute("data-chunk");
    closeAllDrawers();
    setBar();
  };
  const orgName = () => (store().name ? ` · ${store().name}` : "");
  const showShop = () => {
    resetMain();
    for (const item of nav.querySelectorAll("button")) item.removeAttribute("aria-current");
    main.classList.add("is-bleed");
    shell.dataset.route = "shop";
    markTop("shop");
    document.title = `${t("workshop.title")}${orgName()}`;
    void mountWorkshop(main, nav, api, session);
    window.scrollTo({ top: 0 });
    paintOver();
  };
  const logo = brandMark(showShop);
  logo.setAttribute("aria-label", `${storeLabel()}: ${t("workshop.title")}`);
  const topNav = document.createElement("nav");
  topNav.className = "top-nav";
  topNav.setAttribute("aria-label", t("shell.mainNav"));
  const tools = document.createElement("div");
  tools.className = "head-tools";
  const findBtn = document.createElement("button");
  findBtn.type = "button";
  findBtn.className = "head-find";
  findBtn.setAttribute("aria-haspopup", "dialog");
  // The name holds the visible words in their order (WCAG 2.5.3, R8 WF-4).
  findBtn.setAttribute("aria-label", `${t("palette.title")} Ctrl K`);
  findBtn.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="10.5" cy="10.5" r="6.5"/><path d="M15.5 15.5 21 21"/></svg>';
  const findWord = document.createElement("span");
  findWord.className = "head-find__word";
  findWord.textContent = t("palette.title");
  const findKey = document.createElement("kbd");
  findKey.className = "ua-kbd";
  findKey.textContent = "Ctrl K";
  // A space between the word and the key, so the computed visible text reads "Find or do Ctrl K".
  findBtn.append(findWord, " ", findKey);
  const editSw = editingSwitch();
  const menuBtn = document.createElement("button");
  menuBtn.type = "button";
  menuBtn.className = "head-menu";
  menuBtn.textContent = t("shell.menu");
  menuBtn.setAttribute("aria-expanded", "false");
  menuBtn.setAttribute("aria-controls", "site-menu");
  tools.append(findBtn, editSw, themeSwitch(), menuBtn);
  top.append(logo, topNav, tools);

  const menu = createDrawer({
    id: "site-menu",
    onClose: () => menuBtn.setAttribute("aria-expanded", "false"),
  });
  menu.heading.textContent = storeLabel();
  const menuKind = document.createElement("span");
  menuKind.className = "ua-drawer__kind";
  menuKind.textContent = t("shell.admin");
  menu.heading.after(menuKind);
  const who = document.createElement("div");
  who.className = "role-chip";
  const person = document.createElement("b");
  person.textContent = session.label || "";
  person.hidden = person.textContent === "";
  const role = document.createElement("span");
  role.textContent = roleLabel(session.role);
  const leave = document.createElement("button");
  leave.type = "button";
  leave.className = "role-leave";
  leave.textContent = t("shell.logout");
  leave.addEventListener("click", () => {
    void api.logout().then(() => window.location.assign("/"));
  });
  who.append(person, role, localeSwitch(), leave);
  menu.body.append(nav, who);
  menuBtn.addEventListener("click", () => {
    menuBtn.setAttribute("aria-expanded", "true");
    menu.open(menuBtn);
  });

  const paintOver = () => {
    top.classList.toggle("is-over", shell.dataset.route === "shop" && window.scrollY < 420);
  };
  window.addEventListener("scroll", paintOver, { passive: true });

  const selectNav = (button: HTMLButtonElement) => {
    resetMain();
    const id = button.dataset.nav ?? "";
    shell.dataset.route = id;
    markTop(id);
    paintOver();
    const label = (button.querySelector("span, b")?.textContent ?? button.textContent ?? "").replace(/\s*\d+\s*$/, "").trim();
    if (label) document.title = `${label}${orgName()}`;
    for (const item of nav.querySelectorAll("button")) item.removeAttribute("aria-current");
    button.setAttribute("aria-current", "page");
    window.scrollTo({ top: 0 });
  };
  shell.append(top, main);
  root.replaceChildren(shell);
  const palette = createPalette(() => paletteItems(), () => [shell, document.querySelector(".ua-bar"), ...document.querySelectorAll(".ua-drawer.is-open")]);
  findBtn.addEventListener("click", () => palette.open());
  initBar(() => palette.open());
  let modules: ModuleDesc[] = [];
  let compatible = true;
  let adapterCaps: string[] = [];
  try {
    const loaded = await api.manifest();
    modules = menuFromManifest(loaded.manifest.modules, session.capabilities);
    adapterCaps = loaded.manifest.capabilities;
    compatible = loaded.compatible;
  } catch {
    compatible = false;
  }
  if (!compatible) {
    const note = document.createElement("p");
    note.className = "conflict";
    note.textContent = t("shell.incompatible");
    main.append(note);
  }
  ensureModule(modules, "media", t("nav.media"), "media.read", session.capabilities);
  if (adapterCaps.includes("moderation.read")) {
    ensureModule(modules, "moderation", t("nav.moderation"), "moderation.read", session.capabilities);
  }
  ensureModule(modules, "orders", t("nav.orders"), "orders.read", session.capabilities);
  const entries = new Map<string, HTMLButtonElement>();
  const navLink = (id: string, title: string, onClick: () => void) => {
    const link = document.createElement("button");
    link.type = "button";
    link.dataset.nav = id;
    link.setAttribute("aria-label", title);
    const word = document.createElement("span");
    word.textContent = title;
    const count = document.createElement("b");
    count.className = "nav-count";
    count.hidden = true;
    link.append(word, " ", count);
    link.addEventListener("click", () => {
      selectNav(link);
      onClick();
    });
    entries.set(id, link);
    return link;
  };
  if (session.auth === "staff" && session.capabilities.includes("staff.manage")) {
    navLink("staff", t("nav.staff"), () => {
      void import("./modules/staff-auth.ts").then((staff) => staff.mountManage(main, api));
    });
  }
  if (modules.length === 0 && entries.size === 0) {
    const empty = document.createElement("p");
    empty.className = "empty";
    empty.textContent = t("shell.noModules");
    main.append(empty);
    return;
  }
  for (const module of modules) {
    navLink(module.id, moduleTitle(module), () => {
      void openModule(module.id, session.capabilities, async () => {
        if (module.id === "media") {
          const media = await import("./modules/media.ts");
          await media.mount(main, api, session.role, adapterCaps);
          return;
        }
        if (module.id === "document") {
          const document = await import("./modules/document.ts");
          await document.mount(main, api, session.role, session.capabilities);
          return;
        }
        if (module.id === "moderation") {
          const moderation = await import("./modules/moderation.ts");
          await moderation.mount(main, api, session.role);
          return;
        }
        if (module.id === "catalog") {
          const products = await import("./modules/products.ts");
          await products.mount(main, api, session);
          return;
        }
        if (module.id === "templates") {
          const templates = await import("./modules/templates.ts");
          await templates.mount(main, api, session);
          return;
        }
        if (module.id === "orders") {
          const orders = await import("./modules/orders.ts");
          await orders.mount(main, api, session);
          return;
        }
        const pages = await import("./modules/pages.ts");
        await pages.mount(main, api, session.role);
      });
    });
  }
  if (session.role === "owner" || session.role === "admin") {
    navLink("editor", t("nav.editor"), () => {
      void import("./modules/visual-editor.ts").then((mod) => mod.mount(main, api, session));
    });
    navLink("journal", t("nav.journal"), () => {
      void import("./modules/journal-editor.ts").then((mod) => mod.mount(main, api, session));
    });
  }
  const groups: [string, string[]][] = [
    [t("nav.group.sales"), ["orders", "catalog", "moderation"]],
    [t("nav.group.site"), ["pages", "media", "document", "templates", "editor", "journal"]],
    [t("nav.group.admin"), ["staff"]],
  ];
  const placed = new Set<string>();
  for (const [label, titles] of groups) {
    const present = titles.filter((title) => entries.has(title));
    if (present.length === 0) continue;
    const head = document.createElement("p");
    head.className = "nav-group";
    head.textContent = label;
    nav.append(head);
    for (const title of present) {
      const button = entries.get(title);
      if (!button) continue;
      nav.append(button);
      placed.add(title);
    }
  }
  for (const [title, button] of entries) {
    if (!placed.has(title)) nav.append(button);
  }
  document.addEventListener("ua-open", (event) => {
    const title = event instanceof CustomEvent ? String(event.detail) : "";
    entries.get(title)?.click();
  });
  const ordersLink = entries.get("orders");
  const ordersCount = ordersLink?.querySelector("b");
  if (ordersCount && ordersLink && session.capabilities.includes("orders.read")) {
    watchOrders(api, ordersCount);
    const baseLabel = ordersLink.getAttribute("aria-label") ?? "";
    new MutationObserver(() => {
      const n = ordersCount.hidden ? "" : (ordersCount.textContent ?? "");
      ordersLink.setAttribute("aria-label", n ? t("orders.navCount", { title: baseLabel, n }) : baseLabel);
    }).observe(ordersCount, { childList: true, characterData: true, subtree: true, attributes: true, attributeFilter: ["hidden"] });
  }
  const topLink = (id: string, label: string, run: () => void) => {
    const link = document.createElement("button");
    link.type = "button";
    link.className = "top-link";
    link.dataset.top = id;
    const word = document.createElement("span");
    word.textContent = label;
    link.append(word);
    link.addEventListener("click", run);
    tops.set(id, link);
    topNav.append(link);
    return link;
  };
  topLink("shop", t("nav.shop"), showShop);
  for (const [id, key] of [["catalog", "nav.catalog"], ["orders", "nav.orders.short"], ["pages", "nav.pages"], ["editor", "nav.editor"]] as const) {
    const entry = entries.get(id);
    if (!entry) continue;
    const link = topLink(id, t(key), () => entry.click());
    if (id === "orders" && ordersCount) {
      const count = document.createElement("b");
      count.className = "top-count";
      count.setAttribute("aria-hidden", "true");
      const mirror = () => {
        count.hidden = ordersCount.hidden;
        count.textContent = ordersCount.textContent;
        // The top link shows the short word and the count, so its name starts with them (R8 WF-4).
        const n = count.hidden ? "" : (count.textContent ?? "");
        link.setAttribute("aria-label", n ? t("orders.navCount", { title: t(key), n }) : t(key));
      };
      mirror();
      new MutationObserver(mirror).observe(ordersCount, { childList: true, characterData: true, subtree: true, attributes: true });
      link.append(" ", count);
    }
  }

  let productCache: CatalogListItem[] = [];
  let pageCache: PageDoc[] = [];
  const refreshCaches = () => {
    void api.catalogItems().then((body) => { productCache = body.items; }).catch(() => undefined);
    if (entries.has("pages")) void api.pages().then((body) => { pageCache = body.pages; }).catch(() => undefined);
  };
  refreshCaches();
  const openEntry = (id: string) => entries.get(id)?.click();
  function paletteItems(): PaletteItem[] {
    refreshCaches();
    const items: PaletteItem[] = barActions().map((action) => ({ group: t("palette.group.screen"), title: action.label, run: action.run }));
    const go = t("palette.group.go");
    items.push({ group: go, title: t("palette.go", { place: t("nav.shop") }), run: showShop });
    for (const [id, link] of entries) {
      const label = link.querySelector("span")?.textContent ?? id;
      items.push({ group: go, title: t("palette.go", { place: label }), run: () => openEntry(id) });
    }
    items.push({ group: go, title: t("shell.logout"), run: () => void api.logout().then(() => window.location.assign("/")) });
    if (entries.has("orders")) {
      for (const order of currentOrders()) {
        items.push({
          group: t("palette.group.orders"),
          title: `${humanNumber(order)} ${order.contact?.name || order.organization || ""}`.trim(),
          hint: statusOf(order.phase).label,
          run: () => {
            requestOrder(order.id);
            openEntry("orders");
          },
        });
      }
    }
    for (const product of productCache) {
      items.push({
        group: t("palette.group.products"),
        title: product.name,
        hint: t("goods.sku", { sku: product.sku }),
        run: () => openSku(product.sku),
      });
    }
    for (const page of pageCache) {
      items.push({
        group: t("palette.group.pages"),
        title: page.title,
        hint: `/${page.slug}`,
        run: () => {
          requestPage(page.id);
          openEntry("pages");
        },
      });
    }
    const settings = t("palette.group.settings");
    items.push({ group: settings, title: t("palette.theme"), run: () => document.querySelector<HTMLButtonElement>(".site-head .ua-theme-toggle")?.click() });
    items.push({
      group: settings,
      title: editSw.getAttribute("aria-pressed") === "true" ? t("palette.editOff") : t("palette.editOn"),
      run: () => editSw.click(),
    });
    return items;
  }
  function openSku(sku: string): void {
    openEntry("catalog");
    const started = Date.now();
    const tick = () => {
      const row = document.getElementById(`good-${sku}`);
      if (row) {
        row.click();
        return;
      }
      if (Date.now() - started < 8000) window.setTimeout(tick, 50);
    };
    window.setTimeout(tick, 40);
  }
  showShop();
}

function editingSwitch(): HTMLButtonElement {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "head-edit";
  const knob = document.createElement("span");
  knob.className = "head-edit__knob";
  knob.setAttribute("aria-hidden", "true");
  const word = document.createElement("span");
  word.className = "head-edit__word";
  word.textContent = t("shell.editing");
  button.append(knob, word);
  button.setAttribute("aria-label", t("shell.editing"));
  const paint = (on: boolean) => {
    button.setAttribute("aria-pressed", String(on));
    document.body.dataset.editing = String(on);
  };
  let on = true;
  try {
    on = localStorage.getItem("ua-editing") !== "false";
  } catch {
    on = true;
  }
  paint(on);
  button.addEventListener("click", () => {
    on = !on;
    paint(on);
    try {
      localStorage.setItem("ua-editing", String(on));
    } catch {
      /* Private mode: the switch still works for this visit. */
    }
    document.dispatchEvent(new CustomEvent("ua-editing", { detail: on }));
  });
  return button;
}

function ensureModule(
  modules: ModuleDesc[],
  id: string,
  title: string,
  capability: string,
  capabilities: readonly string[],
): void {
  if (!capabilities.includes(capability) || modules.some((item) => item.id === id)) return;
  modules.push({ id, title, capability });
}

const MODULE_TITLES: Record<string, MessageKey> = {
  catalog: "nav.catalog",
  pages: "nav.pages",
  document: "nav.document",
  moderation: "nav.moderation",
  media: "nav.media",
  orders: "nav.orders",
  templates: "nav.templates",
};

function moduleTitle(module: ModuleDesc): string {
  const key = MODULE_TITLES[module.id];
  return key ? t(key) : module.title;
}

function roleLabel(role: string): string {
  if (role === "owner") return t("role.owner");
  if (role === "admin") return t("role.admin");
  if (role === "manager") return t("role.manager");
  if (role === "editor") return t("role.editor");
  if (role === "viewer") return t("role.viewer");
  return role;
}

export function localeSwitch(): HTMLElement {
  const select = document.createElement("select");
  select.className = "locale-switch";
  select.setAttribute("aria-label", t("shell.language"));
  for (const code of LOCALES) {
    const option = document.createElement("option");
    option.value = code;
    option.textContent = code.toUpperCase();
    option.selected = code === locale();
    select.append(option);
  }
  select.addEventListener("change", () => {
    setLocale(select.value === "ru" ? "ru" : "en");
    window.location.reload();
  });
  return select;
}

const THEME_LABELS: Record<ThemePref, MessageKey> = {
  system: "shell.theme.system",
  light: "shell.theme.light",
  dark: "shell.theme.dark",
};

function themeSwitch(): HTMLElement {
  return themeToggle((pref) => `${t("shell.theme")}: ${t(THEME_LABELS[pref])}`);
}

function renderLogin(root: Element): void {
  const shell = document.createElement("div");
  shell.className = "auth-desk";
  const screen = document.createElement("section");
  screen.className = "auth-screen";
  const heading = document.createElement("h1");
  heading.textContent = t("login.title");
  const copy = document.createElement("p");
  copy.textContent = t("login.demo.copy");
  const form = document.createElement("form");
  const actor = document.createElement("input");
  actor.name = "actor";
  actor.value = "demo-owner";
  actor.required = true;
  const code = document.createElement("input");
  code.name = "code";
  code.placeholder = t("login.demo.codePlaceholder");
  code.required = true;
  const ask = document.createElement("button");
  ask.type = "button";
  ask.className = "quiet";
  ask.textContent = t("login.demo.ask");
  const submit = document.createElement("button");
  submit.className = "form";
  submit.textContent = t("login.submit");
  const error = document.createElement("p");
  error.className = "denied";
  error.hidden = true;
  ask.addEventListener("click", () => {
    void api.start(actor.value).then((echoed) => {
      error.hidden = false;
      if (echoed) code.value = echoed;
      error.textContent = echoed ? t("login.demo.filled") : t("login.demo.sent");
    }).catch(() => {
      error.hidden = false;
      error.textContent = t("login.demo.askFailed");
    });
  });
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    void api.finish(actor.value, code.value).then(() => boot(root)).catch(() => {
      error.hidden = false;
      error.textContent = t("login.demo.rejected");
    });
  });
  const labelled = (text: string, field: HTMLInputElement): HTMLLabelElement => {
    const label = document.createElement("label");
    label.className = "auth-field";
    const caption = document.createElement("span");
    caption.textContent = text;
    label.append(caption, field);
    return label;
  };
  actor.autocomplete = "username";
  code.autocomplete = "one-time-code";
  code.inputMode = "numeric";
  form.append(labelled(t("login.demo.username"), actor), labelled(t("login.demo.code"), code), ask, submit, error);
  screen.append(heading, copy, form);
  const top = document.createElement("header");
  top.className = "site-head auth-head";
  const tools = document.createElement("div");
  tools.className = "auth-tools";
  tools.append(localeSwitch(), themeSwitch());
  top.append(brandMark(), tools);
  shell.append(top, screen, wordmarkBand());
  root.replaceChildren(shell);
}
