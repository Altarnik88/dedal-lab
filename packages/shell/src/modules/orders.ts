import { t } from "../i18n.ts";
import { Api, ApiError, type CatalogListItem, type Session } from "../api.ts";
import { createDrawer, type Drawer } from "../chrome/drawer.ts";
import { setBar } from "../chrome/bar.ts";
import { currentOrders, oldestNew, onOrders, replaceOrder, setOrders, takeRequestedOrder } from "./orders-live.ts";

export { currentOrders, requestOrder, watch } from "./orders-live.ts";
import {
  assigneeLabel,
  assigneeListText,
  failureText,
  formatMinor,
  formatWhen,
  humanNumber,
  journalLine,
  lineAmount,
  posterSrc,
  problemCode,
  RAIL_PHASES,
  railState,
  statusOf,
  STATUSES,
  visibleOrders,
  type DeskAction,
  type DeskItem,
  type DeskMessage,
  type DeskOrder,
} from "./orders-desk.ts";

type Photos = Record<string, string | null | undefined>;

let drawer: Drawer | null = null;
let drawerClosed: (() => void) | null = null;

function orderDrawer(): Drawer {
  if (!drawer || !drawer.element.isConnected) {
    drawer = createDrawer({ id: "order-drawer", wide: true, onClose: () => drawerClosed?.() });
  }
  return drawer;
}

