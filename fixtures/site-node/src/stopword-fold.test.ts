import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { containsForbiddenControl, foldForStopword } from "./moderation.ts";

const doc = JSON.parse(readFileSync(new URL("../../moderation/fold-classes.json", import.meta.url), "utf8")) as {
  cases: { name: string; body: string; expect: string }[];
};

test("ua41 shared fold vectors match the fixture", () => {
  for (const item of doc.cases) {
    const folded = foldForStopword(item.body);
    const hit = ["buy-now", "casino-link"].some((word) => folded.includes(foldForStopword(word)));
    if (item.expect === "stopword_hit") assert.equal(hit, true, `${item.name} folded to ${folded}`);
    else if (item.expect === "created") assert.equal(hit, false, `${item.name} folded to ${folded}`);
    else if (item.expect === "invalid_payload") assert.equal(containsForbiddenControl(item.body), true, item.name);
    else assert.fail(item.expect);
  }
});
