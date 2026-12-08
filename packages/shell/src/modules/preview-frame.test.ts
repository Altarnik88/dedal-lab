import "./test-dom.ts";
import { describe, expect, it } from "vitest";
import { PREVIEW_SANDBOX, fromPreview, previewFrame } from "./preview-frame.ts";

describe("preview frame isolation (SEC-01)", () => {
  it("is sandboxed without allow-same-origin", () => {
    expect(PREVIEW_SANDBOX).toBe("allow-scripts");
    expect(PREVIEW_SANDBOX).not.toContain("allow-same-origin");
    const frame = previewFrame("ed-live-frame", "x", "/api/editor/preview/03");
    expect(frame.getAttribute("sandbox")).toBe("allow-scripts");
    expect(frame.className).toBe("ed-live-frame");
  });

  it("trusts a message only when its source is a preview frame window", () => {
    const frame = previewFrame("ed-live-frame", "x", "/api/editor/preview/03");
    const frames = [frame];
    const known = {};
    Object.defineProperty(frame, "contentWindow", { value: known });
    expect(fromPreview({ source: known } as unknown as MessageEvent, frames)).toBe(true);
    expect(fromPreview({ source: {} } as unknown as MessageEvent, frames)).toBe(false);
    expect(fromPreview({ source: null } as unknown as MessageEvent, frames)).toBe(false);
  });
});