export async function mount(host: HTMLElement, api: Api, session: Session): Promise<void> {
  const photos = await loadPhotos(api);
  const canPhase = session.capabilities.includes("orders.phase");
  const canMessage = session.capabilities.includes("orders.message");
  const canAssign = session.capabilities.includes("orders.assign");
  const staffId = currentStaffId(session);
  let mode: { kind: "list" } | { kind: "card"; id: string } = { kind: "list" };
  let phase = "";
  let query = "";
  let dirty = false;
  let conflict = false;
  host.replaceChildren();
  const listRoot = document.createElement("section");
  listRoot.className = "rq";
  host.append(listRoot);
  let root: HTMLElement = listRoot;
  const panel = orderDrawer();
  drawerClosed = () => {
    if (!listRoot.isConnected) return;
    const was = mode.kind === "card" ? mode.id : "";
    mode = { kind: "list" };
    dirty = false;
    conflict = false;
    root = listRoot;
    paintList();
    // The list was repainted under the drawer; give focus back to the row of the order that was open.
    if (was) listRoot.querySelector<HTMLElement>(`.rq-card[data-id="${CSS.escape(was)}"]`)?.focus();
  };

  const redraw = () => {
    if (!listRoot.isConnected) {
      stopTicks();
      return;
    }
    paintList();
    if (mode.kind !== "card") return;
    // Repaint the open card only when the order itself changed, so focus inside the drawer survives the poll.
    const id = mode.id;
    const order = currentOrders().find((item) => item.id === id);
    if (!order || `${order.version}:${order.phase}` !== shownVersion) paintCard(id);
  };
  let shownVersion = "";
  const onTick = () => {
    if (mode.kind === "card" && dirty) {
      const note = root.querySelector<HTMLElement>(".rq-live");
      if (note) {
        note.hidden = false;
        note.textContent = t("orders.changedElsewhere");
      }
      return;
    }
    redraw();
  };
  const stopTicks = onOrders(onTick);

  function openCard(id: string, opener?: Element | null): void {
    mode = { kind: "card", id };
    dirty = false;
    paintCard(id);
    panel.open(opener);
  }

  function paintList(): void {
    if (mode.kind === "list") dirty = false;
    const root = listRoot;
    root.replaceChildren();
    const title = document.createElement("h1");
    title.textContent = t("orders.title");
    const tools = document.createElement("div");
    tools.className = "rq-tools";
    const search = document.createElement("input");
    search.type = "search";
    search.className = "rq-search";
    search.value = query;
    search.placeholder = t("orders.search");
    search.setAttribute("aria-label", t("orders.searchLabel"));
    search.addEventListener("input", () => {
      query = search.value;
      fill();
    });
    const filters = document.createElement("div");
    filters.className = "rq-filters";
    filters.setAttribute("role", "group");
    filters.setAttribute("aria-label", t("orders.status"));
    const choices = [{ phase: "", label: t("orders.all") }, ...STATUSES.map((item) => ({ phase: item.phase, label: item.label }))];
    for (const choice of choices) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "quiet";
      button.textContent = choice.label;
      if (choice.phase === phase) button.classList.add("is-on");
      button.addEventListener("click", () => {
        phase = choice.phase;
        paintList();
        listRoot.querySelector<HTMLInputElement>(".rq-search")?.focus();
      });
      filters.append(button);
    }
    tools.append(search, filters);
    const list = document.createElement("div");
    list.className = "rq-list";
    root.append(title, tools, list);
    fill();
    const oldest = oldestNew(currentOrders());
    if (mode.kind === "list") {
      if (oldest) setBar({ label: t("orders.openOldest", { n: humanNumber(oldest) }), run: () => openCard(oldest.id) });
      else setBar();
    }

    function fill(): void {
      list.replaceChildren();
      const rows = visibleOrders(currentOrders(), phase, query);
      if (rows.length === 0) {
        const empty = document.createElement("p");
        empty.className = "empty";
        empty.textContent = currentOrders().length === 0 ? t("orders.empty") : t("common.nothingFound2");
        list.append(empty);
        return;
      }
      for (const order of rows) {
        const button = document.createElement("button");
        button.type = "button";
        button.className = `rq-card rq-${statusOf(order.phase).tone}`;
        button.dataset.id = order.id;
        const head = document.createElement("span");
        head.className = "rq-head";
        const number = document.createElement("b");
        number.className = "rq-no";
        number.textContent = humanNumber(order);
        const when = document.createElement("span");
        when.className = "rq-when";
        when.textContent = formatWhen(order.submitted_at);
        head.append(number, when);
        const who = document.createElement("span");
        who.className = "rq-who";
        who.textContent = order.contact?.name || order.organization || t("orders.buyer");
        const executor = assigneeListText(order, staffId);
        if (executor) {
          const line = document.createElement("span");
          line.className = "rq-exec";
          line.textContent = executor;
          who.append(line);
        }
        const status = statusMark(order.phase);
        const strip = posters(order.items ?? [], photos);
        const total = document.createElement("span");
        total.className = "rq-total";
        total.textContent = formatMinor(order.amount_minor);
        button.append(head, who, status, strip, total);
        button.addEventListener("click", () => openCard(order.id, button));
        list.append(button);
      }
    }
  }

  function paintCard(id: string): void {
    const order = currentOrders().find((item) => item.id === id);
    root = panel.body;
    root.replaceChildren();
    panel.foot.replaceChildren();
    panel.foot.hidden = false;
    const back = document.createElement("button");
    back.type = "button";
    back.className = "ua-btn ua-btn--quiet";
    back.textContent = t("orders.back");
    back.addEventListener("click", () => panel.close(true));
    if (!order) {
      panel.heading.textContent = t("orders.title");
      const missing = document.createElement("p");
      missing.className = "empty";
      missing.textContent = t("orders.err.notFound");
      root.append(missing);
      panel.foot.append(back);
      return;
    }
    const current = order;
    shownVersion = `${current.version}:${current.phase}`;
    const locked = current.phase === "cancelled" || current.phase === "delivered" || current.phase === "completed";
    const canEdit = canPhase && !locked;
    panel.heading.textContent = t("orders.drawerTitle", { n: humanNumber(current) });
    panel.heading.parentElement?.querySelector(".rq-st")?.remove();
    panel.heading.after(statusMark(current.phase));
    const state = railState(current.phase);
    const rail = railEl(current);
    const when = document.createElement("p");
    when.className = "rq-steps";
    when.textContent = state.index >= 0
      ? t("orders.stepOf", { k: state.index + 1, status: statusOf(current.phase).label, when: formatWhen(current.submitted_at) })
      : `${statusOf(current.phase).label} · ${formatWhen(current.submitted_at)}`;
    const hero = document.createElement("div");
    hero.className = "rq-rail-wrap";
    hero.append(rail, when);
    if (canPhase && state.next) {
      const target = state.next;
      const next = document.createElement("button");
      next.type = "button";
      next.className = "ua-btn ua-btn--accent rq-next";
      next.textContent = t(state.nextLabel as "orders.next.accepted");
      next.addEventListener("click", () => {
        void run(next, "phase", async () => {
          await api.orderPhase(current.id, target, current.version);
          await reload();
          paintCard(id);
        });
      });
      panel.foot.append(next);
    } else {
      // Spec 3.2: the primary is the next step. A delivered or cancelled order has none, so the way back is secondary.
      back.className = "ua-btn ua-btn--quiet";
      back.textContent = t("orders.allOrders");
      panel.foot.append(back);
    }
    const notice = document.createElement("p");
    notice.className = "field-error rq-live";
    notice.hidden = true;
    notice.setAttribute("role", "alert");
    const refresh = document.createElement("button");
    refresh.type = "button";
    refresh.className = "quiet rq-refresh";
    refresh.textContent = t("common.refresh");
    refresh.hidden = true;
    if (conflict) {
      notice.hidden = false;
      notice.textContent = failureText(409, "cas_mismatch", "phase");
      refresh.hidden = false;
    }
    refresh.addEventListener("click", () => {
      dirty = false;
      conflict = false;
      void reload().then(() => paintCard(id));
    });
    root.append(hero, notice, refresh);
    // Customer first (design acceptance m7): at 390 it is above the fold, before the line editor.
    const people = document.createElement("dl");
    people.className = "rq-kv";
    const row = (label: string, value: Node | string): void => {
      const key = document.createElement("dt");
      key.textContent = label;
      const cell = document.createElement("dd");
      cell.append(value);
      people.append(key, cell);
    };
    row(t("orders.field.name"), current.contact?.name || t("orders.buyer"));
    const phone = current.contact?.phone?.trim();
    if (phone) row(t("orders.field.phone"), contactLink(phone, `tel:${phone.replace(/[^+\d]/g, "")}`, /\d/.test(phone)));
    const email = current.contact?.email?.trim();
    if (email) row(t("orders.field.email"), contactLink(email, `mailto:${email}`, /^[^\s@]+@[^\s@]+$/.test(email)));
    const company = companyBlock(current);
    if (company) row(t("orders.field.company"), company);
    if (current.comment) row(t("orders.field.comment"), current.comment);
    root.append(sectionHead(t("orders.customer")), people);
    const tail: HTMLElement[] = [];

    if (canPhase && !locked) {
      const other = document.createElement("details");
      other.className = "rq-other";
      const summary = document.createElement("summary");
      summary.textContent = t("orders.otherStatus");
      other.append(summary);
      const actions = document.createElement("div");
      actions.className = "rq-actions";
      for (const item of STATUSES) {
        const button = document.createElement("button");
        button.type = "button";
        button.className = "quiet";
        button.textContent = item.label;
        button.setAttribute("aria-pressed", String(statusOf(current.phase).phase === item.phase));
        if (statusOf(current.phase).phase === item.phase || locked) button.disabled = true;
        button.addEventListener("click", () => {
          void run(button, "phase", async () => {
            if (item.phase === "cancelled") await api.cancelOrder(current.id, current.version);
            else await api.orderPhase(current.id, item.phase, current.version);
            await reload();
            paintCard(id);
          });
        });
        actions.append(button);
      }
      other.append(actions);
      tail.push(other);
    }

    const lines = document.createElement("div");
    lines.className = "rq-lines";
    const total = document.createElement("p");
    total.className = "rq-card-total";
    const draft = (current.items ?? []).map((item) => ({ ...item }));
    const paintTotal = () => {
      const complete = draft.every((item) => item.unit_amount_minor != null);
      const sum = draft.reduce((acc, item) => acc + (item.unit_amount_minor ?? 0) * item.qty, 0);
      total.textContent = complete && draft.length > 0 ? formatMinor(sum) : "";
    };
    const renderLines = () => {
      lines.replaceChildren();
      for (const item of draft) {
        lines.append(lineRow(item, photos, canEdit, () => {
          dirty = true;
          paintTotal();
        }, () => {
          const index = draft.indexOf(item);
          if (index >= 0) draft.splice(index, 1);
          dirty = true;
          renderLines();
        }));
      }
    };
    renderLines();
    paintTotal();
    root.append(sectionHead(t("orders.items")), lines, total);

    if (canEdit) {
      const add = document.createElement("div");
      add.className = "rq-add";
      const select = document.createElement("select");
      select.setAttribute("aria-label", t("orders.line"));
      const blank = document.createElement("option");
      blank.value = "";
      blank.textContent = t("orders.addLine");
      select.append(blank);
      for (const card of catalogCards) {
        if (draft.some((item) => item.sku === card.sku)) continue;
        const option = document.createElement("option");
        option.value = card.sku;
        option.textContent = card.name;
        select.append(option);
      }
      select.addEventListener("change", () => {
        const card = catalogCards.find((item) => item.sku === select.value);
        if (!card) return;
        draft.push({
          sku: card.sku,
          qty: 1,
          title: card.name,
          unit_amount_minor: Math.round(card.price * 100),
        });
        dirty = true;
        select.value = "";
        renderLines();
        paintAddOptions();
      });
      add.append(select);
      const save = document.createElement("button");
      save.type = "button";
      save.className = "form";
      save.textContent = t("orders.saveLines");
      save.addEventListener("click", () => {
        void run(save, "items", async () => {
          const saved = await api.orderItems(current.id, current.version, draft);
          replaceOrder(saved);
          dirty = false;
          await reload();
          paintCard(id);
        });
      });
      root.append(add, save);
      function paintAddOptions(): void {
        const current = new Set(draft.map((item) => item.sku));
        for (const option of select.options) {
          if (!option.value) continue;
          option.disabled = current.has(option.value);
        }
      }
    }

    root.append(
      sectionHead(t("orders.assignee")),
      assigneeBlock(current, staffId, canAssign, (button, assigneeId) => {
        void run(button, "assignee", async () => {
          await api.assignOrder(current.id, current.version, assigneeId);
          conflict = false;
          dirty = false;
          await reload();
          paintCard(id);
        });
      }),
    );

    const thread = document.createElement("div");
    thread.className = "rq-thread";
    const journal = document.createElement("ol");
    journal.className = "rq-journal";
    root.append(sectionHead(t("orders.messages")), thread, sectionHead(t("orders.journal")), journal, ...tail);
    if (canPhase && !locked) {
      const cancel = document.createElement("button");
      cancel.type = "button";
      cancel.className = "rq-drop";
      cancel.textContent = t("orders.cancel");
      cancel.addEventListener("click", () => {
        void run(cancel, "phase", async () => {
          await api.cancelOrder(current.id, current.version);
          await reload();
          paintCard(id);
        });
      });
      root.append(cancel);
    }
    void loadTalk();

    async function loadTalk(): Promise<void> {
      const [messages, events] = await Promise.all([
        api.orderMessages(current.id).catch(() => ({ messages: [] as DeskMessage[] })),
        api.orderJournal(current.id).catch(() => ({ events: [] })),
      ]);
      thread.replaceChildren();
      for (const message of messages.messages) thread.append(messageRow(message));
      if (canMessage) thread.append(composer());
      journal.replaceChildren();
      for (const event of events.events) {
        const item = document.createElement("li");
        item.textContent = journalLine(event);
        journal.append(item);
      }
    }

    function composer(): HTMLFormElement {
      const form = document.createElement("form");
      form.className = "rq-compose";
      const field = document.createElement("textarea");
      field.setAttribute("aria-label", t("orders.message"));
      field.placeholder = t("orders.message");
      field.maxLength = 2000;
      const send = document.createElement("button");
      send.type = "submit";
      send.className = "primary";
      send.textContent = t("orders.send");
      form.append(field, send);
      form.addEventListener("submit", (event) => {
        event.preventDefault();
        const body = field.value.trim();
        if (!body) return;
        void run(send, "message", async () => {
          await api.orderMessage(current.id, body);
          field.value = "";
          await loadTalk();
        });
      });
      return form;
    }

    async function reload(): Promise<void> {
      const body = await api.orders();
      setOrders(body.orders, onTick);
    }
  }

  async function run(
    button: HTMLButtonElement,
    action: DeskAction,
    work: () => Promise<void>,
  ): Promise<void> {
    const note = root.querySelector<HTMLElement>(".rq-live") ?? ensureNote();
    button.disabled = true;
    try {
      await work();
      conflict = false;
      note.hidden = true;
    } catch (reason) {
      if (reason instanceof ApiError && problemCode(reason.payload) === "reauth_required") {
        openStepUp(button, async (code) => {
          await api.staffStepUpTotp(code);
          await work();
          note.hidden = true;
        });
        return;
      }
      const status = reason instanceof ApiError ? reason.status : 0;
      note.hidden = false;
      note.textContent = failureText(status, problemCode(reason instanceof ApiError ? reason.payload : null), action);
      const code = problemCode(reason instanceof ApiError ? reason.payload : null);
      if (code === "cas_mismatch" || code === "version_conflict") {
        conflict = true;
        root.querySelector<HTMLButtonElement>(".rq-refresh")?.removeAttribute("hidden");
        const refresh = root.querySelector<HTMLButtonElement>(".rq-refresh");
        if (refresh) refresh.hidden = false;
      }
    } finally {
      button.disabled = false;
    }
  }

  function ensureNote(): HTMLElement {
    const note = document.createElement("p");
    note.className = "field-error rq-live";
    note.setAttribute("role", "alert");
    root.append(note);
    return note;
  }

  redraw();
  const wanted = takeRequestedOrder();
  if (wanted && currentOrders().some((order) => order.id === wanted)) openCard(wanted);
}

