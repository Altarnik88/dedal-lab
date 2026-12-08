import { t } from "../i18n.ts";
import { Api, ApiError } from "../api.ts";
import { commitMutation, createKeyStore } from "../mutation-key.ts";

const keys = createKeyStore();
const SENTINEL = "UA_MODERATION_CHUNK_SENTINEL";
const REASONS = ["spam", "abuse", "off_topic", "duplicate", "other"];

type Item = {
  id: string;
  author: string;
  body: string;
  status: string;
  revision: number;
  reason_code: string | null;
  note: string | null;
};

export async function mount(root: HTMLElement, api: Api, role: string): Promise<void> {
  root.replaceChildren();
  const heading = document.createElement("h1");
  heading.textContent = t("mod.title");
  const status = document.createElement("p");
  status.className = "ua-status";
  const list = document.createElement("div");
  const detail = document.createElement("div");
  const next = button(t("mod.next"));
  next.hidden = true;
  status.textContent = t("mod.opening");
  root.append(heading, list, detail, next, status);
  let items: Item[] = [];
  let index = 0;
  const paint = (): void => {
    list.replaceChildren();
    for (const item of items) {
      const row = document.createElement("button");
      row.type = "button";
      row.className = "quiet";
      const dot = document.createElement("i");
      dot.className = `dot ${dotKind(item.status)}`;
      const words = document.createElement("span");
      words.className = item.status === "approved" ? "is-live" : item.status === "rejected" || item.status === "hidden" ? "is-bad" : "is-wait";
      words.textContent = `${statusWord(item.status)} · ${item.author}`;
      row.append(dot, words);
      row.addEventListener("click", () => {
        index = items.findIndex((candidate) => candidate.id === item.id);
        show();
      });
      list.append(row);
    }
    show();
  };
  const show = (): void => {
    detail.replaceChildren();
    const item = items[index];
    next.hidden = items.length === 0;
    if (!item) {
      const empty = document.createElement("p");
      empty.className = "empty";
      empty.textContent = t("mod.empty");
      detail.append(empty);
      return;
    }
    const body = document.createElement("p");
    body.className = "ua-item";
    body.textContent = item.body;
    const actions = document.createElement("div");
    actions.className = "actions";
    const reason = document.createElement("select");
    reason.setAttribute("aria-label", t("mod.reason"));
    for (const code of REASONS) {
      const option = document.createElement("option");
      option.value = code;
      option.textContent = reasonWord(code);
      reason.append(option);
    }
    const note = document.createElement("input");
    note.setAttribute("aria-label", t("mod.note"));
    actions.append(reason, note);
    detail.append(body, actions);
    if (role === "owner" || role === "admin" || role === "manager") {
      for (const action of ["approve", "reject", "hide"] as const) {
        const control = button(action === "approve" ? t("mod.approve") : action === "reject" ? t("mod.reject") : t("mod.hide"));
        control.addEventListener("click", () => {
          const payload = { expected_revision: item.revision, action, reason_code: reason.value, note: note.value || undefined };
          void commitMutation(keys, `moderation-decide\n${item.id}\n${item.revision}\n${action}\n${reason.value}\n${note.value}`, (key) => api.decideModeration(item.id, payload, key))
            .then(async () => {
              status.textContent = t("mod.recorded");
              await load();
            })
            .catch((error: unknown) => {
              status.textContent = error instanceof ApiError && error.status === 409 ? t("mod.already") : t("mod.err.queue");
            });
        });
        actions.append(control);
      }
    }
  };
  const load = async (): Promise<void> => {
    const body = await api.moderationItems();
    items = body.items;
    if (index >= items.length) index = 0;
    paint();
  };
  next.addEventListener("click", () => {
    if (items.length === 0) return;
    index = (index + 1) % items.length;
    show();
    status.textContent = t("mod.next");
  });
  try {
    await load();
    if (items.length === 0) status.textContent = "";
  } catch {
    next.hidden = true;
    detail.replaceChildren();
    const fail = document.createElement("p");
    fail.className = "empty";
    fail.textContent = t("mod.err.open");
    detail.append(fail);
    status.textContent = "";
  }
  void SENTINEL;
}

function dotKind(status: string): string {
  if (status === "approved") return "ok";
  if (status === "rejected" || status === "hidden") return "bad";
  return "";
}

function reasonWord(code: string): string {
  if (code === "spam") return t("mod.r.spam");
  if (code === "abuse") return t("mod.r.abuse");
  if (code === "off_topic") return t("mod.r.offtopic");
  if (code === "duplicate") return t("mod.r.duplicate");
  return t("mod.r.other");
}

function statusWord(status: string): string {
  if (status === "approved") return t("mod.s.approved");
  if (status === "rejected") return t("mod.s.rejected");
  if (status === "hidden") return t("mod.s.hidden");
  return t("mod.s.pending");
}

function button(text: string): HTMLButtonElement {
  const element = document.createElement("button");
  element.type = "button";
  element.className = "quiet";
  element.textContent = text;
  return element;
}
