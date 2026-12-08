import { t } from "../i18n.ts";
// Product photos as the storefront serves them: the 360 px WebP sibling of a card poster first,
// the original file if that sibling is missing, and an explicit "no photo" when both fail.

const missing = new Set<string>();
const listeners = new Set<() => void>();

/** Storefront card posters have `.w360.webp` siblings (see tbSrcset in the live app.js); raw photos do not. */
export function lightPhoto(url: string): string {
  const [path = "", query = ""] = url.split(/(?=\?)/);
  if (!/\/assets\/cards\//.test(path) || !/\.(png|jpe?g)$/i.test(path)) return url;
  return `${path.replace(/\.(png|jpe?g)$/i, ".w360.webp")}${query}`;
}

/** SKUs whose photo URL exists in the catalog but did not load in this browser. */
export function brokenPhotos(): ReadonlySet<string> {
  return missing;
}

export function onBrokenPhoto(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Fills `shot` with the photo, keeps its box while loading, and turns into "no photo" on failure. */
export function mountPhoto(shot: HTMLElement, sku: string, url: string, missClass: string): void {
  const img = document.createElement("img");
  img.alt = "";
  img.decoding = "async";
  shot.classList.add("is-loading");
  const light = lightPhoto(url);
  let fellBack = light === url;
  img.addEventListener("load", () => shot.classList.remove("is-loading"));
  img.addEventListener("error", () => {
    if (!fellBack) {
      fellBack = true;
      img.src = url;
      return;
    }
    img.remove();
    shot.classList.remove("is-loading");
    shot.classList.add("is-missing");
    const note = document.createElement("span");
    note.className = missClass;
    note.textContent = t("goods.gap.photo");
    shot.prepend(note);
    if (!missing.has(sku)) {
      missing.add(sku);
      for (const listener of listeners) listener();
    }
  });
  img.src = light;
  shot.prepend(img);
}
