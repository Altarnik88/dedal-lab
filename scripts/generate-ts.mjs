import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "..");
const files = [
  ["PageWriteV10", "protocol/schema/page-write-1.0.0.json"],
  ["PageWriteV11", "protocol/schema/page-write-1.1.0.json"],
];
let out = "// @generated from protocol/schema/page-write-*.json. Do not edit.\n\n";
for (const [name, file] of files) {
  const schema = JSON.parse(readFileSync(path.join(root, file), "utf8"));
  const required = new Set(schema.required ?? []);
  out += `export interface ${name} {\n`;
  for (const [field, spec] of Object.entries(schema.properties)) {
    const ty = spec.type === "integer" ? "number" : spec.type === "boolean" ? "boolean" : "string";
    out += required.has(field) ? `  ${field}: ${ty};\n` : `  ${field}?: ${ty};\n`;
  }
  out += "}\n\n";
}
const catalogFiles = [
  ["CatalogField", "protocol/schema/catalog-field-1.6.0.json"],
  ["CatalogListItem", "protocol/schema/catalog-list-item-1.6.0.json"],
  ["CatalogDraftWrite", "protocol/schema/catalog-draft-1.6.0.json"],
  ["CatalogPublicationWrite", "protocol/schema/catalog-publication-1.6.0.json"],
  ["CatalogPreview", "protocol/schema/catalog-preview-1.6.0.json"],
];

function tsType(spec) {
  if (!spec || typeof spec !== "object") return "unknown";
  if (spec.$ref === "#/$defs/edit") return "CatalogFieldEdit";
  if (spec.$ref === "#/$defs/row") return "CatalogPreviewRow";
  if (spec.type === "integer" || spec.type === "number") return "number";
  if (spec.type === "boolean") return "boolean";
  if (spec.type === "string") return "string";
  if (spec.type === "array") return `${tsType(spec.items)}[]`;
  if (spec.type === "object" && spec.additionalProperties && spec.additionalProperties !== true) {
    return `Record<string, ${tsType(spec.additionalProperties)}>`;
  }
  if (spec.type === "object") return "Record<string, unknown>";
  return "unknown";
}

function emitObject(name, schema) {
  const required = new Set(schema.required ?? []);
  let block = `export interface ${name} {\n`;
  for (const [field, spec] of Object.entries(schema.properties ?? {})) {
    const ty = tsType(spec);
    block += required.has(field) ? `  ${field}: ${ty};\n` : `  ${field}?: ${ty};\n`;
  }
  block += "}\n\n";
  return block;
}

const tplFiles = [
  ["DesignVersion", "protocol/schema/design-version-1.7.0.json"],
  ["DesignToken", "protocol/schema/design-token-1.7.0.json"],
  ["FontFamily", "protocol/schema/font-family-1.7.0.json"],
  ["FontFile", "protocol/schema/font-file-1.7.0.json"],
  ["Template", "protocol/schema/template-1.7.0.json"],
  ["TemplateVersion", "protocol/schema/template-version-1.7.0.json"],
  ["SpeedReport", "protocol/schema/speed-report-1.7.0.json"],
  ["SpeedBudget", "protocol/schema/speed-budget-1.7.0.json"],
];

for (const [name, file] of [...catalogFiles, ...tplFiles]) {
  const schema = JSON.parse(readFileSync(path.join(root, file), "utf8"));
  if (schema.$defs) {
    for (const [defName, defSchema] of Object.entries(schema.$defs)) {
      const title = defSchema.title ?? defName;
      out += emitObject(title, defSchema);
    }
  }
  out += emitObject(name, schema);
}

const target = path.join(root, "packages/protocol-types/src/generated.ts");
if (process.argv.includes("--check")) {
  const current = readFileSync(target, "utf8");
  if (current !== out) {
    console.error("generated TypeScript drifted from protocol/schema");
    process.exit(1);
  }
} else {
  writeFileSync(target, out);
}
