import { describe, expect, it, vi } from "vitest";
import { menuFromManifest, openModule, projectSecret } from "./menu.ts";

describe("UA-P01 menu", () => {
  it("builds the menu from the manifest and the actor capabilities", () => {
    const menu = menuFromManifest(
      [
        { id: "pages", title: "Страницы", capability: "page.read" },
        { id: "secret", title: "Секрет", capability: "page.publish" },
      ],
      ["page.read"],
    );
    expect(menu.map((item) => item.title)).toEqual(["Страницы"]);
  });
});

describe("UA-P04 lazy module", () => {
  it("does not load a module the actor cannot read", async () => {
    const load = vi.fn(async () => undefined);
    await expect(openModule("pages", ["page.draft"], load)).resolves.toBe("denied");
    expect(load).not.toHaveBeenCalled();
  });

  it("loads media only when media.read is present", async () => {
    const load = vi.fn(async () => undefined);
    await expect(openModule("media", ["page.read"], load)).resolves.toBe("denied");
    expect(load).not.toHaveBeenCalled();
    await expect(openModule("media", ["media.read"], load)).resolves.toBe("loaded");
    expect(load).toHaveBeenCalledWith("media");
  });

  it("loads catalog only when catalog.read is present", async () => {
    const load = vi.fn(async () => undefined);
    await expect(openModule("catalog", ["page.read"], load)).resolves.toBe("denied");
    expect(load).not.toHaveBeenCalled();
    await expect(openModule("catalog", ["catalog.read"], load)).resolves.toBe("loaded");
    expect(load).toHaveBeenCalledWith("catalog");
  });

  it("loads orders only when orders.read is present", async () => {
    const load = vi.fn(async () => undefined);
    await expect(openModule("orders", ["page.read"], load)).resolves.toBe("denied");
    expect(load).not.toHaveBeenCalled();
    await expect(openModule("orders", ["orders.read"], load)).resolves.toBe("loaded");
    expect(load).toHaveBeenCalledWith("orders");
  });

  it("loads templates only when template.read is present", async () => {
    const load = vi.fn(async () => undefined);
    await expect(openModule("templates", ["design.read"], load)).resolves.toBe("denied");
    expect(load).not.toHaveBeenCalled();
    await expect(openModule("templates", ["template.read"], load)).resolves.toBe("loaded");
    expect(load).toHaveBeenCalledWith("templates");
  });

  it("loads pages only when page.read is present", async () => {
    const load = vi.fn(async () => undefined);
    await expect(openModule("pages", ["page.read"], load)).resolves.toBe("loaded");
    expect(load).toHaveBeenCalledWith("pages");
  });
});

describe("UA-N06 secret projection", () => {
  it("exposes only whether a secret ref is configured", () => {
    expect(projectSecret({ configured: true })).toEqual({ configured: true });
    expect(JSON.stringify(projectSecret({ configured: false }))).not.toContain("hunter2");
  });
});
