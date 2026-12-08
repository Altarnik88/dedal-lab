import { takePage } from "../chrome/intent.ts";
import { t } from "../i18n.ts";
import { Api, ApiError, type PageDoc } from "../api.ts";
import { commitMutation, createKeyStore, fingerprint } from "../mutation-key.ts";

const mutationKeys = createKeyStore();

const SENTINEL = "UA_PAGES_CHUNK_SENTINEL";

export async function mount(root: HTMLElement, api: Api, role: string): Promise<void> {
  root.replaceChildren();
  const heading = document.createElement("h1");
  heading.textContent = t("pages.title");
  root.append(heading);
  const host = document.createElement("div");
  root.append(host);
  const skeleton = document.createElement("div");
  skeleton.className = "skeleton";
  host.append(skeleton);
  try {
    const listed = await api.pages();
    renderList(host, api, role, listed.pages);
    const wanted = takePage();
    const page = wanted ? listed.pages.find((item) => item.id === wanted) : undefined;
    if (page) renderForm(host, api, role, page);
  } catch (error) {
    renderFailure(host, error);
  }
  void SENTINEL;
}

function renderList(host: HTMLElement, api: Api, role: string, pages: PageDoc[]): void {
  host.replaceChildren();
  if (role !== "viewer") {
    const create = button(t("pages.newDraft"), "primary");
    create.addEventListener("click", () => renderForm(host, api, role, null));
    host.append(create);
  } else {
    const ask = button(t("pages.askDraft"), "quiet");
    ask.addEventListener("click", () => {
      const payload = { title: t("ed.request"), slug: "zapros", body: t("ed.text-2") };
      const value = fingerprint("POST", "/api/pages", payload);
      void commitMutation(mutationKeys, value, (key) => api.create(payload, key)).catch((error: unknown) => {
        const panel = document.createElement("div");
        panel.className = "denied";
        panel.textContent = error instanceof ApiError && error.status === 403
          ? t("pages.err.draftDenied")
          : t("auth.err.generic");
        host.prepend(panel);
      });
    });
    host.append(ask);
  }
  if (pages.length === 0) {
    const empty = document.createElement("p");
    empty.className = "empty";
    empty.textContent = role === "viewer" ? t("pages.emptyViewer") : t("pages.empty");
    host.append(empty);
    return;
  }
  for (const page of pages) {
    const row = document.createElement("div");
    row.className = "row";
    const text = document.createElement("div");
    const title = document.createElement("strong");
    title.textContent = page.title;
    const meta = document.createElement("small");
    meta.className = page.status === "published" ? "page-meta is-live" : "page-meta is-draft";
    meta.textContent = t("ed.rev", { slug: page.slug, n: page.status === "published" ? t("pages.published") : page.status === "draft" ? t("pages.draft") : page.status, revision: page.revision });
    text.append(title, document.createElement("br"), meta);
    row.append(text);
    const open = button(t("pages.open"), "quiet");
    open.addEventListener("click", () => renderForm(host, api, role, page));
    row.append(open);
    host.append(row);
  }
}

