import { t } from "../i18n.ts";
import "../article.css";
import { createEmptyHistoryState, registerHistory } from "@lexical/history";
import { registerRichText } from "@lexical/rich-text";
import { $createParagraphNode, $createTextNode, $getRoot, $getSelection, $getState, $isElementNode, $isRangeSelection, $setState, type LexicalNode } from "lexical";
import { $createHeadingNode, $createQuoteNode } from "@lexical/rich-text";
import type { Block } from "./document-blocks.ts";
import {
  CompareNode,
  CtaNode,
  CTA_LABELS,
  GalleryNode,
  GifNode,
  PassportNode,
  PhotoTextNode,
  SpreadNode,
  TableNode,
  setCompareSkus,
  setCta,
  setGalleryItems,
  setGif,
  setPassportSku,
  setTableRows,
} from "./article-nodes.ts";
import { loadCatalog } from "./article-catalog.ts";
import { TEXT_STYLES, TONES, contrast, contrastVerdict, formatRatio, normHex, parseVideo, rejectedVideo, tokenHex, validHex } from "./article-color.ts";
import { applyAlign, applyLink, applyTextStyle, applyTone, blankTable, loadArticle, readArticle, type ArticleRead } from "./article-io.ts";
import {
  ImageBlockNode,
  VideoBlockNode,
  applyBlock,
  applyServerHtml,
  bindActiveEditor,
  createDocumentEditor,
  insertAtomic,
  layoutState,
  loadBlocks,
  mediaIdState,
  presetState,
  providerState,
  readBlocks,
  rememberVideo,
  registerDocumentCommands,
  setMediaLibrary,
  useLatestMedia,
  videoIdState,
  widthState,
  type LoadResult,
  type ReadResult,
} from "./lexical-document.ts";
const SENTINEL = "UA_EDITOR_CHUNK_SENTINEL";

export interface EditorHandle {
  read(): ReadResult;
  readArticle(): ArticleRead;
  load(blocks: Block[]): LoadResult;
  loadDocument(document: { schema?: string; blocks?: unknown[] } | undefined): LoadResult;
  onChange(listener: (tags: ReadonlySet<string>) => void): () => void;
  applyServerHtml(html: string): void;
  setMediaLibrary(ids: string[]): void;
  useLatestMedia(): boolean;
  destroy(): void;
}