function sectionHead(text: string): HTMLElement {
  const head = document.createElement("h3");
  head.className = "rq-sec";
  head.textContent = text;
  return head;
}

function railEl(order: DeskOrder): HTMLElement {
  const state = railState(order.phase);
  const rail = document.createElement("ol");
  rail.className = `ua-rail rq-rail${state.cancelled ? " is-cancelled" : ""}`;
  rail.setAttribute("aria-label", t("orders.status"));
  rail.style.setProperty("--ua-rail-p", String(Math.max(state.index, 0) / (RAIL_PHASES.length - 1)));
  RAIL_PHASES.forEach((phase, index) => {
    const station = document.createElement("li");
    station.className = "ua-rail__st";
    if (index < state.index) station.classList.add("is-done");
    if (index === state.index) station.setAttribute("aria-current", "step");
    if (index === state.index + 1 && state.next) station.classList.add("is-next");
    const name = document.createElement("b");
    name.textContent = statusOf(phase).label;
    const note = document.createElement("span");
    note.className = "rq-rail-note";
    if (index === 0) note.textContent = formatWhen(order.submitted_at);
    else if (index === state.index) note.textContent = t("orders.rail.now");
    else if (index === state.index + 1 && state.next) note.textContent = t("orders.rail.next");
    station.append(name, note);
    rail.append(station);
  });
  return rail;
}

