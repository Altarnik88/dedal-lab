import { t } from "../i18n.ts";
import "../article.css";
import { Api, ApiError } from "../api.ts";
import { commitMutation, createKeyStore } from "../mutation-key.ts";
import type { Block } from "./document-blocks.ts";
import { findProduct, loadCatalog, photoUrl } from "./article-catalog.ts";
import type { PageDoc } from "../api.ts";

const keys = createKeyStore();
const SENTINEL = "UA_DOCUMENT_CHUNK_SENTINEL";

export async function mount(root: HTMLElement, api: Api, role: string, capabilities: readonly string[] = []): Promise<void> {
  if (readDraft()) {
    await openEditor(root, api, role, capabilities);
    return;
  }
  await showList(root, api, role, capabilities);
}

async function showList(root: HTMLElement, api: Api, role: string, capabilities: readonly string[]): Promise<void> {
  root.replaceChildren();
  root.classList.remove("ua-article-root");
  root.closest(".layout")?.classList.remove("is-article");
  const canDraft = capabilities.includes("page.draft");
  const desk = document.createElement("section");
  desk.className = "art-desk";
  const top = document.createElement("div");
  top.className = "art-desk-top";
  const heading = document.createElement("h1");
  heading.textContent = t("nav.document");
  top.append(heading);
  if (canDraft) {
    const create = document.createElement("button");
    create.type = "button";
    create.className = "primary art-publish";
    create.textContent = t("ed.new-article");
    create.addEventListener("click", () => {
      sessionStorage.removeItem("ua-document-draft");
      void openEditor(root, api, role, capabilities);
    });
    top.append(create);
  }
  const grid = document.createElement("div");
  grid.className = "art-grid";
  grid.setAttribute("aria-busy", "true");
  desk.append(top, grid);
  root.append(desk);
  let pages: PageDoc[];
  try {
    pages = (await api.pages()).pages.filter((page) => page.document && typeof page.document.schema === "string" && page.status !== "archived");
  } catch {
    grid.removeAttribute("aria-busy");
    const fail = document.createElement("p");
    fail.className = "conflict";
    fail.textContent = t("ed.the-article-list-did-not-open");
    const retry = button(t("common.retry"));
    retry.addEventListener("click", () => void showList(root, api, role, capabilities));
    grid.append(fail, retry);
    return;
  }
  grid.removeAttribute("aria-busy");
  if (pages.length === 0) {
    const empty = document.createElement("p");
    empty.className = "empty";
    empty.textContent = canDraft ? t("ed.no-articles-yet-press-new-article") : t("ed.no-articles-yet");
    grid.append(empty);
    return;
  }
  const catalog = await loadCatalog().catch(() => []);
  for (const page of pages) {
    const card = document.createElement("button");
    card.type = "button";
    card.className = "art-card";
    card.setAttribute("aria-label", page.title || page.slug);
    const shot = document.createElement("span");
    shot.className = "art-card-shot";
    const cover = coverOf(page, catalog);
    if (cover) {
      const img = document.createElement("img");
      img.src = cover;
      img.alt = "";
      img.loading = "lazy";
      shot.append(img);
    } else {
      shot.classList.add("is-empty");
      shot.textContent = t("workshop.noPhoto");
    }
    const name = document.createElement("strong");
    name.textContent = page.title || t("ed.untitled");
    const path = document.createElement("span");
    path.className = "art-card-path";
    path.textContent = `/journal/${page.slug}`;
    const state = document.createElement("span");
    state.className = `art-card-state is-${page.status}`;
    state.textContent = page.status === "published" ? t("ed.on-the-site") : t("pages.draft");
    const size = document.createElement("span");
    size.className = "art-card-size";
    size.textContent = t("ed.blocks", { n: page.document?.blocks.length ?? 0 });
    const meta = document.createElement("span");
    meta.className = "art-card-meta";
    meta.append(state, size);
    card.append(shot, name, path, meta);
    card.addEventListener("click", () => {
      writeDraft({
        pageId: page.id,
        revision: page.revision,
        title: page.title,
        slug: page.slug,
        blocks: [],
        document: page.document ? { schema: page.document.schema, blocks: page.document.blocks as unknown[] } : undefined,
      });
      void openEditor(root, api, role, capabilities);
    });
    grid.append(card);
  }
}

