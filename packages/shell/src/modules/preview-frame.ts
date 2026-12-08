// The editor preview shows the storefront page, which runs the storefront's own scripts.
// Those scripts are less trusted than the admin, so the frame has an opaque origin
// (`sandbox` without `allow-same-origin`): it cannot read the admin's cookies, `/api/session`
// or any admin DOM. The editor talks to it only through postMessage.

/** Sandbox flags of the preview frame. Never add `allow-same-origin`. */
export const PREVIEW_SANDBOX = "allow-scripts";

export function previewFrame(className: string, title: string, src: string): HTMLIFrameElement {
  const frame = document.createElement("iframe");
  frame.setAttribute("sandbox", PREVIEW_SANDBOX);
  frame.referrerPolicy = "no-referrer";
  frame.className = className;
  frame.title = title;
  frame.src = src;
  return frame;
}

/** The preview has an opaque origin, so `event.origin` is "null": trust the sending window instead. */
export function fromPreview(event: MessageEvent, frames: Iterable<HTMLIFrameElement>): boolean {
  for (const frame of frames) {
    if (frame.contentWindow && event.source === frame.contentWindow) return true;
  }
  return false;
}

/** Target origin "*" is required for an opaque-origin window; the message holds no secrets. */
export function toPreview(frame: HTMLIFrameElement | null | undefined, message: unknown): void {
  frame?.contentWindow?.postMessage(message, "*");
}