const catalogCards: CatalogListItem[] = [];

async function loadPhotos(api: Api): Promise<Photos> {
  const photos: Photos = {};
  try {
    const body = await api.catalogItems();
    catalogCards.splice(0, catalogCards.length, ...body.items);
    for (const item of body.items) photos[item.sku] = item.photo;
  } catch {
    catalogCards.splice(0, catalogCards.length);
  }
  return photos;
}

function statusMark(phase: string): HTMLElement {
  const status = statusOf(phase);
  const mark = document.createElement("span");
  mark.className = `rq-st rq-${status.tone}`;
  mark.textContent = status.label;
  return mark;
}

function posters(items: DeskItem[], photos: Photos): HTMLElement {
  const strip = document.createElement("span");
  strip.className = "rq-strip";
  const frames = document.createElement("span");
  frames.className = "rq-posters";
  for (const item of items.slice(0, 4)) frames.append(poster(item, photos));
  const text = document.createElement("span");
  text.className = "rq-names";
  text.textContent = items.map((item) => `${item.title} × ${item.qty}`).join(", ");
  strip.append(frames, text);
  return strip;
}

function poster(item: DeskItem, photos: Photos): HTMLElement {
  const src = posterSrc(item.sku, photos[item.sku]);
  if (!src) {
    const plate = document.createElement("span");
    plate.className = "rq-plate";
    plate.textContent = item.sku;
    return plate;
  }
  const image = document.createElement("img");
  image.className = "rq-poster";
  image.src = src;
  image.alt = item.title;
  image.width = 36;
  image.height = 64;
  image.addEventListener("error", () => {
    const plate = document.createElement("span");
    plate.className = "rq-plate";
    plate.textContent = item.sku;
    image.replaceWith(plate);
  });
  return image;
}

