import { locale } from "./i18n.ts";
import type { LayoutRule, Slots } from "./modules/layout/model.ts";
import type { LayoutBody } from "./modules/layout/inspector.ts";

export interface LayoutDraft {
  rev: number;
  rules: LayoutRule[];
  css: string;
  history: { undo: number; redo: number };
  css_sha256?: string;
  live?: { number: number; sha256: string } | null;
  dirty?: boolean;
  touched?: { level: "template" | "category" | "item"; key: string }[];
  slots_source?: string;
}
export interface LayoutHistoryRow { id: number; label: string; actor: string; at: number | string; undone: boolean; current: boolean; live: boolean; rules: number }
export interface LayoutRelease { number: number; sha256: string; css_bytes: number; restored_from: number | null; delivered: boolean; published_by: string; published_at: number | string; rules: number; live: boolean }
export interface LayoutPublished { number: number; sha256: string; delivered: boolean; draft: string; created?: boolean }
export interface EditorProps {
  model: "solid" | "outline" | "arrow";
  motion: "curtain" | "lift" | "line" | "none";
  curtain_color: string;
  curtain_dir: "right" | "left" | "down" | "up";
  duration_ms: number;
  hover_text: string;
  font: "Manrope" | "IBM Plex Mono" | "Unbounded";
  font_size: number;
  text_color: string;
  width_390: number | null;
  height_390: number | null;
  width_1440: number | null;
  height_1440: number | null;
  layout: "photo-left" | "price-top" | "wide-photo";
  pad: number;
  gap: number;
  surface: string;
  font_weight: number;
  font_size_390: number;
  font_size_1440: number;
  line_height: number;
  tracking: number;
  text_case: "none" | "upper" | "lower";
  font_resource: string | null;
  delay_ms: number;
  ease_x1: number;
  ease_y1: number;
  ease_x2: number;
  ease_y2: number;
  trigger: "hover" | "enter" | "press";
  repeat_loop: boolean;
  anim_resource: string | null;
  anim_body: string;
  radius: number;
  pad_x: number;
  pad_y: number;
  border_width: number;
  icon: "none" | "arrow";
  variant: "primary" | "secondary" | "text";
  bg_color: string;
  bg_image: string | null;
  bg_dim: number;
  bg_overlay: string;
  bg_x: number;
  bg_y: number;
  bg_scale: number;
  grad_from: string;
  grad_to: string;
  grad_at: number;
}

export interface EditorResource {
  id: string;
  kind: "font" | "animation" | "background";
  name: string;
  status: "ready" | "blocked";
  license: string;
  bytes: number;
  meta: {
    has_cyrillic?: boolean;
    has_ruble?: boolean;
    weights?: number[];
    axes?: { tag: string; min: number; default: number; max: number }[];
    css?: string;
    family?: string;
    subset?: string;
    variants?: string[];
  };
}

export interface EditorCard {
  id: string;
  short: string;
  sku: string;
  name: string;
  price_amount: number;
  material: string;
  description: string;
  key_spec: string;
  second_spec: string;
  category: string;
  template: string;
  section_places?: number;
  category_places?: number;
  preview: string;
  first_kb: number;
  repeat_kb: number;
  parts?: { scripts_kb: number; fonts_kb: number; images_kb: number; css_kb: number; document_kb: number };
}

export interface EditorCards {
  places: Record<string, number>;
  cards: EditorCard[];
  budget: { page_kb: number; font_kb: number; css_kb: number; lcp_ms: number; good_kb: number; heavy_kb: number };
  fonts: { family: string; extra_bytes: number }[];
}

export interface EditorWeigh {
  css: string;
  css_bytes: number;
  font_extra_bytes: number;
  /** Compiled product layout draft, counted in the zones (stage 2 leftover). */
  layout_css_bytes?: number;
  good_kb: number;
  heavy_kb: number;
  zones: { id: string; with_extra_first_kb: number; with_extra_repeat_kb: number; zone_first: string; zone_repeat: string }[];
  number?: number;
}

