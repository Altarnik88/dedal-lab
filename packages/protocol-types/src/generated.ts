// @generated from protocol/schema/page-write-*.json. Do not edit.

export interface PageWriteV10 {
  title: string;
  slug: string;
  body: string;
}

export interface PageWriteV11 {
  title: string;
  slug: string;
  body: string;
  summary?: string;
}

export interface CatalogField {
  field: string;
  label: string;
  labels?: Record<string, string>;
  label_ru?: string;
  kind: string;
  value_type: string;
  unit?: string;
  tech: boolean;
  poster_bound: boolean;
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
}

export interface CatalogFieldEdit {
  value: unknown;
  source?: string;
  unlock_reason?: string;
}

export interface CatalogDraftWrite {
  base_revision: number;
  fields: Record<string, CatalogFieldEdit>;
  step_up_at?: number;
}

export interface CatalogPublicationWrite {
  draft_ids: string[];
  step_up_at?: number;
}

export interface CatalogPreviewRow {
  field: string;
  label: string;
  labels?: Record<string, string>;
  label_ru?: string;
  before: string;
  after: string;
  source?: string;
}

export interface CatalogPreview {
  sku: string;
  name: string;
  rows: CatalogPreviewRow[];
  pages: string[];
}

export interface DesignVersion {
  id: string;
  number: number;
  status: string;
  parent_id?: string;
  published_at?: string;
  published_by?: string;
}

export interface DesignToken {
  name: string;
  group: string;
  value: string;
  note?: string;
  role?: string;
}

export interface FontFamily {
  id: string;
  family: string;
  source: string;
  license?: string;
}

export interface FontFile {
  id: string;
  font_id: string;
  weight: number;
  style: string;
  unicode_range: string;
  media_id?: string;
  bytes: number;
  bytes_before?: number;
  sha256: string;
  original_format: string;
}

export interface Template {
  id: string;
  kind: string;
  name: string;
  origin: string;
  parent_id?: string;
  applied?: string;
  inherits?: string;
  live?: string;
  draft_label?: string;
}

export interface TemplateVersion {
  id: string;
  template_id: string;
  number: number;
  status: string;
  layout?: Record<string, unknown>;
  schema?: Record<string, unknown>;
  speed?: Record<string, unknown>;
  published_over_budget?: boolean;
}

export interface SpeedReport {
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
  hint?: string;
  zone?: unknown;
  price_amount?: number;
  standard?: string;
  name?: string;
}

export interface SpeedBudget {
  scope: string;
  page_kb: number;
  font_kb: number;
  css_kb: number;
  lcp_ms: number;
  good_kb?: number;
  heavy_kb?: number;
  template_id?: string;
}