function lineRow(
  item: DeskItem,
  photos: Photos,
  editable: boolean,
  onEdit: () => void,
  onRemove: () => void,
): HTMLElement {
  const row = document.createElement("div");
  row.className = "rq-line";
  row.append(poster(item, photos));
  const copy = document.createElement("div");
  copy.className = "rq-line-copy";
  const title = document.createElement("p");
  title.textContent = item.title;
  const sku = document.createElement("span");
  sku.className = "rq-sku";
  sku.textContent = item.unit_amount_minor != null
    ? t("orders.lineSku", { sku: item.sku, price: formatMinor(item.unit_amount_minor) })
    : t("orders.lineSkuOnly", { sku: item.sku });
  copy.append(title, sku);
  if (!editable) {
    const qtyText = document.createElement("span");
    qtyText.className = "rq-sku";
    qtyText.textContent = t("orders.qty", { qty: item.qty });
    const sum = document.createElement("span");
    sum.className = "rq-sum";
    sum.textContent = formatMinor(lineAmount(item));
    row.append(copy, qtyText, sum);
    return row;
  }
  const qty = document.createElement("input");
  qty.type = "number";
  qty.min = "1";
  qty.max = "999";
  qty.value = String(item.qty);
  qty.setAttribute("aria-label", t("orders.qtyLabel", { title: item.title }));
  qty.disabled = !editable;
  const sum = document.createElement("span");
  sum.className = "rq-sum";
  const paintSum = () => {
    sum.textContent = formatMinor(lineAmount(item));
  };
  qty.addEventListener("input", () => {
    const next = Number(qty.value);
    if (next >= 1 && next <= 999) item.qty = Math.trunc(next);
    paintSum();
    onEdit();
  });
  paintSum();
  row.append(copy, qty, sum);
  if (editable) {
    const remove = document.createElement("button");
    remove.type = "button";
    remove.className = "quiet";
    remove.textContent = t("orders.removeLine");
    remove.addEventListener("click", onRemove);
    row.append(remove);
  }
  return row;
}