export interface Session {
  actor: string;
  role: "owner" | "admin" | "manager" | "editor" | "viewer";
  capabilities: string[];
  csrf_token: string;
  label: string;
  auth?: "demo" | "staff";
  staff_id?: string | null;
  adapter_id?: string | null;
}

export interface StaffChallenge {
  status: "second_factor" | "enroll";
  methods: string[];
  csrf_token: string;
}

export interface StaffFactors {
  login: string;
  role: "owner" | "admin" | "manager" | "editor" | "viewer";
  totp: boolean;
  passkeys: { id: string; label: string }[];
  recovery_remaining: number;
  step_up: boolean;
}

/** `document/v3` (the Journal): every block has a stable id, which is its layout node. */
export interface JournalBlock { id: string; type: string; media_id?: string; title?: string; text?: string; children?: JournalBlock[]; figures?: JournalBlock[]; items?: { media_id?: string; title?: string }[]; [key: string]: unknown }
export interface JournalDocument { schema: "document/v3"; preset?: string; rubric?: string; blocks: JournalBlock[] }

export interface PageDoc {
  id: string;
  title: string;
  slug: string;
  body: string;
  status: string;
  revision: number;
  summary?: string;
  document?: { schema: string; preset?: string; rubric?: string; blocks: { type: string; text?: string; marks?: string[]; level?: number; media_id?: string; preset?: string; layout?: string; width_pct?: number; provider?: string; id?: string; [key: string]: unknown }[] };
}

export interface CatalogField {
  field: string;
  label?: string;
  labels?: Record<string, string>;
  /** Deprecated alias of `labels.ru` (protocol 1.6). */
  label_ru?: string;
  tech: boolean;
  price: boolean;
  numeric_for_drawing: boolean;
}

export interface CatalogListItem {
  sku: string;
  name: string;
  gas: string;
  condition: string;
  price: number;
  revision: number;
  poster_stale: boolean;
  drift: boolean;
  has_draft?: boolean;
  photo?: string | null;
  gaps?: string[];
}

export interface CatalogSpec {
  field: string;
  label?: string;
  labels?: Record<string, string>;
  /** Deprecated alias of `labels.ru` (protocol 1.6). */
  label_ru?: string;
  value: string;
  tech: boolean;
  locked: boolean;
  numeric_for_drawing?: boolean;
  price: boolean;
  group: string;
  source: string;
}

export interface CatalogItem {
  sku: string;
  name: string;
  revision: number;
  specs: CatalogSpec[];
  item?: { photos?: string[] } & Record<string, unknown>;
  draft: CatalogDraft | null;
}

export interface CatalogDraft {
  id: string;
  sku: string;
  base_revision: number;
  fields: Record<string, { value: unknown; source?: string; unlock_reason?: string }>;
}

export interface CatalogPreview {
  sku: string;
  name: string;
  rows: { field: string; label?: string; labels?: Record<string, string>; label_ru?: string; before: string; after: string; source?: string }[];
  pages: string[];
}

export interface CatalogPublication {
  id: string;
  publication_id?: string;
  status: string;
  diff?: unknown;
  error?: string | null;
}

export interface CatalogChange {
  publication_id?: string;
  sku?: string;
  name: string;
  label?: string;
  labels?: Record<string, string>;
  /** Deprecated alias of `labels.ru` (protocol 1.6). */
  label_ru?: string;
  before: string;
  after: string;
  source: string;
  at: number;
}

import type { DeskItem, DeskMessage, DeskOrder, DeskEvent } from "./modules/orders-desk.ts";

export class ApiError extends Error {
  constructor(readonly status: number, readonly payload: unknown) {
    super(`HTTP ${status}`);
  }
}

/** The field label for the active locale: `labels[locale]`, then `label`, then the old `label_ru`. */
export function fieldLabel(item: { field?: string; label?: string; labels?: Record<string, string>; label_ru?: string }): string {
  return item.labels?.[locale()] ?? item.label ?? item.label_ru ?? item.field ?? "";
}

export class Api {
  csrf = "";
  constructor(private readonly base: string) {}