function coverOf(page: PageDoc, catalog: Awaited<ReturnType<typeof loadCatalog>>): string {
  const blocks = (page.document?.blocks ?? []) as Record<string, unknown>[];
  for (const block of blocks) {
    if (block.type === "image" && typeof block.media_id === "string") return `/api/media/${block.media_id}`;
    if (block.type === "gallery" && Array.isArray(block.items)) {
      const first = block.items[0] as { media_id?: string } | undefined;
      if (first?.media_id) return `/api/media/${first.media_id}`;
    }
    if (block.type === "composition" && typeof block.sku === "string") {
      const product = findProduct(catalog, block.sku);
      if (product) return photoUrl(product);
    }
  }
  return "";
}

async function openEditor(root: HTMLElement, api: Api, role: string, capabilities: readonly string[]): Promise<void> {
  root.replaceChildren();
  const canDraft = capabilities.includes("page.draft");
  const canPublish = role === "owner" || role === "admin" || capabilities.includes("page.publish");
  const heading = document.createElement("h1");
  heading.textContent = t("nav.document");
  const status = document.createElement("p");
  status.className = "ua-status";
  const title = labeled(t("pages.field.title"));
  const slug = labeled(t("pages.field.slug"));
  root.classList.add("ua-article-root");
  root.closest(".layout")?.classList.add("is-article");
  const host = document.createElement("div");
  host.className = "ua-editor";
  const { mountEditor } = await import("./editor.ts");
  const editor = mountEditor(host, canDraft);
  const latest = button(t("ed.latest-media"));
  const conflict = document.createElement("div");
  conflict.className = "conflict";
  conflict.hidden = true;
  const conflictText = document.createElement("p");
  const keep = button(t("ed.keep-my-version"));
  const reload = button(t("ed.load-the-server-version"));
  conflict.append(conflictText, keep, reload);
  const check = button(t("pages.validate"));
  const save = button(t("pages.draft"));
  const publish = button(t("pages.publish"));
  heading.className = "art-eyebrow";
  title.label.classList.add("art-title");
  title.input.placeholder = t("ed.article-title");
  slug.label.classList.add("art-slug");
  slug.input.placeholder = "adres-stati";
  const prefix = document.createElement("span");
  prefix.className = "art-prefix";
  prefix.textContent = "/journal/";
  slug.label.insertBefore(prefix, slug.input);
  status.setAttribute("role", "status");
  latest.classList.add("art-media");
  save.classList.add("art-save");
  publish.className = "primary art-publish";
  const actions = document.createElement("div");
  actions.className = "art-actions";
  actions.append(latest, check, save);
  if (canPublish) actions.append(publish);
  const head = document.createElement("header");
  head.className = "art-head";
  const line = document.createElement("div");
  line.className = "art-line";
  const back = button(t("ed.all-articles"));
  back.classList.add("art-back");
  back.addEventListener("click", () => {
    window.clearTimeout(timer);
    sessionStorage.removeItem("ua-document-draft");
    void showList(root, api, role, capabilities);
  });
  line.append(back, heading, status);
  head.append(line, title.label, slug.label, actions);
  root.append(head, conflict, host);
  const restored = readDraft();
  let pageId = restored?.pageId ?? "";
  let revision = restored?.revision ?? 0;
  let conflicted = false;
  let unsupported = false;
  let chain: Promise<void> = Promise.resolve();
  let timer = 0;
  const showUnsupported = (): void => {
    unsupported = true;
    window.clearTimeout(timer);
    status.textContent = t("ed.unsupported-content");
    status.className = "ua-status conflict";
  };
  if (restored) {
    title.input.value = restored.title;
    slug.input.value = restored.slug;
    const stored = restored.document;
    const loaded = stored?.schema === "document/v2"
      ? editor.loadDocument(stored)
      : editor.load(restored.blocks);
    if (!loaded.ok) showUnsupported();
  }
  title.input.disabled = !canDraft;
  slug.input.disabled = !canDraft;
  latest.disabled = !canDraft;
  check.disabled = !canDraft;
  save.disabled = !canDraft;
  const showConflict = (serverRevision: number): void => {
    conflicted = true;
    window.clearTimeout(timer);
    conflict.hidden = false;
    conflictText.textContent = t("ed.revision-conflict-the-server-was-not-ove", { serverRevision });
    status.textContent = t("ed.conflict");
    status.className = "ua-status conflict";
  };
  const clearConflict = (): void => {
    conflicted = false;
    conflict.hidden = true;
  };
  const persist = (): void => {
    const article = editor.readArticle();
    const read = editor.read();
    if (!article.ok && !read.ok) return;
    writeDraft({
      pageId,
      revision,
      title: title.input.value,
      slug: slug.input.value,
      blocks: read.ok ? read.blocks : [],
      document: article.ok ? article.document : undefined,
    });
  };
  const write = async (mode: "save" | "keep"): Promise<void> => {
    if (unsupported) return;
    if (conflicted && mode !== "keep") return;
    const article = editor.readArticle();
    if (!article.ok) {
      status.textContent = t("ed.document-error");
      status.className = "ua-status";
      return;
    }
    const body = {
      title: title.input.value || t("ed.document"),
      slug: slug.input.value || "dokument",
      body: "",
      document: article.document,
    };
    status.textContent = t("ed.saving");
    status.className = "ua-status";
    const mark = pageId
      ? `document-update\n${pageId}\n${revision}\n${JSON.stringify(body)}`
      : `document-create\n${JSON.stringify(body)}`;
    try {
      const page = pageId
        ? await commitMutation(keys, mark, (key) => api.update(pageId, { ...body, expected_revision: revision }, key))
        : await commitMutation(keys, mark, (key) => api.create(body, key));
      pageId = page.id;
      revision = page.revision;
      clearConflict();
      persist();
      status.textContent = t("media.saved");
      status.className = "ua-status ok";
    } catch (error: unknown) {
      if (error instanceof ApiError && error.status === 409 && problemCode(error) === "conflict" && pageId) {
        const server = await api.page(pageId);
        showConflict(server.revision);
        return;
      }
      status.textContent = error instanceof ApiError ? explain(error) : t("ed.document-error");
      status.className = "ua-status conflict";
    }
  };
  const enqueue = (mode: "save" | "keep"): void => {
    chain = chain.then(() => write(mode));
  };
  const schedule = (): void => {
    if (!canDraft || conflicted || unsupported) return;
    window.clearTimeout(timer);
    timer = window.setTimeout(() => enqueue("save"), 400);
  };
  editor.onChange((tags) => {
    if (tags.has("ua-load") || tags.has("ua-preview")) return;
    schedule();
  });
  for (const input of [title.input, slug.input]) {
    input.addEventListener("input", () => schedule());
  }
  latest.addEventListener("click", () => {
    void api.media().then((body) => {
      const ids = body.media.map((item) => item.id);
      editor.setMediaLibrary(ids);
      status.textContent = editor.useLatestMedia() ? t("ed.media-inserted") : t("ed.no-media");
    });
  });
  check.addEventListener("click", () => {
    if (unsupported) return;
    const article = editor.readArticle();
    if (!article.ok) {
      status.textContent = t("ed.document-error");
      return;
    }
    const body = {
      title: title.input.value || t("ed.document"),
      slug: slug.input.value || "dokument",
      body: "",
      document: article.document,
    };
    void commitMutation(keys, `validate\n${JSON.stringify(body.document)}`, (key) => api.validateDocument(body, key))
      .then((result) => {
        if (result.rendered_html) editor.applyServerHtml(result.rendered_html);
        status.textContent = t("ed.checked");
        status.className = "ua-status ok";
      })
      .catch(() => {
        status.textContent = t("ed.document-error");
        status.className = "ua-status";
      });
  });
  save.addEventListener("click", () => {
    window.clearTimeout(timer);
    enqueue("save");
  });
  keep.addEventListener("click", () => {
    if (!pageId || unsupported) return;
    void api.page(pageId).then((page) => {
      revision = page.revision;
      clearConflict();
      enqueue("keep");
    });
  });
  reload.addEventListener("click", () => {
    if (!pageId) return;
    void api.page(pageId).then((page) => {
      revision = page.revision;
      if (!editor.loadDocument(page.document).ok) {
        showUnsupported();
        return;
      }
      unsupported = false;
      title.input.value = page.title;
      slug.input.value = page.slug;
      clearConflict();
      persist();
      status.textContent = t("ed.loaded-from-the-server");
      status.className = "ua-status";
    });
  });
  publish.addEventListener("click", () => {
    if (conflicted || unsupported) return;
    // Publish after every pending edit is stored, so the revision it names is the latest one.
    window.clearTimeout(timer);
    status.textContent = t("ed.publishing");
    status.className = "ua-status";
    chain = chain.then(() => write("save")).then(async () => {
      if (!pageId || conflicted || unsupported) return;
      try {
        const page = await commitMutation(keys, `document-publish\n${pageId}\n${revision}`, (key) => api.publish(pageId, revision, key));
        revision = page.revision;
        persist();
        status.textContent = t("ed.published");
        status.className = "ua-status ok";
      } catch (error: unknown) {
        if (error instanceof ApiError && error.status === 409 && problemCode(error) === "conflict") {
          const server = await api.page(pageId);
          showConflict(server.revision);
          return;
        }
        status.textContent = error instanceof ApiError ? explain(error) : t("ed.document-error");
        status.className = "ua-status conflict";
      }
    });
  });
  void SENTINEL;
}