export function mountEditor(host: HTMLElement, editable: boolean): EditorHandle {
  host.replaceChildren();
  host.classList.add("uad-editor");
  const tools = document.createElement("div");
  tools.className = "uad-tools";
  const wide = press("1440", true, () => setDev("d"));
  const narrow = press("390", false, () => setDev("m"));
  const layers = press(t("ed.layers"), false, () => setLayers(!sheet.classList.contains("is-layers")));
  layers.setAttribute("aria-label", t("ed.show-layers"));
  const preview = press(t("ed.preview"), false, () => setPreview(!host.classList.contains("is-preview")));
  tools.append(wide, narrow, layers, preview);
  const stage = document.createElement("div");
  stage.className = "uad-stage";
  const sheet = document.createElement("div");
  sheet.className = "uad-sheet";
  sheet.dataset.dev = "d";
  const background = plate("uad-layer uad-layer-bg", t("ed.0-background"), true);
  const navigation = plate("uad-layer uad-layer-nav", t("ed.2-header"), false);
  navigation.prepend(siteHeader());
  const content = plate("uad-layer uad-layer-content", t("ed.1-content"), false);
  const surface = document.createElement("div");
  surface.className = "ua-surface uad-article";
  surface.contentEditable = editable ? "true" : "false";
  surface.setAttribute("role", "textbox");
  surface.setAttribute("aria-multiline", "true");
  surface.setAttribute("aria-label", t("ed.article-text"));
  content.append(surface);
  const windows = plate("uad-layer uad-layer-overlay", t("ed.3-overlays"), true);
  const drawer = document.createElement("div");
  drawer.className = "uad-ghost";
  const drawerTitle = document.createElement("b");
  drawerTitle.textContent = t("ed.order-draft");
  const drawerNote = document.createElement("span");
  drawerNote.textContent = t("ed.right-drawer");
  drawer.append(drawerTitle, drawerNote);
  windows.append(drawer);
  const notices = plate("uad-layer uad-layer-system", t("ed.4-notifications"), true);
  const toast = document.createElement("div");
  toast.className = "uad-ghosttoast";
  toast.textContent = t("media.saved");
  notices.append(toast);
  const toolbar = document.createElement("div");
  toolbar.className = "ua-toolbar uad-float";
  toolbar.setAttribute("role", "toolbar");
  toolbar.setAttribute("aria-label", t("ed.formatting"));
  sheet.append(background, navigation, toolbar, content, windows, notices);
  stage.append(sheet);
  host.append(tools, stage);
  const editor = createDocumentEditor([PassportNode, CompareNode, GifNode, GalleryNode, TableNode, CtaNode, PhotoTextNode, SpreadNode]);
  const stopRich = registerRichText(editor);
  const stopHistory = registerHistory(editor, createEmptyHistoryState(), 300);
  const stopCommands = registerDocumentCommands(editor);
  editor.setRootElement(surface);
  editor.setEditable(editable);
  bindActiveEditor(editor);
  const bold = tool(t("ed.bold"), editable, () => formatSelection(editor, "bold"));
  const italic = tool(t("ed.italic"), editable, () => formatSelection(editor, "italic"));
  const level = document.createElement("select");
  level.setAttribute("aria-label", t("ed.heading-level"));
  level.disabled = !editable;
  for (const value of ["h1", "h2", "h3"]) {
    const option = document.createElement("option");
    option.value = value;
    option.textContent = value;
    if (value === "h2") option.selected = true;
    level.append(option);
  }
  toolbar.append(
    bold,
    italic,
    tool(t("ed.style"), editable, () => openStyles(toolbar)),
    tool(t("spec.color"), editable, () => openColors(toolbar)),
    tool(t("ed.centered"), editable, () => applyAlign(editor)),
    tool(t("ed.link"), editable, () => askLink()),
    level,
    tool(t("pages.field.title"), editable, () => applyBlock(editor, level.value === "h1" || level.value === "h3" ? level.value : "h2")),
    tool(t("ed.quote"), editable, () => applyBlock(editor, "quote")),
    tool(t("ed.contents"), editable, () => insertAtomic(editor, "toc")),
    tool(t("ed.image"), editable, () => insertAtomic(editor, "image")),
    tool(t("ed.video"), editable, () => insertAtomic(editor, "video")),
    tool(t("ed.insert"), editable, () => openInsert(toolbar)),
  );
  const place = (): void => {
    toolbar.style.left = "";
    toolbar.style.top = "";
    toolbar.style.bottom = "";
  };
  document.addEventListener("selectionchange", place);
  const listeners = new Set<(tags: ReadonlySet<string>) => void>();
  const stopUpdates = editor.registerUpdateListener(({ editorState, tags }) => {
    editorState.read(() => {
      const visit = (node: LexicalNode): void => {
        if (!$isElementNode(node)) return;
        if (node.getType() !== "root") {
          const dom = editor.getElementByKey(node.getKey());
          if (dom instanceof HTMLElement) {
            const style = node.getStyle();
            if ((dom.getAttribute("style") ?? "") !== style) {
              if (style) dom.setAttribute("style", style);
              else dom.removeAttribute("style");
            }
          }
        }
        for (const child of node.getChildren()) visit(child);
      };
      visit($getRoot());
    });
    for (const listener of listeners) listener(tags);
    place();
  });
  stage.addEventListener("dragover", (event) => {
    if (event.dataTransfer?.types.includes("Files")) event.preventDefault();
  });
  stage.addEventListener("drop", (event) => {
    const files = [...(event.dataTransfer?.files ?? [])];
    if (!files.length) {
      const video = parseVideo(event.dataTransfer?.getData("text/plain") ?? "");
      if (video) {
        event.preventDefault();
        insertVideo(video.provider, video.id);
      }
      return;
    }
    event.preventDefault();
    void takeFiles(files);
  });
  surface.addEventListener("paste", (event) => {
    const text = event.clipboardData?.getData("text/plain") ?? "";
    if (rejectedVideo(text)) {
      event.preventDefault();
      event.stopImmediatePropagation();
      notify(t("ed.this-link-cannot-be-inserted-videos-only"));
      return;
    }
    const video = parseVideo(text);
    if (video && !event.clipboardData?.files.length) {
      event.preventDefault();
      event.stopImmediatePropagation();
      insertVideo(video.provider, video.id);
    }
  }, true);
  function setDev(mode: "d" | "m"): void {
    sheet.dataset.dev = mode;
    wide.setAttribute("aria-pressed", String(mode === "d"));
    narrow.setAttribute("aria-pressed", String(mode === "m"));
  }
  function setLayers(on: boolean): void {
    const simple = window.matchMedia("(prefers-reduced-motion: reduce)").matches || (navigator.hardwareConcurrency > 0 && navigator.hardwareConcurrency <= 4);
    sheet.classList.toggle("is-layers", on);
    sheet.classList.toggle("is-flat", on && simple);
    layers.setAttribute("aria-pressed", String(on));
    surface.contentEditable = on || !editable ? "false" : "true";
  }
  function setPreview(on: boolean): void {
    host.classList.toggle("is-preview", on);
    preview.textContent = on ? t("ed.edit") : t("ed.preview");
    preview.setAttribute("aria-pressed", String(on));
    editor.setEditable(!on && editable);
    surface.contentEditable = !on && editable ? "true" : "false";
    toolbar.hidden = on;
  }
  function openStyles(anchor: HTMLElement): void {
    const box = document.createElement("div");
    box.className = "uad-tiles";
    const sample = selectedText() || "Acme Electric Kettle";
    for (const style of TEXT_STYLES) {
      const button = document.createElement("button");
      button.type = "button";
      const line = document.createElement("span");
      line.className = `uad-style-${style.id}`;
      line.textContent = sample.slice(0, 60);
      const name = document.createElement("span");
      name.textContent = style.name;
      button.append(line, name);
      button.addEventListener("click", () => { applyTextStyle(editor, style.id); closePop(); });
      box.append(button);
    }
    openPop(anchor, t("ed.text-style"), box);
  }
  function openColors(anchor: HTMLElement): void {
    const wrap = document.createElement("div");
    const swatches = document.createElement("div");
    swatches.className = "uad-swatches";
    const background = tokenHex("--ua-white");
    for (const tone of TONES) {
      const fg = tokenHex(tone.fg);
      const bg = "bg" in tone && tone.bg ? tokenHex(tone.bg) : background;
      const ratio = contrast(fg, bg);
      const button = document.createElement("button");
      button.type = "button";
      button.textContent = `${tone.name}  ${formatRatio(ratio)}`;
      button.addEventListener("click", () => { applyTone(editor, tone.id); closePop(); });
      swatches.append(button);
    }
    const free = document.createElement("div");
    free.className = "uad-free";
    const title = document.createElement("h3");
    title.textContent = t("ed.custom-colour");
    const picker = document.createElement("input");
    picker.type = "color";
    picker.value = "#141413";
    picker.setAttribute("aria-label", t("ed.palette"));
    const hex = document.createElement("input");
    hex.type = "text";
    hex.value = "#141413";
    hex.maxLength = 7;
    hex.setAttribute("aria-label", t("ed.colour-code"));
    const number = document.createElement("p");
    number.className = "uad-ratio";
    const meter = document.createElement("div");
    meter.className = "uad-meter";
    const bar = document.createElement("b");
    meter.append(bar);
    const say = document.createElement("p");
    say.className = "uad-say";
    const sample = document.createElement("div");
    sample.className = "uad-sample";
    sample.textContent = selectedText() || "Acme Electric Kettle";
    const apply = document.createElement("button");
    apply.type = "button";
    apply.textContent = t("ed.apply-custom-colour");
    const paintFree = (value: string): void => {
      if (!validHex(value)) return;
      const color = normHex(value);
      const ratio = contrast(color, background);
      const verdict = contrastVerdict(ratio);
      number.textContent = formatRatio(ratio);
      bar.style.width = `${Math.min(100, (ratio / 21) * 100)}%`;
      say.dataset.s = verdict.state;
      say.textContent = verdict.text;
      sample.style.color = color;
      sample.style.background = background;
      free.dataset.color = color;
    };
    picker.addEventListener("input", () => { hex.value = picker.value.toUpperCase(); paintFree(picker.value); });
    hex.addEventListener("input", () => { if (validHex(hex.value)) { picker.value = normHex(hex.value).toLowerCase(); paintFree(hex.value); } });
    apply.addEventListener("click", () => { if (free.dataset.color) { applyTone(editor, "free", free.dataset.color); closePop(); } });
    free.append(title, picker, hex, number, meter, say, sample, apply);
    paintFree("#141413");
    wrap.append(swatches, free);
    openPop(anchor, t("spec.color"), wrap);
  }
  function askLink(): void {
    const box = document.createElement("div");
    box.className = "uad-free";
    const input = document.createElement("input");
    input.value = "/catalog/";
    input.setAttribute("aria-label", t("ed.leads-to"));
    const hint = document.createElement("p");
    hint.textContent = t("ed.your-pages-catalog-product-journal-deliv");
    const go = document.createElement("button");
    go.type = "button";
    go.textContent = t("ed.make-a-link");
    const ok = (): boolean => /^\/(catalog|product|journal)\/|^\/(contacts|delivery)(\/|$)/.test(input.value.trim());
    input.addEventListener("input", () => { hint.textContent = ok() ? t("ed.custom-page") : t("ed.only-your-own-site-pages-starting-with"); });
    go.addEventListener("click", () => { if (!ok()) return; if (!applyLink(editor, input.value.trim())) notify(t("ed.select-a-word-for-the-link")); closePop(); });
    box.append(input, hint, go);
    openPop(toolbar, t("ed.link"), box);
  }
  function openInsert(anchor: HTMLElement): void {
    const menu = document.createElement("div");
    menu.className = "uad-menu";
    const items: [string, string, () => void][] = [
      [t("pages.field.body"), t("ed.plain-paragraph"), () => insertParagraph("body")],
      [t("ed.section"), t("ed.section-heading"), () => insertParagraph("section")],
      [t("ed.photo-or-gif"), t("ed.from-your-computer-gif-up-to-3-mb"), () => pickFiles()],
      [t("ed.photo-and-text"), t("ed.photo-beside-a-paragraph"), () => insertPhotoText()],
      [t("ed.spread"), t("ed.a-big-idea-on-dark"), () => insertSpread()],
      [t("goods.link.compare"), t("ed.two-products-from-the-catalog"), () => insertCompare()],
      [t("ed.product-passport"), t("ed.specs-and-price-from-the-catalog"), () => insertPassport()],
      [t("ed.gallery"), t("ed.several-photos-in-a-row"), () => insertGallery()],
      [t("ed.video"), t("ed.youtube-vk-or-rutube"), () => askVideo()],
      [t("ed.order"), t("ed.a-button-to-your-page"), () => insertCta()],
      [t("ed.table"), t("ed.text-in-cells"), () => insertTable()],
    ];
    for (const [name, detail, action] of items) {
      const button = document.createElement("button");
      button.type = "button";
      button.textContent = name;
      const note = document.createElement("span");
      note.textContent = detail;
      button.append(note);
      button.addEventListener("click", () => { closePop(); action(); });
      menu.append(button);
    }
    openPop(anchor, t("ed.insert"), menu);
  }
  function insertParagraph(styleId: string): void {
    editor.update(() => {
      const node = styleId === "section" ? $createHeadingNode("h2") : $createParagraphNode();
      node.append($createTextNode(""));
      node.setStyle(styleId === "section" ? "--uad-style:section" : "--uad-style:body");
      $getRoot().append(node);
    });
  }
  function insertPhotoText(): void {
    editor.update(() => {
      const block = new PhotoTextNode();
      const image = new ImageBlockNode();
      $setState(image, presetState, "content");
      $setState(image, layoutState, "center");
      $setState(image, widthState, 50);
      const text = $createParagraphNode();
      text.append($createTextNode(""));
      text.setStyle("--uad-style:body");
      block.append(image, text);
      $getRoot().append(block);
    });
  }
  function insertSpread(): void {
    editor.update(() => {
      const block = new SpreadNode();
      const quote = $createQuoteNode();
      quote.append($createTextNode(""));
      quote.setStyle("--uad-style:body;--uad-tone:night");
      block.append(quote);
      $getRoot().append(block);
    });
  }
  function insertCompare(): void {
    editor.update(() => {
      const block = new CompareNode();
      setCompareSkus(block, "09,13");
      $getRoot().append(block);
    });
  }
  function insertPassport(): void {
    void loadCatalog().then((items) => {
      const menu = document.createElement("div");
      menu.className = "uad-menu";
      for (const product of items) {
        const button = document.createElement("button");
        button.type = "button";
        button.textContent = `${product.sku}  ${product.name}`;
        button.addEventListener("click", () => {
          closePop();
          editor.update(() => {
            const block = setPassportSku(new PassportNode(), product.sku);
            $getRoot().append(block);
          });
        });
        menu.append(button);
      }
      openPop(toolbar, t("ed.product-passport"), menu);
    }).catch(() => notify(t("ed.the-catalog-is-unavailable")));
  }
  function insertGallery(): void {
    pickFiles((ids) => {
      if (ids.length < 2) { notify(t("ed.a-gallery-needs-at-least-two-photos")); return; }
      editor.update(() => {
        const block = new GalleryNode();
        setGalleryItems(block, ids.slice(0, 6).map((id) => ({ media_id: id, alt: "" })));
        $getRoot().append(block);
      });
    });
  }
  function insertCta(): void {
    editor.update(() => {
      const block = new CtaNode();
      setCta(block, CTA_LABELS[0], "/contacts");
      $getRoot().append(block);
    });
  }
  function insertTable(): void {
    editor.update(() => {
      const block = new TableNode();
      setTableRows(block, blankTable());
      $getRoot().append(block);
    });
  }
  function askVideo(): void {
    const box = document.createElement("div");
    box.className = "uad-free";
    const input = document.createElement("input");
    input.placeholder = "https://rutube.ru/video/…";
    input.setAttribute("aria-label", t("ed.video-link"));
    const hint = document.createElement("p");
    hint.textContent = t("ed.youtube-vk-or-rutube");
    const go = document.createElement("button");
    go.type = "button";
    go.textContent = t("ed.insert-video");
    go.disabled = true;
    let parsed: ReturnType<typeof parseVideo> = null;
    input.addEventListener("input", () => {
      parsed = parseVideo(input.value);
      go.disabled = !parsed;
      hint.textContent = parsed ? t("ed.video-2", { name: parsed.name, id: parsed.id }) : input.value ? t("ed.does-not-look-like-a-youtube-vk-or-rutub") : t("ed.youtube-vk-or-rutube");
      if (rejectedVideo(input.value)) hint.textContent = t("ed.this-link-cannot-be-inserted-videos-only");
    });
    go.addEventListener("click", () => { if (!parsed) return; insertVideo(parsed.provider, parsed.id); closePop(); });
    box.append(input, hint, go);
    openPop(toolbar, t("ed.video-by-link"), box);
  }
  function insertVideo(provider: string, id: string): void {
    editor.update(() => {
      let block = new VideoBlockNode();
      block = $setState(block, providerState, provider);
      block = $setState(block, videoIdState, id);
      rememberVideo(block.getKey(), provider, id);
      $getRoot().append(block);
      document.documentElement.dataset.vid = `${provider}/${$getState(block, videoIdState) || "empty"}`;
    });
    editor.update(() => {
      const last = $getRoot().getChildren().filter((node) => node.getType() === "ua-video").at(-1);
      if (last) {
        $setState(last, providerState, provider);
        $setState(last, videoIdState, id);
      }
    });
    requestAnimationFrame(() => {
      const figure = document.querySelector(".uad-article .uad-video");
      const select = figure?.querySelector("select");
      const input = figure?.querySelector("input[data-ua='video-id']");
      if (select instanceof HTMLSelectElement) select.value = provider;
      if (input instanceof HTMLInputElement && !input.value) input.value = id;
    });
  }
  function pickFiles(done?: (ids: string[]) => void): void {
    const input = document.createElement("input");
    input.type = "file";
    input.accept = "image/jpeg,image/png,image/webp,image/gif";
    input.multiple = true;
    input.addEventListener("change", () => { void takeFiles([...input.files ?? []], done); });
    input.click();
  }
  async function takeFiles(files: File[], done?: (ids: string[]) => void): Promise<void> {
    const ids: string[] = [];
    for (const file of files) {
      const gif = file.type === "image/gif" || file.name.toLowerCase().endsWith(".gif");
      if (gif && file.size > 3 * 1024 * 1024) { notify(t("ed.the-gif-is-larger-than-3-mb-shrink-it-or")); continue; }
      if (!gif && file.size > 10 * 1024 * 1024) { notify(t("ed.the-photo-is-larger-than-10-mb")); continue; }
      const bytes = new Uint8Array(await file.arrayBuffer());
      if (gif) {
        const probe = await imageSize(file).catch(() => null);
        if (!probe || Math.max(probe.width, probe.height) > 1080) { notify(t("ed.the-gif-is-wider-than-1080-px-on-the-lon")); continue; }
        const poster = await posterBlob(file);
        const gifId = await upload(bytes, "image/gif");
        const posterId = poster ? await upload(new Uint8Array(await poster.arrayBuffer()), poster.type || "image/webp") : null;
        if (!gifId || !posterId) continue;
        editor.update(() => {
          const node = new GifNode();
          setGif(node, { mediaId: gifId, posterId, alt: file.name.replace(/\.[a-z0-9]+$/i, ""), width: probe.width, height: probe.height });
          $getRoot().append(node);
        });
        ids.push(gifId);
        continue;
      }
      const id = await upload(bytes, file.type || "image/jpeg");
      if (!id) continue;
      await derive(id);
      ids.push(id);
    }
    if (done) done(ids.filter((id) => !id.startsWith("gif-skip")));
    else {
      const photos = ids.filter((_, index) => !files[index]?.type.includes("gif") && !files[index]?.name.toLowerCase().endsWith(".gif"));
      if (photos[0]) {
        editor.update(() => {
          const image = new ImageBlockNode();
          $setState(image, mediaIdState, photos[0] ?? "");
          $setState(image, presetState, "content");
          $setState(image, layoutState, "center");
          $setState(image, widthState, 100);
          $getRoot().append(image);
        });
      }
    }
  }
  void SENTINEL;
  return {
    read: () => readBlocks(editor),
    readArticle: () => readArticle(editor),
    load: (blocks) => loadBlocks(editor, blocks),
    loadDocument: (document) => loadArticle(editor, document),
    onChange(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    applyServerHtml: (html) => applyServerHtml(editor, html),
    setMediaLibrary,
    useLatestMedia: () => useLatestMedia(editor),
    destroy() {
      stopUpdates();
      stopCommands();
      stopHistory();
      stopRich();
      document.removeEventListener("selectionchange", place);
      bindActiveEditor(null);
      editor.setRootElement(null);
    },
  };
}

async function upload(bytes: Uint8Array, mime: string): Promise<string | null> {
  const session = await fetch("/api/session").then((response) => response.json()) as { csrf_token?: string };
  const response = await fetch("/api/media", {
    method: "POST",
    headers: { "content-type": mime, "x-csrf-token": session.csrf_token ?? "", "idempotency-key": crypto.randomUUID(), "x-ua-document": "v2" },
    body: bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer,
  });
  if (!response.ok) {
    notify(t("ed.file-not-accepted"));
    return null;
  }
  const payload = await response.json() as { id?: string };
  return payload.id ?? null;
}

async function derive(id: string): Promise<void> {
  const session = await fetch("/api/session").then((response) => response.json()) as { csrf_token?: string };
  await fetch(`/api/media/${id}/derivatives`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-csrf-token": session.csrf_token ?? "", "idempotency-key": crypto.randomUUID(), "x-ua-document": "v2" },
    body: JSON.stringify({ preset: "content", crop: { x: 0, y: 0, w: 1, h: 1 } }),
  });
}

