import { existsSync, readFileSync, realpathSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ALLOWED = new Set(["MIT", "BSD-2-Clause", "BSD-3-Clause", "ISC", "0BSD", "Apache-2.0", "CC0-1.0"]);
const DENIED = ["tiptap", "prosemirror", "@tiptap-pro", "yjs", "@lexical/yjs"];

export function decide(name, license) {
  const lower = name.toLowerCase();
  if (DENIED.some((item) => lower.includes(item))) return false;
  const parts = String(license ?? "")
    .split(/\s+OR\s+/i)
    .map((part) => part.replace(/[()]/g, "").trim())
    .filter((part) => part.length > 0);
  return parts.length > 0 && parts.every((part) => ALLOWED.has(part));
}

function packageDir(start) {
  let dir = start;
  while (dir !== path.dirname(dir)) {
    if (existsSync(path.join(dir, "package.json"))) return dir;
    dir = path.dirname(dir);
  }
  return null;
}

function locate(fromDir, name) {
  let dir = fromDir;
  while (dir !== path.dirname(dir)) {
    if (path.basename(dir) === "node_modules") {
      const sibling = path.join(dir, name);
      if (existsSync(path.join(sibling, "package.json"))) return sibling;
    }
    const nested = path.join(dir, "node_modules", name);
    if (existsSync(path.join(nested, "package.json"))) return nested;
    dir = path.dirname(dir);
  }
  return null;
}

function walk(dir, seen, problems) {
  const pkgPath = path.join(dir, "package.json");
  const pkg = JSON.parse(readFileSync(pkgPath, "utf8"));
  const name = pkg.name ?? dir;
  if (seen.has(name)) return;
  seen.add(name);
  if (!decide(name, pkg.license)) problems.push(`${name} license ${pkg.license ?? "missing"}`);
  for (const dep of Object.keys(pkg.dependencies ?? {})) {
    const next = locate(dir, dep);
    if (!next) problems.push(`${dep} is not installed`);
    else walk(realpathSync(next), seen, problems);
  }
}

function selfTest() {
  if (!decide("lexical", "MIT")) throw new Error("MIT must pass");
  if (!decide("@scope/pkg", "(MIT OR Apache-2.0)")) throw new Error("OR licenses must pass");
  if (decide("@tiptap-pro/extension", "MIT")) throw new Error("tiptap-pro must fail");
  if (decide("yjs", "MIT")) throw new Error("yjs must fail");
  if (decide("some-gpl", "GPL-3.0")) throw new Error("GPL must fail");
  if (decide("closed", "UNLICENSED")) throw new Error("UNLICENSED must fail");
  console.log("ua3b_n05_editor_licenses_are_mit_compatible self-test ok");
}

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
if (process.argv.includes("--self-test")) {
  selfTest();
} else {
  const resolver = createRequire(path.join(root, "packages/shell/package.json"));
  const shell = JSON.parse(readFileSync(path.join(root, "packages/shell/package.json"), "utf8"));
  const problems = [];
  const seen = new Set();
  for (const name of Object.keys(shell.dependencies ?? {})) {
    if (name !== "lexical" && !name.startsWith("@lexical/")) continue;
    const dir = packageDir(resolver.resolve(name));
    if (!dir) problems.push(`${name} package.json was not found`);
    else walk(realpathSync(dir), seen, problems);
  }
  if (seen.size === 0) problems.push("no lexical packages");
  if (problems.length > 0) {
    console.error(problems.join("\n"));
    process.exit(1);
  }
  console.log(`ua3b_n05_editor_licenses_are_mit_compatible ${seen.size} packages`);
}