  async session(): Promise<Session | null> {
    const response = await fetch(`${this.base}/api/session?probe=1`);
    if (response.status === 401 || response.status === 204) return null;
    if (!response.ok) throw new ApiError(response.status, await response.json());
    const session = (await response.json()) as Session;
    this.csrf = session.csrf_token;
    return session;
  }

  async store(): Promise<{ name: string; currency: string; accent?: string } | null> {
    try {
      const response = await fetch(`${this.base}/api/store`);
      if (!response.ok) return null;
      return (await response.json()) as { name: string; currency: string; accent?: string };
    } catch {
      return null;
    }
  }

  async authMode(): Promise<"demo" | "staff" | "unavailable"> {
    const info = await this.authConfig();
    if (info.mode === "staff" || info.mode === "unavailable") return info.mode;
    return "demo";
  }

  async authConfig(): Promise<{ mode: string; providers: string[]; password: boolean }> {
    try {
      const response = await fetch(`${this.base}/api/auth/mode`);
      if (!response.ok) return { mode: "demo", providers: [], password: false };
      const body = (await response.json()) as { mode?: string; providers?: string[]; password?: boolean };
      return {
        mode: body.mode ?? "demo",
        providers: Array.isArray(body.providers) ? body.providers : [],
        password: body.password === true,
      };
    } catch {
      return { mode: "demo", providers: [], password: false };
    }
  }

  async staffPending(): Promise<StaffChallenge | null> {
    const response = await fetch(`${this.base}/api/auth/pending`);
    if (!response.ok) return null;
    const body = (await response.json()) as StaffChallenge;
    if (body.csrf_token) this.csrf = body.csrf_token;
    return body;
  }

  catalogFields(): Promise<{ fields: CatalogField[] }> {
    return this.send("GET", "/api/catalog/fields");
  }

  catalogItems(): Promise<{ items: CatalogListItem[] }> {
    return this.send("GET", "/api/catalog/items");
  }

  orders(): Promise<{ orders: DeskOrder[] }> {
    return this.send("GET", "/api/orders");
  }

  orderMessages(id: string): Promise<{ messages: DeskMessage[] }> {
    return this.send("GET", `/api/orders/${encodeURIComponent(id)}/messages`);
  }

  orderJournal(id: string): Promise<{ events: DeskEvent[] }> {
    return this.send("GET", `/api/orders/${encodeURIComponent(id)}/journal`);
  }

  orderPhase(id: string, toPhase: string, version: number): Promise<{ version: number; phase: string }> {
    return this.send("POST", `/api/orders/${encodeURIComponent(id)}/phase`, {
      command_id: crypto.randomUUID(),
      expected_version: version,
      to_phase: toPhase,
    });
  }

  cancelOrder(id: string, version: number): Promise<{ version: number; phase: string }> {
    return this.send("POST", `/api/orders/${encodeURIComponent(id)}/cancel`, {
      command_id: crypto.randomUUID(),
      expected_version: version,
    });
  }

  assignOrder(
    id: string,
    version: number,
    assigneeId: string | null,
  ): Promise<{ order_id: string; assignee_id: string | null }> {
    return this.send("POST", `/api/orders/${encodeURIComponent(id)}/assignee`, {
      command_id: crypto.randomUUID(),
      expected_version: version,
      assignee_id: assigneeId,
    });
  }

  orderItems(id: string, version: number, items: DeskItem[]): Promise<DeskOrder> {
    return this.send("POST", `/api/orders/${encodeURIComponent(id)}/items`, {
      command_id: crypto.randomUUID(),
      expected_version: version,
      items: items.map((item) => ({ sku: item.sku, qty: item.qty })),
    });
  }

  orderMessage(id: string, body: string): Promise<DeskMessage> {
    return this.send("POST", `/api/orders/${encodeURIComponent(id)}/messages`, {
      command_id: crypto.randomUUID(),
      body,
    });
  }

  intakeOrder(body: unknown): Promise<DeskOrder> {
    return this.send("POST", "/api/orders/intake", body);
  }

