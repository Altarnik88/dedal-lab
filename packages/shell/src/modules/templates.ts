import { formatDecimal, t } from "../i18n.ts";
import { formatMoney } from "../store.ts";
import { siteAsset } from "./site-assets.ts";
import { Api, ApiError, type EditorCards, type Session } from "../api.ts";
import { checkTextOnWhite, contrastRatio, isBrass, parseHex } from "../contrast.ts";
import { mountGauge } from "../gauge.ts";
import { estimateTenths, formatTenths } from "../speed.ts";

const SENTINEL = "UA_TEMPLATES_CHUNK_SENTINEL";

type Speed = {
  scripts_kb: number;
  fonts_kb: number;
  images_kb: number;
  css_kb: number;
  document_kb: number;
  data_kb: number;
  total_kb: number;
  estimate_tenths: number;
  budget_kb: number;
  over_kb: number;
  hint: string;
  name?: string;
  zone?: string;
  price_amount?: number;
  standard?: string;
};

type TemplateCard = {
  id: string;
  kind: string;
  name: string;
  origin: string;
  applied: string;
  inherits: string | null;
  live: string | null;
  draft_label: string | null;
  speed: Speed | null;
};

type Token = { name: string; group: string; value: string; role?: string };
type Check = { id: string; label: string; status: string; detail: string; ratio?: number | null };
type FaceFile = { id: string; weight: number; style: string; bytes: number; kb: number; original_format: string; file?: string | null };
type FontFamily = { id: string; family: string; source: string; license: string | null; declared_license?: string | null; files: FaceFile[] };

// Uploaded faces load in the admin itself, through the same-origin site asset proxy, so every
// family is drawn in its own face (R6 WF-A). Built-in families already ship with the shell.
const loadedFaces = new Set<string>();
function loadUploadedFaces(families: readonly FontFamily[]): void {
  if (typeof globalThis.FontFace !== "function" || !document.fonts) return;
  for (const family of families) {
    if (family.source === "builtin") continue;
    for (const face of family.files) {
      if (!face.file || loadedFaces.has(face.file)) continue;
      loadedFaces.add(face.file);
      const loaded = new globalThis.FontFace(cleanFamily(family.family), `url(${siteAsset(face.file)}) format("woff2")`, { weight: String(face.weight), style: face.style === "italic" ? "italic" : "normal", display: "swap" });
      document.fonts.add(loaded);
      void loaded.load().catch(() => loadedFaces.delete(face.file ?? ""));
    }
  }
}