function explain(error: ApiError): string {
  const code = problemCode(error);
  if (error.status === 401) return t("ed.the-session-ended-sign-in-again");
  if (error.status === 403 || code === "step_up_required") return t("ed.confirm-the-sign-in-with-a-code");
  if (code === "invalid_payload" || error.status === 422) {
    const payload = error.payload;
    const detail = payload && typeof payload === "object" && "detail" in payload ? String(payload.detail) : "";
    if (/alt/i.test(detail)) return t("ed.the-photo-has-no-description-alt");
    return detail ? t("ed.not-saved", { detail }) : t("ed.the-document-did-not-pass-validation");
  }
  if (error.status === 409) {
    const payload = error.payload;
    const detail = payload && typeof payload === "object" && "detail" in payload ? String(payload.detail) : "";
    if (/slug/i.test(detail)) return t("ed.this-address-is-already-taken-change-the");
    return t("ed.the-article-was-changed-in-another-tab");
  }
  if (error.status >= 500) return t("ed.the-site-did-not-respond-try-again");
  return t("ed.document-error");
}

function problemCode(error: ApiError): string {
  const payload = error.payload;
  if (!payload || typeof payload !== "object" || !("code" in payload)) return "";
  const code = payload.code;
  return typeof code === "string" ? code : "";
}

