import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const css = (file: string): string => readFileSync(new URL(file, import.meta.url), "utf8");
const zOf = (source: string, selector: string): string => {
  const rule = source.split("\n").find((line) => line.includes(`${selector} {`));
  return rule?.match(/z-index:\s*([^;]+);/)?.[1]?.trim() ?? "";
};

describe("design acceptance regressions", () => {
  it("W1: the palette sits above the header, the bottom bar and the drawers", () => {
    const tokens = css("./tokens.css");
    const palette = Number(tokens.match(/--ua-layer-palette:\s*(\d+)/)?.[1]);
    expect(zOf(css("./components.css"), ".ua-palette")).toBe("var(--ua-layer-palette)");
    const chrome = css("../chrome.css");
    // z-index values are layer tokens since R4-m-12: resolve `var(--ua-layer-x)` to its number.
    const level = (value: string | undefined): number => {
      const name = value?.match(/var\((--ua-layer-[a-z0-9-]+)\)/)?.[1];
      return Number(name ? tokens.match(new RegExp(`${name}:\\s*(\\d+)`))?.[1] : value);
    };
    for (const selector of [".site-head", ".ua-drawer", ".ua-scrim"]) {
      const z = level(zOf(chrome, selector));
      expect(z).toBeGreaterThan(0);
      expect(palette).toBeGreaterThan(z);
    }
    const bar = level(chrome.match(/\.ua-bar \{ z-index: ([^;]+);/)?.[1]);
    expect(bar).toBeGreaterThan(0);
    expect(palette).toBeGreaterThan(bar);
  });

  it("W2: the reduced-motion block reaches the button.quiet rule, not only .quiet", () => {
    const styles = css("../styles.css");
    const block = styles.match(/@media \(prefers-reduced-motion: reduce\) \{\n\s*\.primary[^\n]*\n/)?.[0] ?? "";
    for (const selector of ["button.quiet", "button.primary", "button.danger", "button.form"]) expect(block).toContain(selector);
  });

  it("W3: the ghost wordmark is drawn from an attribute, so it has no text node to score", () => {
    expect(css("./components.css")).toContain(".ua-wordmark[data-ghost]::before { content: attr(data-word); }");
  });

  it("W6: the work queue has no coloured side stripe", () => {
    expect(css("../workshop.css")).not.toMatch(/\.wh-stat\.wh-(ok|attn)\s*\{\s*border-left/);
  });
});