function imageSize(file: File): Promise<{ width: number; height: number }> {
  return new Promise((resolve, reject) => {
    const url = URL.createObjectURL(file);
    const image = new Image();
    image.onload = () => { resolve({ width: image.naturalWidth, height: image.naturalHeight }); URL.revokeObjectURL(url); };
    image.onerror = () => { URL.revokeObjectURL(url); reject(new Error("image")); };
    image.src = url;
  });
}

function posterBlob(file: File): Promise<Blob | null> {
  return new Promise((resolve) => {
    const url = URL.createObjectURL(file);
    const image = new Image();
    image.onload = () => {
      const canvas = document.createElement("canvas");
      canvas.width = image.naturalWidth;
      canvas.height = image.naturalHeight;
      canvas.getContext("2d")?.drawImage(image, 0, 0);
      canvas.toBlob((blob) => { URL.revokeObjectURL(url); resolve(blob); }, "image/webp", 0.8);
    };
    image.onerror = () => { URL.revokeObjectURL(url); resolve(null); };
    image.src = url;
  });
}

let pop: HTMLElement | null = null;
function openPop(anchor: HTMLElement, title: string, body: HTMLElement): void {
  closePop();
  pop = document.createElement("div");
  pop.className = "uad-pop";
  pop.setAttribute("role", "dialog");
  pop.setAttribute("aria-label", title);
  const heading = document.createElement("h3");
  heading.textContent = title;
  pop.append(heading, body);
  const bar = anchor.closest(".ua-toolbar");
  if (bar) bar.after(pop);
  else anchor.after(pop);
}
function closePop(): void {
  pop?.remove();
  pop = null;
}
function notify(message: string): void {
  let stack = document.querySelector(".uad-toasts");
  if (!stack) {
    stack = document.createElement("div");
    stack.className = "uad-toasts";
    document.body.append(stack);
  }
  const item = document.createElement("div");
  item.className = "uad-ghosttoast";
  item.textContent = message;
  stack.append(item);
  window.setTimeout(() => item.remove(), 4200);
}
function selectedText(): string {
  return window.getSelection()?.toString() ?? "";
}
function plate(className: string, label: string, hidden: boolean): HTMLElement {
  const layer = document.createElement("div");
  layer.className = className;
  if (hidden) layer.setAttribute("aria-hidden", "true");
  const tag = document.createElement("span");
  tag.className = "uad-tag";
  tag.textContent = label;
  layer.append(tag);
  return layer;
}
function siteHeader(): HTMLElement {
  const row = document.createElement("div");
  row.style.display = "contents";
  const logo = document.createElement("img");
  logo.className = "uad-logo";
  logo.src = "/logo.svg";
  logo.alt = t("brand.name");
  const catalog = document.createElement("span");
  catalog.className = "uad-nav";
  catalog.textContent = t("ed.catalog");
  const journal = document.createElement("span");
  journal.className = "uad-nav";
  journal.textContent = t("goods.journal");
  const request = document.createElement("span");
  request.className = "uad-req";
  request.textContent = t("ed.order");
  row.append(logo, catalog, journal, request);
  return row;
}
function press(label: string, pressed: boolean, onClick: () => void): HTMLButtonElement {
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = label;
  button.setAttribute("aria-pressed", String(pressed));
  button.addEventListener("click", onClick);
  return button;
}
function formatSelection(editor: ReturnType<typeof createDocumentEditor>, format: "bold" | "italic"): void {
  editor.focus();
  editor.update(() => {
    const selection = $getSelection();
    if ($isRangeSelection(selection)) selection.formatText(format);
  });
}

function tool(label: string, enabled: boolean, onClick: () => void): HTMLButtonElement {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "quiet";
  button.textContent = label;
  button.disabled = !enabled;
  button.addEventListener("mousedown", (event) => event.preventDefault());
  button.addEventListener("click", onClick);
  return button;
}
