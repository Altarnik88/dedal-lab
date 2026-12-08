import { describe, expect, it } from "vitest";
import { templatePowers } from "./templates.ts";

describe("TPL1 roles in the shell", () => {
  it("lets a manager read templates and blocks design edits", () => {
    const powers = templatePowers(["design.read", "template.read", "content.fill"]);
    expect(powers.design).toBe(true);
    expect(powers.writeDesign).toBe(false);
    expect(powers.publishDesign).toBe(false);
    expect(powers.writeTemplate).toBe(false);
    expect(powers.publishTemplate).toBe(false);
  });

  it("gives the owner the design and template writes", () => {
    const powers = templatePowers([
      "design.read",
      "design.write",
      "design.publish",
      "template.read",
      "template.write",
      "template.publish",
      "content.fill",
    ]);
    expect(powers.writeDesign).toBe(true);
    expect(powers.publishTemplate).toBe(true);
  });
});
