// One-shot hand-over between screens: the palette asks for a page, the pages screen opens it after mount.
let page: string | null = null;

export function requestPage(id: string): void {
  page = id;
}

export function takePage(): string | null {
  const id = page;
  page = null;
  return id;
}

let category: string | null = null;

/** The catalog opens filtered by this category on its next mount (shop collections). */
export function requestCategory(name: string): void {
  category = name;
}

export function takeCategory(): string | null {
  const name = category;
  category = null;
  return name;
}