const STAFF_UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

function currentStaffId(session: Session): string | null {
  const adapter = session.adapter_id?.trim();
  if (adapter) return adapter;
  const staff = session.staff_id?.trim();
  if (staff) return staff;
  const actor = session.actor.trim();
  return STAFF_UUID.test(actor) ? actor : null;
}

function assigneeBlock(
  order: DeskOrder,
  staffId: string | null,
  canAssign: boolean,
  assign: (button: HTMLButtonElement, assigneeId: string | null) => void,
): HTMLElement {
  const block = document.createElement("div");
  block.className = "rq-assignee";
  const value = document.createElement("p");
  value.className = "rq-assignee-value";
  const label = assigneeLabel(order.assignee_id, order.assignee_name, staffId);
  value.textContent = label;
  block.append(value);
  if (!canAssign) return block;
  const actions = document.createElement("div");
  actions.className = "rq-actions";
  const take = document.createElement("button");
  take.type = "button";
  take.className = "quiet";
  take.textContent = t("orders.takeIt");
  take.disabled = !staffId || label === t("orders.assignee.you");
  take.addEventListener("click", () => {
    if (!staffId) return;
    assign(take, staffId);
  });
  const clear = document.createElement("button");
  clear.type = "button";
  clear.className = "quiet";
  clear.textContent = t("orders.unassign");
  clear.disabled = label === t("orders.assignee.none");
  clear.addEventListener("click", () => assign(clear, null));
  actions.append(take, clear);
  block.append(actions);
  return block;
}

