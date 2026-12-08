// SPDX-License-Identifier: Apache-2.0
// Fails when Cyrillic appears outside the RU dictionary and RU-specific tests.
// English is the default locale; Russian text belongs in packages/shell/src/locales/ru.ts.
import { readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "..");
const CYRILLIC = /[\u0400-\u04FF]/;
// Directories and files that may contain Cyrillic on purpose.
const ALLOWED = [
  /^packages\/shell\/src\/locales\/ru\.ts$/,
  /\.test\.ts$/,
  /^packages\/shell\/public\/fonts\//,
  // Demo catalog generator: RU labels live next to the EN ones.
  /^scripts\/gen-acme-catalog\.mjs$/,
];
// What is scanned: shell sources, shell HTML/assets, demo fixtures, demo adapter data.
const SCAN = [
  { dir: "packages/shell/src", ext: /\.(ts|css)$/ },
  { dir: "packages/shell", ext: /^index\.html$/, shallow: true },
  { dir: "packages/shell/public", ext: /\.(svg|html|json)$/, shallow: true },
  { dir: "fixtures/catalog", ext: /\.json$/ },
  { dir: "fixtures/editor", ext: /\.json$/ },
  { dir: "crates/site-rust/src", ext: /\.rs$/ },
  { dir: "crates/admin-bff/src", ext: /\.rs$/ },
  { dir: "crates/adapter-protocol/src", ext: /\.rs$/ },
  { dir: "crates/admin-font-intake/src", ext: /\.rs$/ },
  { dir: "fixtures/site-node/src", ext: /\.ts$/ },
];

function* files(dir, ext, shallow) {
  const abs = path.join(root, dir);
  for (const name of readdirSync(abs)) {
    const full = path.join(abs, name);
    const stat = statSync(full);
    if (stat.isDirectory()) {
      if (!shallow && name !== "node_modules") yield* files(path.join(dir, name), ext, shallow);
    } else if (ext.test(name)) {
      yield path.join(dir, name).replace(/\\/g, "/");
    }
  }
}

const hits = [];
for (const { dir, ext, shallow } of SCAN) {
  for (const rel of files(dir, ext, shallow)) {
    if (ALLOWED.some((rule) => rule.test(rel))) continue;
    const lines = readFileSync(path.join(root, rel), "utf8").split("\n");
    // Rust unit tests (after `#[cfg(test)]`) may use Russian sample text on purpose.
    const testStart = rel.endsWith(".rs") ? lines.findIndex((line) => line.trim() === "#[cfg(test)]") : -1;
    lines.forEach((line, index) => {
      if (testStart >= 0 && index >= testStart) return;
      if (!CYRILLIC.test(line)) return;
      // Locale maps in demo data: "labels": { "ru": "..." }.
      if (rel.endsWith(".json") && /^\s*"ru":\s*"/.test(line)) return;
      hits.push(`${rel}:${index + 1}: ${line.trim().slice(0, 100)}`);
    });
  }
}

if (hits.length) {
  console.error(`check-cyrillic: ${hits.length} line(s) with Cyrillic outside the RU dictionary and RU tests:`);
  for (const hit of hits.slice(0, 60)) console.error("  " + hit);
  if (hits.length > 60) console.error(`  ... and ${hits.length - 60} more`);
  process.exit(1);
}
console.log("check-cyrillic 0");