function readDraft(): { pageId: string; revision: number; title: string; slug: string; blocks: Block[]; document?: { schema?: string; blocks?: unknown[] } } | null {
  const raw = sessionStorage.getItem("ua-document-draft");
  if (!raw) return null;
  try {
    const parsed = JSON.parse(raw) as { pageId?: string; revision?: number; title?: string; slug?: string; blocks?: Block[]; document?: { schema?: string; blocks?: unknown[] } };
    if (!parsed.pageId || !Array.isArray(parsed.blocks)) return null;
    return { pageId: parsed.pageId, revision: parsed.revision ?? 0, title: parsed.title ?? "", slug: parsed.slug ?? "", blocks: parsed.blocks, document: parsed.document };
  } catch {
    return null;
  }
}

function writeDraft(value: { pageId: string; revision: number; title: string; slug: string; blocks: Block[]; document?: { schema: string; blocks: unknown[] } }): void {
  sessionStorage.setItem("ua-document-draft", JSON.stringify(value));
}

function labeled(name: string): { label: HTMLLabelElement; input: HTMLInputElement } {
  const label = document.createElement("label");
  const word = document.createElement("span");
  word.textContent = name;
  label.append(word);
  const input = document.createElement("input");
  label.append(input);
  return { label, input };
}

function button(text: string): HTMLButtonElement {
  const element = document.createElement("button");
  element.type = "button";
  element.className = "quiet";
  element.textContent = text;
  return element;
}