/** A phone or e-mail as a link the phone or the mail app can open; plain text when it does not look like one. */
function contactLink(text: string, href: string, valid: boolean): Node {
  if (!valid) return document.createTextNode(text);
  const link = document.createElement("a");
  link.className = "rq-link";
  link.href = href;
  link.textContent = text;
  return link;
}

function companyBlock(order: DeskOrder): HTMLElement | null {
  const company = order.company;
  const organization = order.organization?.trim();
  if (!company && !organization) return null;
  const block = document.createElement("div");
  block.className = "rq-firm";
  const name = document.createElement("span");
  name.textContent = company?.name || organization || "";
  block.append(name);
  const bits = [
    company?.inn ? t("ed.tax-id", { inn: company.inn }) : "",
    company?.kpp ? t("ed.reg", { kpp: company.kpp }) : "",
    company?.address ?? "",
  ].filter(Boolean);
  if (bits.length) {
    const meta = document.createElement("span");
    meta.className = "rq-sku";
    meta.textContent = bits.join(", ");
    block.append(meta);
  }
  return block;
}

function messageRow(message: DeskMessage): HTMLElement {
  const row = document.createElement("article");
  row.className = message.author_kind === "staff" ? "rq-msg rq-msg-staff" : "rq-msg";
  const who = document.createElement("span");
  who.className = "rq-when";
  who.textContent = `${message.author_kind === "staff" ? t("orders.who.shop") : t("orders.who.customer")}  ${formatWhen(message.created_at)}`;
  const body = document.createElement("p");
  body.textContent = message.body;
  row.append(who, body);
  return row;
}

function openStepUp(opener: HTMLElement, action: (code: string) => Promise<void>): void {
  document.querySelector(".scrim")?.remove();
  const desk = document.querySelector(".desk");
  const scrim = document.createElement("div");
  scrim.className = "scrim";
  const drawer = document.createElement("aside");
  drawer.className = "drawer";
  drawer.setAttribute("role", "dialog");
  drawer.setAttribute("aria-modal", "true");
  const heading = document.createElement("h2");
  heading.textContent = t("orders.confirmTitle");
  const field = document.createElement("input");
  field.inputMode = "numeric";
  field.autocomplete = "one-time-code";
  field.maxLength = 6;
  field.setAttribute("aria-label", t("auth.totp"));
  const submit = document.createElement("button");
  submit.type = "button";
  submit.className = "form";
  submit.textContent = t("auth.confirm");
  const cancel = document.createElement("button");
  cancel.type = "button";
  cancel.className = "quiet";
  cancel.textContent = t("shell.close");
  const error = document.createElement("p");
  error.className = "field-error";
  error.hidden = true;
  // The order drawer stays behind the confirmation and is inert while it is open.
  const drawers = [...document.querySelectorAll<HTMLElement>(".ua-drawer.is-open")];
  for (const item of drawers) item.inert = true;
  const close = () => {
    scrim.remove();
    for (const item of drawers) item.inert = false;
    if (drawers.length === 0) desk?.removeAttribute("inert");
    opener.focus();
  };
  cancel.addEventListener("click", close);
  submit.addEventListener("click", () => {
    void action(field.value).then(close).catch(() => {
      error.hidden = false;
      error.textContent = t("login.demo.rejected");
    });
  });
  drawer.addEventListener("keydown", (event) => {
    if (event.key !== "Escape") return;
    event.preventDefault();
    event.stopPropagation();
    close();
  });
  drawer.append(heading, field, submit, cancel, error);
  scrim.append(drawer);
  document.body.append(scrim);
  desk?.setAttribute("inert", "");
  field.focus();
}
