import { t } from "../i18n.ts";
import { Api, ApiError } from "../api.ts";
import { commitMutation, createKeyStore } from "../mutation-key.ts";

const keys = createKeyStore();
const SENTINEL = "UA_MEDIA_CHUNK_SENTINEL";

export async function mount(root: HTMLElement, api: Api, role: string, capabilities: readonly string[]): Promise<void> {
  root.replaceChildren();
  const heading = document.createElement("h1");
  heading.textContent = t("media.title");
  const status = document.createElement("p");
  const list = document.createElement("ul");
  list.className = "media-list";
  const file = document.createElement("input");
  file.type = "file";
  file.accept = "image/jpeg,image/png,image/webp";
  file.className = "file-offscreen";
  // Opened by "Choose photo"; named the same so a screen reader or voice user finds it (R8 axe label).
  file.setAttribute("aria-label", t("media.pick"));
  file.tabIndex = -1;
  const pick = document.createElement("button");
  pick.type = "button";
  pick.className = "quiet";
  pick.textContent = t("media.pick");
  const chosen = document.createElement("span");
  chosen.className = "empty";
  chosen.textContent = t("media.noFile");
  file.addEventListener("change", () => {
    chosen.textContent = file.files?.[0]?.name || t("media.noFile");
  });
  pick.addEventListener("click", () => file.click());
  const upload = document.createElement("button");
  upload.type = "button";
  upload.className = "primary";
  upload.textContent = t("media.upload");
  root.append(heading, status, list);
  if (role === "owner" || role === "admin" || capabilities.includes("media.upload")) root.append(pick, file, chosen, upload);
  const preset = document.createElement("select");
  preset.setAttribute("aria-label", t("media.cropKind"));
  for (const name of ["thumb", "content", "full"]) {
    const option = document.createElement("option");
    option.value = name;
    option.textContent = name === "thumb" ? t("media.preset.thumb") : name === "content" ? t("media.preset.content") : t("media.preset.hero");
    preset.append(option);
  }
  const cropX = numberInput("crop-x");
  const cropY = numberInput("crop-y");
  const cropW = numberInput("crop-w");
  const cropH = numberInput("crop-h");
  const derive = document.createElement("button");
  derive.type = "button";
  derive.className = "quiet";
  derive.textContent = t("media.crop");
  const cropNote = document.createElement("p");
  cropNote.className = "empty";
  cropNote.textContent = t("media.cropHint");
  const cropRow = document.createElement("div");
  cropRow.className = "crop-row";
  const cropFields: [string, HTMLInputElement][] = [[t("media.left"), cropX], [t("media.top"), cropY], [t("media.width"), cropW], [t("media.height"), cropH]];
  for (const [label, input] of cropFields) {
    const wrap = document.createElement("label");
    wrap.textContent = label;
    wrap.append(input);
    cropRow.append(wrap);
  }
  if (capabilities.includes("media.derive")) root.append(cropNote, preset, cropRow, derive);
  let latest = "";
  const previewUrls: string[] = [];
  derive.addEventListener("click", () => {
    if (!latest) return;
    const crop = {
      x: Number(cropX.value),
      y: Number(cropY.value),
      w: Number(cropW.value),
      h: Number(cropH.value),
    };
    const body = cropW.value === "" ? { preset: preset.value } : { preset: preset.value, crop };
    const mark = `derive\n${latest}\n${preset.value}\n${crop.x},${crop.y},${crop.w},${crop.h}`;
    void commitMutation(keys, mark, (key) => api.deriveMedia(latest, body, key))
      .then(async (created) => {
        const presetWord = created.preset === "thumb" ? t("media.word.thumb") : created.preset === "content" ? t("media.word.content") : t("media.word.hero");
        status.textContent = t("media.ready", { preset: presetWord, width: created.width, height: created.height });
        await paint();
      })
      .catch((error: unknown) => {
        status.textContent = error instanceof ApiError ? t("media.err.crop") : t("common.offline");
      });
  });
  const paint = async (): Promise<void> => {
    const body = await api.media();
    for (const url of previewUrls) URL.revokeObjectURL(url);
    previewUrls.length = 0;
    list.replaceChildren();
    latest = body.media[0]?.id ?? "";
    for (const item of body.media) {
      const row = document.createElement("li");
      row.className = "media-card";
      const plate = document.createElement("i");
      plate.className = "media-plate";
      const shot = document.createElement("img");
      shot.className = "media-plate";
      shot.alt = "";
      shot.hidden = true;
      const text = document.createElement("span");
      const kb = Math.max(1, Math.round(item.byte_length / 1024));
      text.textContent = t("media.size", { width: item.width, height: item.height, kb });
      row.append(plate, shot, text);
      void fetch(`/api/media/${item.id}`, { credentials: "same-origin" }).then(async (response) => {
        if (!response.ok) return;
        const type = response.headers.get("content-type") ?? "";
        if (!type.startsWith("image/")) return;
        const blob = await response.blob();
        const url = URL.createObjectURL(blob);
        previewUrls.push(url);
        shot.src = url;
        shot.hidden = false;
        plate.remove();
      }).catch(() => undefined);
      if (role === "owner" || role === "admin" || capabilities.includes("media.archive")) {
        const archive = document.createElement("button");
        archive.type = "button";
        // A quiet button like every other secondary action, not the browser default (R8 axe color-contrast, 44 px).
        archive.className = "quiet";
        archive.textContent = t("media.archive");
        archive.addEventListener("click", () => {
          const mark = `archive\n${item.id}`;
          void commitMutation(keys, mark, (key) => api.archiveMedia(item.id, key))
            .then(async () => {
              status.textContent = t("media.archived");
              await paint();
            })
            .catch((error: unknown) => {
              status.textContent = error instanceof ApiError && error.status === 409 ? t("media.inUse") : error instanceof ApiError ? t("media.err.archive") : t("common.offline");
            });
        });
        row.append(archive);
      }
      list.append(row);
    }
    if (body.media.length === 0) {
      // A list holds only list items (axe list, found by the R8 gate run on an empty library).
      const empty = document.createElement("li");
      empty.className = "empty";
      empty.textContent = t("media.empty");
      list.append(empty);
    }
  };
  upload.addEventListener("click", () => {
    const chosen = file.files?.[0];
    if (!chosen) return;
    const mime = chosen.type || "application/octet-stream";
    const mark = `media\n${mime}\n${chosen.size}\n${chosen.lastModified}`;
    void chosen.arrayBuffer().then(async (buffer) => {
      status.textContent = t("media.uploading");
      try {
        await commitMutation(keys, mark, (key) => api.uploadMedia(new Uint8Array(buffer), mime, key));
        status.textContent = t("media.saved");
        await paint();
      } catch (error) {
        status.textContent = error instanceof ApiError ? t("media.err.upload") : t("common.offline");
      }
    });
  });
  await paint();
  void SENTINEL;
}

function numberInput(name: string): HTMLInputElement {
  const input = document.createElement("input");
  input.name = name;
  input.inputMode = "decimal";
  return input;
}