  catalogItem(sku: string): Promise<CatalogItem> {
    return this.send("GET", `/api/catalog/items/${encodeURIComponent(sku)}`);
  }

  saveCatalogDraft(sku: string, body: unknown): Promise<CatalogDraft> {
    return this.send("PUT", `/api/catalog/items/${encodeURIComponent(sku)}/draft`, body);
  }

  catalogPreview(id: string): Promise<CatalogPreview> {
    return this.send("GET", `/api/catalog/drafts/${encodeURIComponent(id)}/preview`);
  }

  publishCatalog(draftIds: string[]): Promise<{ publication_id: string; status: string }> {
    return this.send("POST", "/api/catalog/publications", { draft_ids: draftIds });
  }

  catalogPublication(id: string): Promise<CatalogPublication> {
    return this.send("GET", `/api/catalog/publications/${encodeURIComponent(id)}`);
  }

  rollbackCatalog(id: string): Promise<{ publication_id: string; status: string }> {
    return this.send("POST", `/api/catalog/publications/${encodeURIComponent(id)}/rollback`, {});
  }

  catalogChanges(sku = ""): Promise<{ changes: CatalogChange[] }> {
    const query = sku ? `?sku=${encodeURIComponent(sku)}` : "";
    return this.send("GET", `/api/catalog/changes${query}`);
  }

  async catalogChangesMarkdown(sku = ""): Promise<string> {
    const query = new URLSearchParams({ format: "md" });
    if (sku) query.set("sku", sku);
    const response = await fetch(`${this.base}/api/catalog/changes?${query.toString()}`, {
      headers: { "x-csrf-token": this.csrf },
    });
    const text = await response.text();
    if (!response.ok) throw new ApiError(response.status, text);
    return text;
  }

  async staffLogin(login: string, password: string): Promise<StaffChallenge> {
    const body = await this.send<StaffChallenge>("POST", "/api/auth/login", { login, password });
    this.csrf = body.csrf_token;
    return body;
  }

  staffTotp(code: string): Promise<void> {
    return this.send("POST", "/api/auth/totp", { code });
  }

  staffRecovery(code: string): Promise<void> {
    return this.send("POST", "/api/auth/recovery", { code });
  }

  staffPasskeyOptions(): Promise<unknown> {
    return this.send("POST", "/api/auth/passkey/options", {});
  }

  staffPasskey(credential: unknown): Promise<void> {
    return this.send("POST", "/api/auth/passkey", credential);
  }

  staffFactors(): Promise<StaffFactors> {
    return this.send("GET", "/api/auth/factors");
  }

  staffEnrollTotpStart(): Promise<{ otpauth_uri: string; qr_svg: string }> {
    return this.send("POST", "/api/auth/totp/enroll/start", {});
  }

  staffEnrollTotpFinish(code: string): Promise<{ recovery_codes: string[] }> {
    return this.send("POST", "/api/auth/totp/enroll/finish", { code });
  }

  staffPasskeyRegisterOptions(): Promise<unknown> {
    return this.send("POST", "/api/auth/passkey/register/options", {});
  }

  staffPasskeyRegister(label: string, credential: unknown): Promise<{ recovery_codes: string[] }> {
    return this.send("POST", "/api/auth/passkey/register", { label, credential });
  }

  staffRevokeTotp(): Promise<void> {
    return this.send("POST", "/api/auth/totp/revoke", {});
  }

  staffRevokePasskey(id: string): Promise<void> {
    return this.send("POST", `/api/auth/passkeys/${id}/revoke`, {});
  }

  staffRegenerate(): Promise<{ recovery_codes: string[] }> {
    return this.send("POST", "/api/auth/recovery/regenerate", {});
  }

  staffList(): Promise<{ staff: { id: string; login: string; role: string; factor_count: number }[] }> {
    return this.send("GET", "/api/auth/staff");
  }

  staffCreate(body: { login: string; role: string; password: string }): Promise<{ id: string }> {
    return this.send("POST", "/api/auth/staff", body);
  }

  staffRemove(id: string): Promise<void> {
    return this.send("POST", `/api/auth/staff/${id}/remove`, {});
  }

