export interface ModuleDesc {
  id: string;
  title: string;
  capability: string;
}

export function menuFromManifest(modules: readonly ModuleDesc[], capabilities: readonly string[]): ModuleDesc[] {
  return modules.filter((module) => capabilities.includes(module.capability));
}

export async function openModule(
  id: string,
  capabilities: readonly string[],
  load: (id: string) => Promise<void>,
): Promise<"loaded" | "denied"> {
  const allowed =
    (id === "pages" && capabilities.includes("page.read")) ||
    (id === "media" && capabilities.includes("media.read")) ||
    (id === "document" && capabilities.includes("page.document")) ||
    (id === "moderation" && capabilities.includes("moderation.read")) ||
    (id === "catalog" && capabilities.includes("catalog.read")) ||
    (id === "templates" && capabilities.includes("template.read")) ||
    (id === "orders" && capabilities.includes("orders.read"));
  if (!allowed) return "denied";
  await load(id);
  return "loaded";
}

export function projectSecret(value: { configured?: boolean }): { configured: boolean } {
  return { configured: value.configured === true };
}
