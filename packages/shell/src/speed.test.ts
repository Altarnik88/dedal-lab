import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { BITS_PER_MBIT, BYTES_PER_KB, estimateTenths, overKb, SLOW_4G_MBIT, speedZone } from "./speed.ts";

describe("TPL1 speed", () => {
  it("matches the demo card vector used by Rust", () => {
    const vector = JSON.parse(readFileSync(new URL("../../../protocol/vectors/speed-1.7.json", import.meta.url), "utf8")) as {
      bytes_per_kb: number;
      bits_per_mbit: number;
      link_mbit_s: number;
      demo_card: { total_kb: number; estimate_tenths: number; budget_kb: number; over_kb: number };
    };
    expect(BYTES_PER_KB).toBe(vector.bytes_per_kb);
    expect(BITS_PER_MBIT).toBe(vector.bits_per_mbit);
    expect(SLOW_4G_MBIT).toBe(vector.link_mbit_s);
    expect(estimateTenths(vector.demo_card.total_kb)).toBe(32);
    expect(estimateTenths(649)).toBe(vector.demo_card.estimate_tenths);
    expect(overKb(649, vector.demo_card.budget_kb)).toBe(149);
    expect(speedZone(300)).toBe("good");
    expect(speedZone(350)).toBe("good");
    expect(speedZone(360)).toBe("heavy");
    expect(speedZone(450)).toBe("heavy");
    expect(speedZone(649)).toBe("heavy");
    expect(speedZone(767)).toBe("over");
  });
});