  staffRole(id: string, role: string): Promise<void> {
    return this.send("POST", `/api/auth/staff/${id}/role`, { role });
  }

  staffStepUpTotp(code: string): Promise<void> {
    return this.send("POST", "/api/auth/step-up/totp", { code });
  }

  staffStepUpPasskeyOptions(): Promise<unknown> {
    return this.send("POST", "/api/auth/step-up/passkey/options", {});
  }

  staffStepUpPasskey(credential: unknown): Promise<void> {
    return this.send("POST", "/api/auth/step-up/passkey", credential);
  }

  logout(): Promise<void> {
    return this.send("POST", "/api/session");
  }

  async start(actor: string): Promise<string> {
    const response = await fetch(`${this.base}/api/dev/login/start`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ actor }),
    });
    if (!response.ok) throw new ApiError(response.status, await response.json());
    const body = (await response.json().catch(() => ({}))) as { code?: unknown };
    return typeof body.code === "string" ? body.code : "";
  }

  async finish(actor: string, code: string): Promise<void> {
    const response = await fetch(`${this.base}/api/dev/login`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ actor, code }),
    });
    if (!response.ok) throw new ApiError(response.status, await response.json());
  }

  async manifest(): Promise<{ manifest: { modules: { id: string; title: string; capability: string }[]; protocol_version: string; capabilities: string[] }; compatible: boolean; capabilities: string[] }> {
    return this.send("GET", "/api/manifest");
  }

  async pages(): Promise<{ pages: PageDoc[] }> {
    return this.send("GET", "/api/pages");
  }

  async page(id: string): Promise<PageDoc> {
    return this.send("GET", `/api/pages/${id}`);
  }

  async create(body: unknown, idem: string): Promise<PageDoc> {
    return this.send("POST", "/api/pages", body, idem);
  }

  async update(id: string, body: unknown, idem: string): Promise<PageDoc> {
    return this.send("PATCH", `/api/pages/${id}`, body, idem);
  }

  async validate(body: unknown): Promise<{ valid: boolean }> {
    return this.send("POST", "/api/pages/validate", body, crypto.randomUUID());
  }

  async validateDocument(body: unknown, idem: string): Promise<{ valid: boolean; rendered_html?: string }> {
    return this.send("POST", "/api/pages/validate", body, idem);
  }

  async publish(id: string, revision: number, idem: string): Promise<PageDoc> {
    return this.send("POST", `/api/pages/${id}/publish`, { expected_revision: revision }, idem);
  }

  async media(): Promise<{ media: { id: string; mime: string; width: number; height: number; byte_length: number; status: string }[] }> {
    return this.send("GET", "/api/media");
  }

  async deriveMedia(id: string, body: { preset: string; crop?: { x: number; y: number; w: number; h: number } }, idem: string): Promise<{ id: string; preset: string; width: number; height: number }> {
    return this.send("POST", `/api/media/${id}/derivatives`, body, idem);
  }

  /** Full-frame content derivative plus brightness grid; an existing derivative is a success (journal). */
  async measureMedia(id: string, idem: string): Promise<{ id: string; preset: string; width: number; height: number; existing?: boolean }> {
    return this.send("POST", `/api/media/${id}/derivatives`, { preset: "content" }, idem, { "x-ua-measure": "1" });
  }

  async moderationItems(): Promise<{ items: { id: string; author: string; body: string; status: string; revision: number; reason_code: string | null; note: string | null }[] }> {
    return this.send("GET", "/api/moderation/items");
  }

  async decideModeration(id: string, body: { expected_revision: number; action: string; reason_code: string; note?: string }, idem: string): Promise<{ id: string; status: string; revision: number }> {
    return this.send("POST", `/api/moderation/items/${id}/decide`, body, idem);
  }

  async submitModeration(body: unknown, idem: string): Promise<{ id: string; status: string }> {
    return this.send("POST", "/api/moderation/items", body, idem);
  }

  async archiveMedia(id: string, idem: string): Promise<{ id: string; status: string }> {
    return this.send("POST", `/api/media/${id}/archive`, {}, idem);
  }

  designDraft(): Promise<{
    version: { id: string; number: number; status: string };
    tokens: { name: string; group: string; value: string; role?: string }[];
    checks: { id: string; label: string; status: string; detail: string; ratio?: number | null }[];
  }> {
    return this.send("GET", "/api/design/draft");
  }

  designTokens(method: "PUT" | "POST" | "DELETE", body: { name: string; value?: string; role?: string }, idem: string): Promise<unknown> {
    return this.send(method, "/api/design/draft/tokens", body, idem);
  }

  publishDesign(idem: string): Promise<{ published: boolean }> {
    return this.send("POST", "/api/design/publications", {}, idem);
  }

  fonts(): Promise<{
    fonts: { id: string; family: string; source: string; license: string | null; declared_license?: string | null; files: { id: string; weight: number; style: string; bytes: number; kb: number; original_format: string; file?: string | null }[] }[];
  }> {
    return this.send("GET", "/api/fonts");
  }

  /** Removes an uploaded font; 409 while the draft or the live design uses it (R6 n-6). */
  deleteFont(id: string, idem: string): Promise<unknown> {
    return this.send("DELETE", `/api/fonts/${encodeURIComponent(id)}`, {}, idem);
  }

  async uploadFont(bytes: Uint8Array, idem: string): Promise<{ fonts: { family: string }[]; upload?: { family: string; duplicate: boolean } }> {
    const body = new ArrayBuffer(bytes.byteLength);
    new Uint8Array(body).set(bytes);
    const response = await fetch(`${this.base}/api/fonts`, {
      method: "POST",
      headers: {
        "content-type": "application/octet-stream",
        "x-csrf-token": this.csrf,
        "idempotency-key": idem,
      },
      body,
    });
    const payload: unknown = await response.json();
    if (!response.ok) throw new ApiError(response.status, payload);
    return payload as { fonts: { family: string }[]; upload?: { family: string; duplicate: boolean } };
  }

  templates(): Promise<{
    templates: {
      id: string;
      kind: string;
      name: string;
      origin: string;
      applied: string;
      inherits: string | null;
      live: string | null;
      draft_label: string | null;
      speed: { scripts_kb: number; fonts_kb: number; images_kb: number; css_kb: number; document_kb: number; data_kb: number; total_kb: number; estimate_tenths: number; budget_kb: number; over_kb: number; hint: string; name?: string; zone?: string; price_amount?: number; standard?: string } | null;
    }[];
    budget: { page_kb: number; font_kb: number; css_kb: number; lcp_ms: number; good_kb?: number; heavy_kb?: number };
  }> {
    return this.send("GET", "/api/templates");
  }

  publishTemplate(id: string, acknowledge: boolean, idem: string): Promise<{ published: boolean; can_publish?: boolean; over_kb?: number; notice?: string; hint?: string; published_over_budget?: boolean }> {
    return this.send("POST", `/api/templates/${id}/publications`, { acknowledge_over_budget: acknowledge }, idem);
  }

  copyTemplate(id: string, idem: string): Promise<{ id: string; name: string }> {
    return this.send("POST", `/api/templates/${id}/copies`, {}, idem);
  }

  speedBudget(): Promise<{ page_kb: number; font_kb: number; css_kb: number; lcp_ms: number; good_kb?: number; heavy_kb?: number }> {
    return this.send("GET", "/api/speed/budget");
  }

  editorCards(): Promise<EditorCards> {
    return this.send("GET", "/api/editor/cards");
  }

  editorDrafts(): Promise<{ drafts: { element: string; scope: string; scope_key: string; props: EditorProps }[]; publication: { number: number; css: string; css_bytes: number; status: string } | null; palette?: { id: string; name: string; value: string }[]; pending?: number }> {
    return this.send("GET", "/api/editor/drafts");
  }

  editorSave(body: unknown): Promise<EditorWeigh> {
    return this.send("PUT", "/api/editor/drafts", body);
  }

  editorLayout(): Promise<LayoutDraft> {
    return this.send("GET", "/api/editor/layout");
  }

  editorLayoutSlots(): Promise<{ page: string; slots: Slots }> {
    return this.send("GET", "/api/editor/layout/slots");
  }

  editorLayoutOps(body: LayoutBody): Promise<LayoutDraft> {
    return this.send("POST", "/api/editor/layout/ops", body);
  }

  editorLayoutStep(direction: "undo" | "redo", rev: number): Promise<LayoutDraft> {
    return this.send("POST", `/api/editor/layout/${direction}`, { rev });
  }

  editorLayoutHistory(): Promise<{ items: LayoutHistoryRow[]; live: { number: number; op_id: number | null } | null }> {
    return this.send("GET", "/api/editor/layout/history");
  }

  editorLayoutGoto(rev: number, id: number): Promise<LayoutDraft> {
    return this.send("POST", "/api/editor/layout/history/goto", { rev, id });
  }

  editorLayoutGuard(body: { rev: number; css_sha256: string; sample: string; width: 390 | 1440; findings: { code: string; level: string; node: string; detail: string }[] }): Promise<unknown> {
    return this.send("POST", "/api/editor/layout/guard", body);
  }

  editorLayoutReleases(): Promise<{ items: LayoutRelease[] }> {
    return this.send("GET", "/api/editor/layout/releases");
  }

  editorLayoutPublish(rev: number, confirmWeight: boolean): Promise<LayoutPublished> {
    return this.send("POST", "/api/editor/layout/releases", { rev, confirm_weight: confirmWeight });
  }

  // Journal layout: the same rule, history, guard and release pipeline, draft "journal".
  journalLayout(): Promise<LayoutDraft> {
    return this.send("GET", "/api/editor/layout?draft=journal");
  }

  journalSlots(): Promise<{ page: string; slots: Slots }> {
    return this.send("GET", "/api/editor/layout/slots?draft=journal");
  }

  journalOps(body: LayoutBody): Promise<LayoutDraft> {
    return this.send("POST", "/api/editor/layout/ops", { ...body, draft: "journal" });
  }

  journalStep(direction: "undo" | "redo", rev: number): Promise<LayoutDraft> {
    return this.send("POST", `/api/editor/layout/${direction}`, { rev, draft: "journal" });
  }

  journalHistory(): Promise<{ items: LayoutHistoryRow[]; live: { number: number; op_id: number | null } | null }> {
    return this.send("GET", "/api/editor/layout/history?draft=journal");
  }

  journalGoto(rev: number, id: number): Promise<LayoutDraft> {
    return this.send("POST", "/api/editor/layout/history/goto", { rev, id, draft: "journal" });
  }

  journalGuard(body: { rev: number; css_sha256: string; sample: string; width: 390 | 1440; findings: { code: string; level: string; node: string; detail: string }[] }): Promise<unknown> {
    return this.send("POST", "/api/editor/layout/guard", { ...body, draft: "journal" });
  }

  journalReleases(): Promise<{ items: LayoutRelease[] }> {
    return this.send("GET", "/api/editor/layout/releases?draft=journal");
  }

  journalPublish(rev: number, confirmWeight: boolean): Promise<LayoutPublished> {
    return this.send("POST", "/api/editor/layout/releases", { rev, confirm_weight: confirmWeight, draft: "journal" });
  }

  journalPresets(): Promise<{ presets: { id: string; label: string; pictures: number }[] }> {
    return this.send("GET", "/api/journal/presets");
  }

  journalSkeleton(preset: string, title: string, rubric: string, media: string[]): Promise<{ document: JournalDocument }> {
    const query = new URLSearchParams({ preset, title, rubric, media: media.join(",") });
    return this.send("GET", `/api/journal/skeleton?${query.toString()}`);
  }

  journalUpgrade(document: unknown, preset: string): Promise<{ document: JournalDocument; rules: { node: string; prop: "place"; value: "text" | "inset" | "wide" | "full" }[] }> {
    return this.send("POST", "/api/journal/upgrade", { document, preset });
  }

  editorLayoutRestore(number: number, rev: number): Promise<LayoutPublished> {
    return this.send("POST", `/api/editor/layout/releases/${number}/restore`, { rev });
  }

  editorWeigh(body: unknown): Promise<EditorWeigh> {
    return this.send("POST", "/api/editor/weigh", body);
  }

  editorPublish(): Promise<EditorWeigh & { number: number }> {
    return this.send("POST", "/api/editor/publications");
  }

  editorRollback(): Promise<{ rolled_back: number }> {
    return this.send("POST", "/api/editor/publications/rollback");
  }

  editorTemplates(): Promise<{ templates: { id: string; name: string; places: number; kind: string; note: string; cards: { sku: string; name: string; price_amount: number }[] }[] }> {
    return this.send("GET", "/api/editor/templates");
  }

  editorMetrika(): Promise<{ connected: boolean }> {
    return this.send("GET", "/api/editor/metrika");
  }

  editorResources(): Promise<{ resources: EditorResource[] }> {
    return this.send("GET", "/api/editor/resources");
  }

  async editorUpload(kind: "font" | "background", bytes: Uint8Array, name: string, license: string, idem: string): Promise<EditorResource> {
    const body = new ArrayBuffer(bytes.byteLength);
    new Uint8Array(body).set(bytes);
    const query = `kind=${encodeURIComponent(kind)}&name=${encodeURIComponent(name)}&license=${encodeURIComponent(license)}`;
    const response = await fetch(`${this.base}/api/editor/resources/file?${query}`, {
      method: "POST",
      headers: { "x-csrf-token": this.csrf, "idempotency-key": idem },
      body,
    });
    const payload: unknown = await response.json();
    if (!response.ok) throw new ApiError(response.status, payload);
    return payload as EditorResource;
  }

  editorMotion(body: { name: string; license?: string; css?: string; stops?: { at: number; opacity: number; x?: number; y?: number }[] }, idem: string): Promise<EditorResource> {
    return this.send("POST", "/api/editor/resources/motion", body, idem);
  }

  editorPalette(name: string, value: string): Promise<{ id: string; name: string; value: string }> {
    return this.send("POST", "/api/editor/palette", { name, value });
  }

  editorLighthouse(sku: string): Promise<{ connected: boolean; lcp_ms?: number; performance?: number | null }> {
    return this.send("POST", "/api/editor/lighthouse", { sku });
  }

  saveBudget(body: { page_kb: number; font_kb: number; css_kb: number; lcp_ms: number }, idem: string): Promise<{ page_kb: number }> {
    return this.send("PUT", "/api/speed/budget", body, idem);
  }

  async uploadMedia(bytes: Uint8Array, mime: string, idem: string): Promise<{ id: string }> {
    const body = new ArrayBuffer(bytes.byteLength);
    new Uint8Array(body).set(bytes);
    const response = await fetch(`${this.base}/api/media`, {
      method: "POST",
      headers: {
        "content-type": mime,
        "x-csrf-token": this.csrf,
        "idempotency-key": idem,
        "x-ua-document": "v2",
      },
      body,
    });
    const payload: unknown = await response.json();
    if (!response.ok) throw new ApiError(response.status, payload);
    return payload as { id: string };
  }

  private async send<T>(method: string, path: string, body?: unknown, idem?: string, extra: Record<string, string> = {}): Promise<T> {
    const headers: Record<string, string> = { "x-ua-document": "v2", ...extra };
    if (body !== undefined) headers["content-type"] = "application/json";
    if (method !== "GET") headers["x-csrf-token"] = this.csrf;
    if (idem) headers["idempotency-key"] = idem;
    const response = await fetch(`${this.base}${path}`, {
      method,
      headers,
      body: body === undefined ? null : JSON.stringify(body),
    });
    if (response.status === 204) {
      if (!response.ok) throw new ApiError(response.status, {});
      return undefined as T;
    }
    const payload: unknown = await response.json();
    if (!response.ok) throw new ApiError(response.status, payload);
    return payload as T;
  }
}