/** A family name as CSS can quote it: no quotes, backslashes or separators. */
function cleanFamily(family: string): string {
  return family.replace(/['"\\;,{}]/g, "").trim();
}

/** First family of a font stack, unquoted. */
export function firstFamily(stack: string): string {
  return (stack.split(",")[0] ?? "").trim().replace(/^['"]|['"]$/g, "");
}

/** The text stack for a family: the family, then Manrope, then the system font (R6 WF-A, n-5). */
export function textStack(family: string): string {
  const name = cleanFamily(family);
  return name === "Manrope" || !name ? "'Manrope', system-ui, sans-serif" : `'${name}', 'Manrope', system-ui, sans-serif`;
}

export function templatePowers(capabilities: readonly string[]) {
  return {
    design: capabilities.includes("design.read"),
    writeDesign: capabilities.includes("design.write"),
    publishDesign: capabilities.includes("design.publish"),
    writeTemplate: capabilities.includes("template.write"),
    publishTemplate: capabilities.includes("template.publish"),
  };
}

type View = "gallery" | "design" | "speed";

export async function mount(root: HTMLElement, api: Api, session: Session): Promise<void> {
  const powers = templatePowers(session.capabilities);
  let view: View = "gallery";
  let filter = "all";
  let query = "";
  let notice = "";
  let templates: TemplateCard[] = [];
  let tokens: Token[] = [];
  let checks: Check[] = [];
  let fonts: FontFamily[] = [];
  // Messages of the font tools sit next to the control that caused them (R6 n-1): "upload" or a font id.
  let fontNote: { at: string; text: string } | null = null;
  /** What the last upload did, when it is worth saying (R7 m-1: the same file again). */
  let uploadInfo = "";
  /** The file being checked by the font intake, shown as progress (R7 m-5). */
  let uploading: string | null = null;
  let deleting: string | null = null;
  let opened: TemplateCard | null = null;
  let publishNotice = "";
  let overArmed = false;
  let measured: EditorCards | null = null;
  let categoryTemplates: { id: string; name: string; places: number; kind: string; cards: { sku: string; name: string; price_amount: number }[] }[] = [];
  let visit: "first" | "repeat" = "first";
  let picked: string | null = null;
  let goodKb = 350;
  let heavyKb = 700;

  const paint = () => {
    root.replaceChildren();
    const page = document.createElement("section");
    page.className = "templates";
    page.dataset.chunk = SENTINEL;
    const title = document.createElement("h1");
    title.textContent = t("nav.templates");
    page.append(title);
    if (notice) page.append(alert(notice));
    page.append(tabs());
    if (view === "gallery") page.append(gallery());
    if (view === "design") page.append(design());
    if (view === "speed" && opened) page.append(speed(opened));
    root.append(page);
    measureScroll(page);
  };

  const tabs = () => {
    const row = document.createElement("div");
    row.className = "subnav";
    const items: [View, string, boolean][] = [
      ["gallery", t("ed.gallery"), true],
      ["design", t("ed.design-system"), powers.design],
    ];
    for (const [id, label, shown] of items) {
      if (!shown) continue;
      const button = document.createElement("button");
      button.type = "button";
      // Underline tabs as in the editor; brass on this page belongs to Publish (R6 n-10).
      button.className = view === id ? "subnav-tab is-on" : "subnav-tab";
      button.textContent = label;
      if (view === id) button.setAttribute("aria-current", "page");
      button.addEventListener("click", () => {
        view = id;
        paint();
      });
      row.append(button);
    }
    return row;
  };

  const categoryBoard = () => {
    const board = document.createElement("div");
    board.className = "tpl-categories";
    const title = document.createElement("h2");
    title.textContent = t("ed.categories");
    board.append(title);
    const grid = document.createElement("div");
    grid.className = "tpl-grid";
    const poster = (sku: string) => siteAsset(`assets/catalog/${sku}.svg`);
    for (const item of categoryTemplates) {
      const card = document.createElement("article");
      card.className = "tpl-card";
      const thumbs = document.createElement("div");
      thumbs.className = "tpl-thumbs";
      for (const member of item.cards) {
        const src = poster(member.sku);
        if (!src) continue;
        const img = document.createElement("img");
        img.src = src;
        img.alt = "";
        thumbs.append(img);
      }
      const name = document.createElement("h3");
      name.textContent = item.name;
      const count = document.createElement("p");
      count.textContent = item.places === 0 ? t("ed.the-journal-is-empty") : t("ed.the-edit-will-update-cards", { places: item.places });
      card.append(thumbs, name, count);
      grid.append(card);
    }
    board.append(grid);
    return board;
  };

  const gallery = () => {
    const wrap = document.createElement("div");
    wrap.className = "tpl-gallery";
    if (categoryTemplates.length) wrap.append(categoryBoard());
    const tools = document.createElement("div");
    tools.className = "filters gallery-tools";
    const search = document.createElement("input");
    search.type = "search";
    search.placeholder = t("ed.find-a-template");
    search.value = query;
    search.addEventListener("input", () => {
      query = search.value;
      paint();
      const next = root.querySelector<HTMLInputElement>("input[type=search]");
      next?.focus();
    });
    tools.append(search);
    for (const [id, label] of [
      ["all", t("orders.all")],
      ["product", t("ed.product")],
      ["category", t("spec.category")],
      ["article", t("ed.article")],
      ["page", t("ed.page")],
    ] as const) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = filter === id ? "primary" : "quiet";
      button.textContent = label;
      button.addEventListener("click", () => {
        filter = id;
        paint();
      });
      tools.append(button);
    }
    wrap.append(tools);
    for (const [origin, heading] of [
      ["live", t("ed.from-the-site")],
      ["copy", t("ed.my-templates")],
      ["blank", t("ed.start-from-scratch")],
    ] as const) {
      const items = templates.filter((item) => item.origin === origin && itemMatches(item, filter, query));
      if (items.length === 0) continue;
      const block = document.createElement("section");
      const head = document.createElement("h2");
      head.textContent = heading;
      const grid = document.createElement("div");
      grid.className = "tpl-grid";
      for (const item of items) grid.append(card(item));
      block.append(head, grid);
      wrap.append(block);
    }
    if (!wrap.querySelector(".tpl-card")) {
      wrap.append(stub(query ? t("common.nothingFound") : t("ed.no-templates")));
    }
    return wrap;
  };

  const card = (item: TemplateCard) => {
    const node = document.createElement("article");
    node.className = "tpl-card";
    const preview = document.createElement("div");
    preview.className = "tpl-preview";
    const src = LIVE_PREVIEW[item.id];
    if (src) {
      const img = document.createElement("img");
      img.src = src;
      img.alt = "";
      preview.append(img);
    } else {
      const kind = document.createElement("p");
      kind.className = "tpl-kind";
      kind.textContent = kindLabel(item.kind);
      preview.append(kind);
    }
    const name = document.createElement("h3");
    name.textContent = item.name;
    const meta = document.createElement("p");
    meta.className = "tpl-meta";
    meta.textContent = [item.draft_label, item.live].filter(Boolean).join(" · ");
    const appliedText = item.inherits
      ? t("ed.inherits", { inherits: item.inherits, n: item.applied ? `. ${item.applied}` : "" })
      : item.applied;
    const actions = document.createElement("div");
    actions.className = "filters";
    const open = document.createElement("button");
    open.type = "button";
    open.className = "quiet";
    open.textContent = item.origin === "blank" ? t("ed.create") : t("pages.open");
    open.addEventListener("click", () => {
      if (item.origin === "blank") {
        if (!powers.writeTemplate) return;
        void run(api.copyTemplate(item.id, crypto.randomUUID()).then(() => load()));
        return;
      }
      opened = item;
      publishNotice = "";
      overArmed = false;
      visit = "first";
      picked = item.id === "accessory" ? "charger" : item.id === "main" || item.id === "card" ? "blender" : null;
      view = "speed";
      paint();
    });
    if (item.origin !== "blank" || powers.writeTemplate) actions.append(open);
    if (powers.writeTemplate && item.origin !== "blank") {
      const copy = document.createElement("button");
      copy.type = "button";
      copy.className = "quiet";
      copy.textContent = t("ed.duplicate");
      copy.addEventListener("click", () => {
        void run(api.copyTemplate(item.id, crypto.randomUUID()).then(() => load()));
      });
      actions.append(copy);
    }
    node.append(preview, name, meta);
    if (appliedText) {
      const applied = document.createElement("p");
      applied.textContent = appliedText;
      node.append(applied);
    }
    node.append(actions);
    return node;
  };

  const speed = (item: TemplateCard) => {
    const wrap = document.createElement("div");
    wrap.className = "tpl-speed";
    const back = document.createElement("button");
    back.type = "button";
    back.className = "quiet";
    back.textContent = t("ed.back-to-templates");
    back.addEventListener("click", () => {
      view = "gallery";
      paint();
    });
    const head = document.createElement("div");
    head.className = "speed-head";
    const title = document.createElement("div");
    const name = document.createElement("h2");
    name.textContent = item.name;
    const meta = document.createElement("p");
    meta.className = "tpl-meta";
    meta.textContent = [item.draft_label, item.live].filter(Boolean).join(" · ");
    title.append(name);
    if (meta.textContent) title.append(meta);
    head.append(back, title);
    wrap.append(head);
    const report = item.speed;
    if (!report) {
      wrap.append(stub(t("ed.there-is-no-speed-measurement-for-this-t")));
      return wrap;
    }
    const summary = document.createElement("p");
    summary.className = "speed-summary";
    const dot = document.createElement("i");
    dot.className = zoneDot(report.zone, report.over_kb > 0);
    summary.append(
      dot,
      document.createTextNode(
        t("ed.template-speed-kb-estimate-s", { total_kb: report.total_kb, n: formatTenths(report.estimate_tenths) }),
      ),
    );
    if (report.over_kb > 0) {
      summary.append(document.createTextNode(t("ed.budget-kb-exceeded-by-kb", { budget_kb: report.budget_kb, over_kb: report.over_kb })));
    }
    if (report.zone) summary.append(document.createTextNode(`, ${zoneName(report.zone)}`));
    wrap.append(summary);
    if (report.over_kb > 0) {
      const note = document.createElement("div");
      note.className = "speed-note";
      const text = document.createElement("p");
      text.textContent = publishNotice || t("ed.the-template-is-kb-over-budget-you-can-p", { over_kb: report.over_kb, hint: report.hint });
      const actions = document.createElement("div");
      actions.className = "filters";
      if (powers.publishTemplate && item.draft_label) {
        const anyway = document.createElement("button");
        anyway.type = "button";
        anyway.className = "primary";
        anyway.textContent = t("ed.publish-anyway");
        anyway.addEventListener("click", () => {
          if (!overArmed) {
            overArmed = true;
            void publish(item.id, false);
            return;
          }
          void publish(item.id, true);
        });
        actions.append(anyway);
      }
      note.append(text, actions);
      wrap.append(note);
    } else if (powers.publishTemplate && item.draft_label) {
      const anyway = document.createElement("button");
      anyway.type = "button";
      anyway.className = "primary";
      anyway.textContent = t("pages.publish");
      anyway.addEventListener("click", () => {
        void publish(item.id, false);
      });
      wrap.append(anyway);
    }
    wrap.append(speedGauge(report));
    const chosen = measured?.cards.find((item) => item.id === picked);
    if (chosen && !chosen.parts) wrap.append(stub(t("ed.these-parts-of-the-measurement-were-not-")));
    else {
      wrap.append(speedLegend(report));
    }
    return wrap;
  };

  const speedGauge = (report: Speed) => {
    const box = document.createElement("div");
    box.className = "speed-gauge";
    const controls = document.createElement("div");
    controls.className = "filters";
    for (const [id, label] of [["first", t("ed.first-visit")], ["repeat", t("ed.repeat-visit")]] as const) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = visit === id ? "quiet is-on" : "quiet";
      button.textContent = label;
      button.addEventListener("click", () => {
        visit = id;
        paint();
      });
      controls.append(button);
    }
    if (measured) {
      for (const item of measured.cards) {
        const button = document.createElement("button");
        button.type = "button";
        button.className = picked === item.id ? "quiet is-on" : "quiet";
        button.textContent = `${item.short} ${visit === "first" ? item.first_kb : item.repeat_kb}`;
        button.addEventListener("click", () => {
          picked = item.id;
          paint();
        });
        controls.append(button);
      }
    }
    const host = document.createElement("div");
    const card = measured?.cards.find((item) => item.id === picked);
    const kb = card ? (visit === "first" ? card.first_kb : card.repeat_kb) : report.total_kb;
    mountGauge(host, kb, goodKb, heavyKb);
    const model = document.createElement("p");
    model.className = "tpl-meta";
    model.textContent = t("ed.s-transfer-model-not-lcp", { n: formatTenths(estimateTenths(kb)) });
    box.append(controls, host, model);
    return box;
  };

  const design = () => {
    const wrap = document.createElement("div");
    wrap.className = "tpl-design";
    const lead = document.createElement("div");
    lead.className = "design-lead";
    lead.append(specimen(), palette(), rulers(), radii(), buttonSpecimen(), checkBlock());
    wrap.append(lead, fontBlock());
    if (powers.publishDesign) {
      const publish = document.createElement("button");
      publish.type = "button";
      publish.className = "primary";
      publish.textContent = t("pages.publish");
      publish.addEventListener("click", () => {
        void run(api.publishDesign(crypto.randomUUID()).then(() => load()));
      });
      wrap.append(publish);
    }
    return wrap;
  };

  const specimen = () => {
    const block = document.createElement("section");
    block.className = "specimen";
    const copy = document.createElement("div");
    const title = document.createElement("p");
    title.className = "specimen-title";
    const sample = templates.find((item) => item.speed?.price_amount != null)?.speed;
    title.textContent = sample?.name ?? t("ed.sample-heading");
    const price = document.createElement("p");
    price.className = "specimen-price";
    price.textContent = sampleLine(sample);
    const count = document.createElement("div");
    count.className = "specimen-count";
    count.textContent = "100";
    // The specimen shows the draft's text font before Publish (R6 WF-A).
    const draftText = textFamily();
    title.style.fontFamily = familyFont(draftText);
    copy.append(title, price, count);
    const now = document.createElement("p");
    now.className = "tpl-meta specimen-now";
    now.textContent = t("ed.text-font-draft", { family: draftText });
    copy.append(now);
    copy.append(textFontChoice());
    if (powers.writeDesign) copy.append(fontUpload());
    const list = document.createElement("ul");
    list.className = "specimen-fonts";
    for (const family of fonts) {
      const item = document.createElement("li");
      const name = document.createElement("span");
      name.style.fontFamily = familyFont(family.family);
      name.textContent = family.family;
      const weights = new Set(family.files.map((face) => `${face.weight}-${face.style}`));
      const total = document.createElement("span");
      total.textContent = String(weights.size);
      item.append(name, total);
      list.append(item);
    }
    block.append(copy, list);
    return block;
  };

  const fontUpload = () => {
    const box = document.createElement("div");
    box.className = "font-upload";
    const input = document.createElement("input");
    input.type = "file";
    input.hidden = true;
    input.accept = ".woff2,.woff,.ttf,.otf,font/woff2,font/woff,font/ttf,font/otf";
    input.addEventListener("change", () => {
      const file = input.files?.[0];
      if (!file) return;
      input.value = "";
      uploading = file.name;
      fontNote = null;
      uploadInfo = "";
      paint();
      void file.arrayBuffer().then((buffer) =>
        fontRun("upload", () => {
          uploadInfo = "";
          return api.uploadFont(new Uint8Array(buffer), crypto.randomUUID()).then((result) => {
            if (result.upload?.duplicate) uploadInfo = t("ed.font-already-there", { family: result.upload.family });
            return load();
          });
        }).finally(() => {
          uploading = null;
          paint();
        }),
      );
    });
    const label = document.createElement("button");
    label.type = "button";
    label.className = "quiet";
    label.textContent = uploading ? t("ed.font-checking") : t("ed.upload-font");
    label.disabled = uploading !== null;
    if (uploading) label.setAttribute("aria-busy", "true");
    label.addEventListener("click", () => input.click());
    const hint = document.createElement("p");
    hint.className = "tpl-meta";
    hint.textContent = t("ed.woff2-woff-ttf-or-otf-up-to-5-mb");
    box.append(label, input, hint);
    if (uploading) {
      const progress = document.createElement("div");
      progress.className = "font-progress";
      progress.setAttribute("role", "status");
      const line = document.createElement("p");
      line.className = "tpl-meta";
      line.textContent = t("ed.font-checking-file", { name: uploading });
      const bar = document.createElement("span");
      bar.className = "font-progress-bar";
      bar.setAttribute("aria-hidden", "true");
      progress.append(line, bar);
      box.append(progress);
    } else if (fontNote?.at === "upload") box.append(fontAlert(fontNote.text));
    else if (uploadInfo) {
      const info = document.createElement("p");
      info.className = "tpl-meta font-info";
      info.setAttribute("role", "status");
      info.textContent = uploadInfo;
      box.append(info);
    }
    return box;
  };

  /** Draft text font, the first family of `--ua-font-sans`. */
  const textFamily = () => firstFamily(tokens.find((item) => item.name === "--ua-font-sans")?.value ?? "") || "Manrope";

  const useForText = (family: FontFamily) => {
    const token = tokens.find((item) => item.name === "--ua-font-sans");
    void fontRun(family.id, () =>
      api.designTokens("PUT", { name: "--ua-font-sans", value: textStack(family.family), ...(token?.role ? { role: token.role } : {}) }, crypto.randomUUID()).then(() => load()),
    );
  };

  /** Text font as a visual choice: each family's "Aa" drawn in itself, the draft's one pressed. */
  const textFontChoice = () => {
    const box = document.createElement("div");
    box.className = "font-choice";
    box.setAttribute("role", "group");
    const head = document.createElement("p");
    head.className = "font-choice-head";
    head.id = "font-choice-head";
    head.textContent = t("ed.text-font");
    box.setAttribute("aria-labelledby", head.id);
    const row = document.createElement("div");
    row.className = "font-choice-row";
    const current = textFamily();
    for (const family of fonts) {
      if (family.family === "IBM Plex Mono" || family.files.length === 0) continue;
      const pick = document.createElement("button");
      pick.type = "button";
      pick.className = "font-choice-item";
      pick.setAttribute("aria-pressed", family.family === current ? "true" : "false");
      pick.disabled = !powers.writeDesign;
      const aa = document.createElement("span");
      aa.className = "font-choice-aa";
      aa.style.fontFamily = familyFont(family.family);
      aa.textContent = "Aa";
      aa.setAttribute("aria-hidden", "true");
      const name = document.createElement("span");
      name.className = "font-choice-name";
      name.style.fontFamily = familyFont(family.family);
      name.textContent = family.family;
      pick.append(aa, name);
      if (family.family !== current) pick.addEventListener("click", () => useForText(family));
      row.append(pick);
    }
    box.append(head, row);
    return box;
  };

  async function fontRun(at: string, work: () => Promise<unknown>) {
    try {
      await work();
      fontNote = null;
      deleting = null;
      paint();
    } catch (error) {
      if (codeOf(error) === "reauth_required") {
        askStepUp(work);
        return;
      }
      // A font the site still uses: close the confirm and say what to do, in the row (R6 n-6).
      if (codeOf(error) === "font_in_use") {
        deleting = null;
        fontNote = { at, text: /live site/.test(detailOf(error)) ? t("ed.font-in-use-live") : t("ed.font-in-use-text") };
      } else fontNote = { at, text: detailOf(error) };
      paint();
    }
  }

  const fontBlock = () => {
    const block = document.createElement("section");
    block.className = "font-catalog";
    const head = document.createElement("h2");
    head.textContent = t("ed.fonts");
    block.append(head);
    for (const family of fonts) {
      const row = document.createElement("article");
      row.className = "font-row";
      const name = document.createElement("h3");
      name.textContent = family.family;
      name.style.fontFamily = familyFont(family.family);
      row.append(name);
      const license = family.license ?? (family.declared_license ? t("ed.declared-license", { license: family.declared_license }) : null);
      if (license) {
        const meta = document.createElement("p");
        meta.className = "tpl-meta";
        meta.textContent = license;
        row.append(meta);
      }
      const files = document.createElement("ul");
      files.className = "face-list";
      const grouped = new Map<string, { weight: number; style: string; bytes: number; format: string }>();
      for (const face of family.files) {
        const key = `${face.weight}-${face.style}`;
        const current = grouped.get(key) ?? { weight: face.weight, style: face.style, bytes: 0, format: face.original_format };
        current.bytes += face.bytes;
        grouped.set(key, current);
      }
      for (const face of [...grouped.values()].sort((a, b) => a.weight - b.weight)) {
        const item = document.createElement("li");
        const kb = Math.max(1, Math.round(face.bytes / 1024));
        const meta = document.createElement("span");
        meta.textContent = t("ed.kb", { weight: face.weight, style: face.style, kb, format: face.format });
        const sample = document.createElement("span");
        sample.className = "face-sample";
        sample.style.fontFamily = familyFont(family.family);
        sample.style.fontWeight = String(face.weight);
        sample.textContent = "Acme Electric Kettle";
        item.append(meta, sample);
        files.append(item);
      }
      row.append(files);
      if (powers.writeDesign) row.append(fontActions(family));
      if (fontNote?.at === family.id) row.append(fontAlert(fontNote.text));
      const totalKb = Math.round([...grouped.values()].reduce((sum, face) => sum + face.bytes, 0) / 1024);
      if (totalKb > 200) {
        const warn = document.createElement("p");
        warn.className = "font-weight";
        const mark = document.createElement("i");
        mark.className = "dot over";
        warn.append(mark, document.createTextNode(t("ed.kb-over-the-font-budget", { totalKb })));
        row.append(warn);
      }
      // No bold of its own (R7 m-2): the Journal headings (700-800) would be faux bold.
      const upright = [...grouped.values()].filter((face) => face.style === "normal");
      if (family.source === "upload" && upright.length > 0 && upright.every((face) => face.weight < 600)) {
        const warn = document.createElement("p");
        warn.className = "font-weight";
        const mark = document.createElement("i");
        mark.className = "dot over";
        const weights = upright.map((face) => face.weight).join(", ");
        warn.append(mark, document.createTextNode(t("ed.font-no-bold", { weights })));
        row.append(warn);
      }
      block.append(row);
    }
    return block;
  };

  /** "Use for text" and, for an uploaded font, Delete with an inline confirm (R6 WF-A, n-6). */
  const fontActions = (family: FontFamily) => {
    const box = document.createElement("div");
    box.className = "button-row font-actions";
    const inText = textFamily() === family.family;
    // The family already set for text is a status, not a second button (R7 WF-1).
    if (family.family !== "IBM Plex Mono" && inText) {
      const now = document.createElement("span");
      now.className = "font-current";
      now.textContent = t("ed.text-font");
      box.append(now);
    } else if (family.family !== "IBM Plex Mono") {
      const use = document.createElement("button");
      use.type = "button";
      use.className = "quiet";
      use.textContent = t("ed.use-for-text");
      use.addEventListener("click", () => useForText(family));
      box.append(use);
    }
    if (family.source === "builtin") return box;
    if (inText) {
      const why = document.createElement("p");
      why.className = "tpl-meta";
      why.textContent = t("ed.font-in-use-text");
      box.append(why);
      return box;
    }
    if (deleting === family.id) {
      const ask = document.createElement("p");
      ask.className = "font-ask";
      ask.textContent = t("ed.delete-font-ask", { family: family.family });
      const yes = document.createElement("button");
      yes.type = "button";
      yes.className = "danger";
      yes.textContent = t("ed.delete-font");
      yes.addEventListener("click", () => void fontRun(family.id, () => api.deleteFont(family.id, crypto.randomUUID()).then(() => load())));
      const no = document.createElement("button");
      no.type = "button";
      no.className = "quiet";
      no.textContent = t("ed.keep-font");
      no.addEventListener("click", () => {
        deleting = null;
        paint();
      });
      box.append(ask, yes, no);
      requestAnimationFrame(() => no.focus());
      return box;
    }
    const remove = document.createElement("button");
    remove.type = "button";
    remove.className = "quiet";
    remove.textContent = t("ed.delete-font");
    remove.addEventListener("click", () => {
      deleting = family.id;
      fontNote = null;
      paint();
    });
    box.append(remove);
    return box;
  };

  const palette = () => {
    const block = document.createElement("section");
    block.className = "palette";
    const head = document.createElement("h2");
    head.textContent = t("ed.colours");
    const colors = tokens.filter((item) => item.group === "color");
    const featured = PALETTE.map((name) => colors.find((item) => item.name === name)).filter((item): item is Token => Boolean(item));
    const rest = colors.filter((item) => !PALETTE.includes(item.name));
    const table = document.createElement("div");
    table.className = "palette-list";
    for (const token of featured) table.append(colorRow(token));
    block.append(head, table);
    if (rest.length > 0) {
      const more = document.createElement("details");
      more.className = "more-colors";
      const summary = document.createElement("summary");
      summary.textContent = t("ed.more-colours");
      const extra = document.createElement("div");
      extra.className = "palette-list";
      for (const token of rest) extra.append(colorRow(token));
      more.append(summary, extra);
      block.append(more);
    }
    if (powers.writeDesign) {
      const add = document.createElement("button");
      add.type = "button";
      add.className = "quiet";
      add.textContent = t("ed.add-colour");
      add.addEventListener("click", () => addColor());
      block.append(add);
    }
    return block;
  };

  const colorRow = (token: Token) => {
    const row = document.createElement(powers.writeDesign ? "button" : "div");
    row.className = "color-row";
    if (row instanceof HTMLButtonElement) {
      row.type = "button";
      row.addEventListener("click", () => editToken(token));
    }
    const swatch = document.createElement("i");
    swatch.className = "swatch";
    swatch.style.background = token.value;
    const name = document.createElement("span");
    name.textContent = token.name;
    const role = document.createElement("span");
    role.className = "role";
    role.textContent = colorRole(token.name);
    const contrast = document.createElement("span");
    contrast.className = "contrast";
    contrast.textContent = contrastOnWhite(token.value);
    row.append(swatch, name, role, contrast);
    return row;
  };

  const rulers = () => {
    const block = document.createElement("section");
    block.className = "rulers";
    const head = document.createElement("h2");
    head.textContent = t("ed.spacing");
    const list = document.createElement("div");
    list.className = "ruler-list";
    const steps = tokens
      .filter((item) => /^--ua-space-\d+$/.test(item.name))
      .sort((a, b) => spaceStep(a.name) - spaceStep(b.name));
    for (const token of steps) {
      const row = document.createElement(powers.writeDesign ? "button" : "div");
      row.className = "ruler";
      if (row instanceof HTMLButtonElement) {
        row.type = "button";
        row.addEventListener("click", () => editToken(token));
      }
      const name = document.createElement("span");
      name.textContent = token.name.replace("--ua-", "");
      const bar = document.createElement("i");
      const px = Number.parseFloat(token.value);
      if (Number.isFinite(px)) bar.style.width = `${px}px`;
      const value = document.createElement("span");
      value.textContent = token.value;
      row.append(name, bar, value);
      list.append(row);
    }
    block.append(head, list);
    return block;
  };

  const radii = () => {
    const block = document.createElement("section");
    block.className = "radii";
    const head = document.createElement("h2");
    head.textContent = t("ed.radii");
    const row = document.createElement("div");
    row.className = "radius-row";
    for (const [name, label] of RADIUS) {
      const token = tokens.find((item) => item.name === name);
      if (!token) continue;
      const cell = document.createElement(powers.writeDesign ? "button" : "div");
      cell.className = "radius-cell";
      if (cell instanceof HTMLButtonElement) {
        cell.type = "button";
        cell.addEventListener("click", () => editToken(token));
      }
      const box = document.createElement("i");
      box.className = "radius-box";
      box.style.borderRadius = token.value;
      const caption = document.createElement("span");
      caption.textContent = `${label} ${token.value}`;
      cell.append(box, caption);
      row.append(cell);
    }
    block.append(head, row);
    return block;
  };

  const buttonSpecimen = () => {
    const block = document.createElement("section");
    block.className = "button-specimen";
    const head = document.createElement("h2");
    head.textContent = t("ed.buttons");
    const row = document.createElement("div");
    row.className = "button-row";
    for (const [className, label] of [
      ["form", t("ed.place-an-order")],
      ["primary", t("ed.order")],
      ["quiet", t("goods.link.compare")],
    ] as const) {
      const sample = document.createElement("span");
      sample.className = className;
      sample.textContent = label;
      row.append(sample);
    }
    const off = document.createElement("button");
    off.type = "button";
    off.className = "quiet";
    off.disabled = true;
    off.textContent = t("ed.unavailable");
    row.append(off);
    block.append(head, row);
    return block;
  };

  const checkBlock = () => {
    const block = document.createElement("section");
    block.className = "checks";
    const head = document.createElement("h2");
    head.textContent = t("ed.checks-before-publishing");
    const list = document.createElement("ul");
    list.className = "check-list";
    for (const item of checks) {
      const row = document.createElement("li");
      const dot = document.createElement("i");
      dot.className = item.status === "pass" ? "dot" : "dot fail";
      const text = document.createElement("span");
      text.textContent = `${item.label}: ${typeof item.ratio === "number" ? `${formatDecimal(item.ratio, 2)} : 1` : item.detail}`;
      row.append(dot, text);
      list.append(row);
    }
    block.append(head, list);
    return block;
  };

  function editToken(token: Token) {
    drawer(t("ed.token-value"), (body, close) => {
      const field = document.createElement("input");
      field.value = token.value;
      const save = document.createElement("button");
      save.type = "button";
      save.className = "primary";
      save.textContent = t("ed.save-to-draft");
      const error = document.createElement("p");
      error.className = "note";
      error.hidden = true;
      save.addEventListener("click", () => {
        if (token.role === "text" || token.name === "--ua-ink" || token.name === "--ua-muted") {
          const checked = checkTextOnWhite(field.value);
          if (!checked.ok) {
            error.hidden = false;
            error.textContent = checked.detail;
            return;
          }
        }
        void run(api.designTokens("PUT", { name: token.name, value: field.value, role: token.role }, crypto.randomUUID()).then(() => {
          close();
          return load();
        }));
      });
      body.append(field, error, save);
      if (token.name.startsWith("--ua-custom-")) {
        const remove = document.createElement("button");
        remove.type = "button";
        remove.className = "quiet";
        remove.textContent = t("staff.remove");
        remove.addEventListener("click", () => {
          void run(api.designTokens("DELETE", { name: token.name }, crypto.randomUUID()).then(() => {
            close();
            return load();
          }));
        });
        body.append(remove);
      }
    });
  }

  function addColor() {
    drawer(t("ed.new-colour"), (body, close) => {
      const name = document.createElement("input");
      name.placeholder = "--ua-custom-name";
      const value = document.createElement("input");
      value.placeholder = "#141413";
      const role = document.createElement("select");
      for (const [id, label] of [
        ["surface", t("ed.background")],
        ["text", t("pages.field.body")],
      ] as const) {
        const option = document.createElement("option");
        option.value = id;
        option.textContent = label;
        role.append(option);
      }
      const error = document.createElement("p");
      error.className = "note";
      error.hidden = true;
      const save = document.createElement("button");
      save.type = "button";
      save.className = "primary";
      save.textContent = t("staff.add");
      save.addEventListener("click", () => {
        if (role.value === "text") {
          const checked = checkTextOnWhite(value.value);
          if (!checked.ok) {
            error.hidden = false;
            error.textContent = checked.detail;
            return;
          }
        }
        void run(
          api.designTokens("POST", { name: name.value.trim(), value: value.value.trim(), role: role.value }, crypto.randomUUID()).then(() => {
            close();
            return load();
          }),
        );
      });
      body.append(name, value, role, error, save);
    });
  }

  async function publish(id: string, acknowledge: boolean) {
    try {
      const result = await api.publishTemplate(id, acknowledge, crypto.randomUUID());
      if (result.published === false) {
        publishNotice = `${result.notice ?? ""} ${result.hint ?? ""}`.trim();
        paint();
        return;
      }
      overArmed = false;
      await load();
    } catch (error) {
      if (codeOf(error) === "reauth_required") {
        askStepUp(() => publish(id, acknowledge));
        return;
      }
      notice = detailOf(error);
      paint();
    }
  }

  async function run(work: Promise<unknown>) {
    try {
      await work;
      notice = "";
    } catch (error) {
      if (codeOf(error) === "reauth_required") {
        askStepUp(() => work);
        return;
      }
      notice = detailOf(error);
      paint();
    }
  }

  function askStepUp(retry: () => Promise<unknown>) {
    drawer(t("ed.confirm-sign-in"), (body, close) => {
      const field = document.createElement("input");
      field.inputMode = "numeric";
      field.autocomplete = "one-time-code";
      field.maxLength = 6;
      const save = document.createElement("button");
      save.type = "button";
      save.className = "primary";
      save.textContent = t("auth.confirm");
      const error = document.createElement("p");
      error.className = "note";
      error.hidden = true;
      save.addEventListener("click", () => {
        void api.staffStepUpTotp(field.value).then(() => {
          close();
          return retry();
        }).catch((reason: unknown) => {
          error.hidden = false;
          error.textContent = detailOf(reason);
        });
      });
      body.append(field, error, save);
    });
  }

  async function load() {
    const [list, draft, families, cards, categories] = await Promise.all([
      api.templates(),
      powers.design ? api.designDraft() : Promise.resolve(null),
      powers.design ? api.fonts() : Promise.resolve(null),
      api.editorCards().catch(() => null),
      api.editorTemplates().catch(() => null),
    ]);
    templates = list.templates;
    tokens = draft?.tokens ?? [];
    checks = draft?.checks ?? [];
    fonts = families?.fonts ?? [];
    loadUploadedFaces(fonts);
    measured = cards;
    categoryTemplates = categories?.templates ?? [];
    if (typeof list.budget.good_kb === "number") goodKb = list.budget.good_kb;
    if (typeof list.budget.heavy_kb === "number") heavyKb = list.budget.heavy_kb;
    if (cards) {
      goodKb = cards.budget.good_kb;
      heavyKb = cards.budget.heavy_kb;
    }
    if (opened) opened = templates.find((item) => item.id === opened?.id) ?? opened;
    notice = "";
    paint();
  }

  try {
    await load();
  } catch (error) {
    notice = detailOf(error);
    paint();
  }
}

const LIVE_PREVIEW: Record<string, string> = {
  card: "/api/site/assets/assets/catalog/03.svg",
  main: "/api/site/assets/assets/catalog/09.svg",
  accessory: "/api/site/assets/assets/catalog/35.svg",
};

const PALETTE = [
  "--ua-ink",
  "--ua-ink-body",
  "--ua-muted",
  "--ua-accent",
  "--ua-plate",
  "--ua-paper",
  "--ua-gallery",
  "--ua-white",
];

const COLOR_ROLE: Record<string, string> = {
  "--ua-ink": t("ed.buttons-forms-prices"),
  "--ua-ink-body": t("ed.page-text"),
  "--ua-muted": t("ed.descriptions-captions"),
  "--ua-accent": t("ed.buttons-counters-stars"),
  "--ua-plate": t("ed.plate-background"),
  "--ua-paper": t("ed.splash-background"),
  "--ua-gallery": t("ed.gallery-background"),
  "--ua-white": t("ed.page-background"),
};

const RADIUS: [string, string][] = [
  ["--ua-radius", "0"],
  ["--ua-radius-badge", t("ed.badge")],
  ["--ua-radius-gallery", t("ed.gallery-2")],
  ["--ua-radius-round", t("ed.circle")],
];

function colorRole(name: string): string {
  const known = COLOR_ROLE[name];
  if (known) return known;
  if (name.includes("ink") || name.includes("text") || name.includes("muted")) return t("pages.field.body");
  return t("ed.background");
}

function contrastOnWhite(value: string): string {
  const color = parseHex(value);
  if (!color) return "";
  const tenths = Math.round(contrastRatio(color, { r: 255, g: 255, b: 255 }) * 10);
  const ratio = `${formatDecimal(tenths / 10, 1)} : 1`;
  return isBrass(color) ? t("ed.not-for-text", { ratio }) : ratio;
}

function sampleLine(speed: Speed | null | undefined): string {
  if (!speed || speed.price_amount == null) return "";
  const price = formatMoney(speed.price_amount);
  return speed.standard ? `${price} · ${speed.standard}` : price;
}

function spaceStep(name: string): number {
  return Number(name.slice(name.lastIndexOf("-") + 1));
}

function itemMatches(item: TemplateCard, filter: string, query: string): boolean {
  const kindOk = filter === "all" || item.kind === filter;
  const text = query.trim().toLowerCase();
  return kindOk && (text.length === 0 || item.name.toLowerCase().includes(text));
}

function kindLabel(kind: string): string {
  if (kind === "product") return t("ed.product");
  if (kind === "category") return t("spec.category");
  if (kind === "article") return t("ed.article");
  return t("ed.page");
}

/** Draws a family in itself (R6 WF-A): uploaded ones load via loadUploadedFaces; the shell's own
 *  stacks are the fallback while a face loads. */
function familyFont(family: string): string {
  const name = cleanFamily(family);
  if (name === "IBM Plex Mono") return "var(--ua-font-mono)";
  if (name === "Unbounded") return "'Unbounded', var(--ua-font-counter)";
  if (!name || name === "Manrope") return "var(--ua-font-sans)";
  return `'${name}', var(--ua-font-sans)`;
}

function fontAlert(text: string): HTMLElement {
  const node = document.createElement("p");
  node.className = "note font-note";
  node.setAttribute("role", "alert");
  node.textContent = text;
  return node;
}

function stub(text: string): HTMLElement {
  const node = document.createElement("p");
  node.className = "empty";
  node.textContent = text;
  return node;
}

function alert(text: string): HTMLElement {
  const node = document.createElement("p");
  node.className = "note";
  node.setAttribute("role", "alert");
  node.textContent = text;
  return node;
}

function zoneName(zone: string): string {
  if (zone === "good") return t("speed.zone.good");
  if (zone === "heavy") return t("speed.zone.heavy");
  if (zone === "over") return t("speed.zone.bad");
  return zone;
}

function zoneDot(zone: string | undefined, over: boolean): string {
  if (zone === "good") return "dot ok";
  if (zone === "over") return "dot bad";
  if (zone === "heavy" || over) return "dot over";
  return "dot";
}

function speedLegend(report: Speed): HTMLElement {
  const legend = document.createElement("p");
  legend.className = "speed-legend";
  const parts: [string, number][] = [
    [t("ed.scripts"), report.scripts_kb],
    [t("ed.fonts"), report.fonts_kb],
    [t("ed.images"), report.images_kb],
    ["CSS", report.css_kb],
    [t("ed.document"), report.document_kb + report.data_kb],
  ];
  for (const [label, kb] of parts) {
    const bit = document.createElement("span");
    const num = document.createElement("b");
    num.textContent = String(kb);
    bit.append(document.createTextNode(`${label} `), num);
    legend.append(bit);
  }
  const where = document.createElement("span");
  where.textContent = t("ed.kb-390-1-6-mbit-s");
  legend.append(where);
  return legend;
}

function drawer(title: string, build: (body: HTMLElement, close: () => void) => void) {
  const scrim = document.createElement("button");
  scrim.type = "button";
  scrim.className = "scrim";
  scrim.setAttribute("aria-label", t("shell.close"));
  const panel = document.createElement("aside");
  panel.className = "drawer";
  const heading = document.createElement("h2");
  heading.textContent = title;
  const body = document.createElement("div");
  body.className = "drawer-body";
  const close = () => {
    scrim.remove();
    panel.remove();
  };
  scrim.addEventListener("click", close);
  build(body, close);
  panel.append(heading, body);
  document.body.append(scrim, panel);
}

function measureScroll(page: HTMLElement) {
  const dot = page.querySelector<HTMLElement>("[data-scroll=check]");
  if (!dot) return;
  const overflow = document.documentElement.scrollWidth > document.documentElement.clientWidth + 1;
  dot.className = overflow ? "dot fail" : "dot";
}

function codeOf(error: unknown): string {
  if (!(error instanceof ApiError) || !error.payload || typeof error.payload !== "object") return "";
  const code = "code" in error.payload ? error.payload.code : "";
  return typeof code === "string" ? code : "";
}

function detailOf(error: unknown): string {
  if (error instanceof ApiError && error.payload && typeof error.payload === "object" && "detail" in error.payload) {
    const detail = error.payload.detail;
    if (typeof detail === "string" && detail.trim()) return detail;
  }
  return t("ed.failed-try-again");
}
