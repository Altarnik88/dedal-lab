class MiniText {
  readonly nodeType = 3;
  readonly childNodes: MiniNode[] = [];
  constructor(readonly textContent: string) {}
}

class MiniElement {
  readonly nodeType = 1;
  readonly childNodes: MiniNode[] = [];
  private readonly attrs = new Map<string, string>();
  constructor(readonly tagName: string) {}
  get textContent(): string {
    return this.childNodes.map((child) => child.textContent ?? "").join("");
  }
  getAttribute(name: string): string | null {
    return this.attrs.get(name) ?? null;
  }
  setAttribute(name: string, value: string): void {
    this.attrs.set(name, value);
  }
  append(child: MiniNode): void {
    this.childNodes.push(child);
  }
}

type MiniNode = MiniText | MiniElement;

class MiniParser {
  parseFromString(html: string): { body: MiniElement } {
    const body = new MiniElement("BODY");
    const stack: MiniElement[] = [body];
    const pattern = /<!--[\s\S]*?-->|<\/([a-zA-Z0-9]+)>|<([a-zA-Z0-9]+)([^>]*?)\/?>|([^<]+)/g;
    for (const match of html.matchAll(pattern)) {
      if (match[0].startsWith("<!--")) continue;
      const parent = stack[stack.length - 1];
      if (!parent) break;
      if (match[1]) {
        const name = match[1].toLowerCase();
        for (let index = stack.length - 1; index > 0; index -= 1) {
          if (stack[index]?.tagName.toLowerCase() === name) {
            stack.splice(index);
            break;
          }
        }
        continue;
      }
      if (match[2]) {
        const element = new MiniElement(match[2].toUpperCase());
        const attrs = match[3] ?? "";
        for (const attr of attrs.matchAll(/([a-zA-Z:-]+)\s*=\s*"([^"]*)"/g)) {
          const name = attr[1];
          const value = attr[2];
          if (name && value !== undefined) element.setAttribute(name, value);
        }
        parent.append(element);
        const empty = match[0].endsWith("/>") || ["br", "img", "meta", "link"].includes(match[2].toLowerCase());
        if (!empty) stack.push(element);
        continue;
      }
      if (match[4]) parent.append(new MiniText(match[4]));
    }
    return { body };
  }
}

if (typeof globalThis.DOMParser === "undefined") {
  Object.assign(globalThis, { DOMParser: MiniParser });
}

if (typeof globalThis.document === "undefined") {
  Object.assign(globalThis, {
    document: {
      createElement(tag: string) {
        return new MiniElement(tag.toUpperCase());
      },
    },
  });
}
