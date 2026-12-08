// Storefront assets of the connected site. Absolute URLs and root paths are used
// as they are. A site-relative path (for example `assets/catalog/01.svg`) goes
// through the admin's same-origin proxy, which reads it from the site origin
// configured on the server (UA_SITE_ORIGIN). See docs/adapters.md.
export function siteAsset(path: string | null | undefined): string {
  const value = (path ?? "").trim();
  if (!value) return "";
  if (/^https?:\/\//.test(value) || value.startsWith("/")) return value;
  return `/api/site/assets/${value}`;
}

const TONES = 8;

// Stable colour tone for a catalog category, independent of the category name's
// language or domain. Returns `tone-1` … `tone-8`.
export function categoryTone(name: string): string {
  const key = name.trim().toLowerCase();
  if (!key) return "tone-0";
  let hash = 0;
  for (const char of key) hash = (hash * 31 + (char.codePointAt(0) ?? 0)) >>> 0;
  return `tone-${(hash % TONES) + 1}`;
}