function renderForm(host: HTMLElement, api: Api, role: string, page: PageDoc | null): void {
  host.replaceChildren();
  const form = document.createElement("form");
  const title = field(t("pages.field.title"), page?.title ?? "");
  const slug = field(t("pages.field.slug"), page?.slug ?? "");
  const body = document.createElement("textarea");
  body.value = page?.body ?? "";
  const bodyLabel = document.createElement("label");
  bodyLabel.textContent = t("pages.field.body");
  bodyLabel.append(body);
  const status = document.createElement("p");
  status.className = "note";
  const actions = document.createElement("div");
  actions.className = "actions";
  const back = button(t("pages.back"), "quiet");
  back.type = "button";
  back.addEventListener("click", () => void mount(host.parentElement ?? host, api, role));
  const validate = button(t("pages.validate"), "quiet");
  validate.type = "button";
  const save = button(t("pages.save"), "primary");
  save.type = "submit";
  const publish = button(t("pages.publish"), "primary");
  publish.type = "button";
  if (role === "viewer") {
    validate.disabled = true;
    save.disabled = true;
    publish.disabled = true;
  }
  if (role === "editor") publish.disabled = true;
  actions.append(back, validate, save, publish);
  form.append(title.label, slug.label, bodyLabel, status, actions);
  host.append(form);
  const read = () => ({ title: title.input.value, slug: slug.input.value, body: body.value });
  let busy = false;
  async function run<T>(value: string, send: (key: string) => Promise<T>): Promise<T | undefined> {
    if (busy) return undefined;
    busy = true;
    try {
      return await commitMutation(mutationKeys, value, send);
    } finally {
      busy = false;
    }
  }
  validate.addEventListener("click", () => {
    void api.validate(read()).then(() => {
      status.className = "note ok";
      status.textContent = t("pages.validated");
    }).catch((error: unknown) => show(status, host, error, page));
  });
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const payload = page ? { ...read(), expected_revision: page.revision } : read();
    const value = page
      ? fingerprint("PATCH", `/api/pages/${page.id}`, payload)
      : fingerprint("POST", "/api/pages", payload);
    void run(value, (key) => (page ? api.update(page.id, payload, key) : api.create(payload, key)))
      .then((saved) => {
        if (saved) renderForm(host, api, role, saved);
      })
      .catch((error: unknown) => show(status, host, error, page));
  });
  publish.addEventListener("click", () => {
    if (!page) return;
    const payload = { expected_revision: page.revision };
    const value = fingerprint("POST", `/api/pages/${page.id}/publish`, payload);
    void run(value, (key) => api.publish(page.id, page.revision, key)).then((saved) => {
      if (!saved) return;
      status.className = "note ok";
      status.textContent = t("pages.publishedRev", { revision: saved.revision });
      renderForm(host, api, role, saved);
    }).catch((error: unknown) => show(status, host, error, page));
  });
}

function show(status: HTMLElement, host: HTMLElement, error: unknown, page: PageDoc | null): void {
  if (error instanceof ApiError && error.status === 409) {
    const panel = document.createElement("div");
    panel.className = "conflict";
    panel.textContent = t("pages.err.conflict");
    if (page) {
      const reload = button(t("pages.loadServer"), "quiet");
      reload.addEventListener("click", () => {
        void host.ownerDocument.defaultView?.location.reload();
      });
      panel.append(document.createElement("br"), reload);
    }
    status.replaceWith(panel);
    return;
  }
  if (!(error instanceof ApiError) || error.status >= 500) {
    status.className = "note conflict";
    status.textContent = t("pages.err.unconfirmed");
    return;
  }
  if (error instanceof ApiError && error.status === 403) {
    const panel = document.createElement("div");
    panel.className = "denied";
    panel.textContent = t("pages.err.denied");
    status.replaceWith(panel);
    return;
  }
  status.className = "note conflict";
  status.textContent = error instanceof Error ? error.message : t("pages.err.request");
}

function field(label: string, value: string): { label: HTMLLabelElement; input: HTMLInputElement } {
  const input = document.createElement("input");
  input.value = value;
  const wrap = document.createElement("label");
  wrap.append(label, input);
  return { label: wrap, input };
}

function button(text: string, kind: "primary" | "quiet"): HTMLButtonElement {
  const node = document.createElement("button");
  node.type = "button";
  node.className = kind;
  node.textContent = text;
  return node;
}

function renderFailure(host: HTMLElement, error: unknown): void {
  host.replaceChildren();
  const panel = document.createElement("div");
  panel.className = "denied";
  panel.textContent = error instanceof ApiError && error.status === 403
    ? t("pages.err.readDenied")
    : t("pages.err.load");
  host.append(panel);
}
