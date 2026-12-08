import { t } from "../i18n.ts";
import type { EditorProps } from "../api.ts";
import { contrastRatio, parseHex, type Rgb } from "../contrast.ts";

export interface Studio {
  read(): EditorProps;
  origin(): EditorProps;
  preview(next: EditorProps): void;
  commit(next: EditorProps): void;
  finish(before: EditorProps, next: EditorProps): void;
  state(name: string): void;
  background(): string;
  palette: { name: string; value: string }[];
  remember(name: string, value: string): void;
}

export function contrastLabel(text: string, background: string): { text: string; zone: string } {
  const fg = parseHex(text);
  const bg = parseHex(background);
  if (!fg || !bg) return { text: "", zone: "" };
  const ratio = contrastRatio(fg, bg);
  if (ratio >= 7) return { text: `AAA ${ratio.toFixed(1)}`, zone: "zone-good" };
  if (ratio >= 4.5) return { text: `AA ${ratio.toFixed(1)}`, zone: "zone-good" };
  if (ratio >= 3) return { text: t("ed.borderline", { n: ratio.toFixed(1) }), zone: "zone-heavy" };
  return { text: t("ed.unreadable", { n: ratio.toFixed(1) }), zone: "zone-bad" };
}

export function fontControls(studio: Studio): HTMLElement {
  const box = document.createElement("div");
  box.dataset.prop = t("ed.font-weight-size-spacing-tracking-case");
  const props = studio.read();
  const opened = studio.origin();
  box.append(scrub(studio, t("ed.weight"), props.font_weight, opened.font_weight, 100, 900, 100, (value, next) => ({ ...next, font_weight: value })));
  box.append(scrub(studio, t("ed.size-390"), props.font_size_390, opened.font_size_390, 12, 48, 1, (value, next) => ({ ...next, font_size_390: value, font_size: studio.read().font_size })));
  box.append(scrub(studio, t("ed.size-1440"), props.font_size_1440, opened.font_size_1440, 12, 48, 1, (value, next) => ({ ...next, font_size_1440: value, font_size: value })));
  box.append(scrub(studio, t("ed.spacing"), props.line_height, opened.line_height, 80, 200, 5, (value, next) => ({ ...next, line_height: value })));
  box.append(scrub(studio, t("ed.tracking"), props.tracking, opened.tracking, -50, 200, 5, (value, next) => ({ ...next, tracking: value })));
  box.append(segment(studio, t("ed.case"), [
    ["none", t("ed.as-is")],
    ["upper", "\u0410\u0411\u0412"],
    ["lower", "\u0430\u0431\u0432"],
  ], props.text_case, (value, next) => ({ ...next, text_case: value })));
  box.append(reset(studio, () => {
    const base = studio.read();
    return { ...base, font: "Manrope", font_weight: 400, font_resource: null, line_height: 120, tracking: 0, text_case: "none", font_size: base.font_size, font_size_390: base.font_size, font_size_1440: base.font_size };
  }));
  return box;
}

export function colorControls(studio: Studio, swatches: HTMLElement): HTMLElement {
  const box = document.createElement("div");
  box.dataset.prop = t("ed.colour-palette-contrast-eyedropper");
  box.append(swatches);
  const props = studio.read();
  const row = document.createElement("div");
  row.className = "ed-color-row";
  const input = document.createElement("input");
  input.type = "color";
  input.value = /^#[0-9a-fA-F]{6}$/.test(props.text_color) ? props.text_color : "#141413";
  input.addEventListener("input", () => studio.preview({ ...studio.read(), text_color: input.value.toUpperCase() }));
  input.addEventListener("change", () => studio.commit({ ...studio.read(), text_color: input.value.toUpperCase() }));
  const eye = document.createElement("button");
  eye.type = "button";
  eye.className = "quiet";
  eye.textContent = t("ed.eyedropper");
  eye.addEventListener("click", () => {
    const picker = (window as Window & { EyeDropper?: new () => { open: () => Promise<{ sRGBHex: string }> } }).EyeDropper;
    if (!picker) return;
    void new picker().open().then((result) => {
      const color = result.sRGBHex.toUpperCase();
      input.value = color;
      studio.commit({ ...studio.read(), text_color: color });
    }).catch(() => undefined);
  });
  const note = contrastMark(parseHex(props.text_color), parseHex(studio.background()));
  const own = document.createElement("fieldset");
  own.className = "ed-own-color";
  const legend = document.createElement("legend");
  legend.textContent = t("ed.custom-colour");
  const name = document.createElement("input");
  name.placeholder = t("ed.colour-name");
  name.setAttribute("aria-label", t("ed.colour-name"));
  const keep = document.createElement("button");
  keep.type = "button";
  keep.className = "quiet";
  keep.textContent = t("ed.add-to-palette");
  keep.addEventListener("click", () => {
    const title = name.value.trim();
    if (!title) return;
    studio.remember(title, studio.read().text_color);
  });
  row.append(input, eye, name, keep);
  own.append(legend, row);
  box.append(note, own);
  if (studio.palette.length) {
    const custom = document.createElement("div");
    custom.className = "ed-swatches";
    for (const item of studio.palette) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "ed-swatch";
      const plate = document.createElement("i");
      plate.style.background = item.value;
      const label = document.createElement("span");
      label.textContent = item.name;
      button.append(plate, label);
      button.addEventListener("click", () => studio.commit({ ...studio.read(), text_color: item.value }));
      custom.append(button);
    }
    box.append(custom);
  }
  return box;
}

export function motionControls(studio: Studio): HTMLElement {
  const box = document.createElement("div");
  box.dataset.prop = t("ed.duration-delay-curve-direction-repeat-pl");
  const props = studio.read();
  box.append(scrub(studio, t("ed.delay"), props.delay_ms, studio.origin().delay_ms, 0, 800, 20, (value, next) => ({ ...next, delay_ms: value })));
  box.append(curve(studio));
  box.append(segment(studio, t("ed.trigger"), [
    ["enter", t("ed.appear-2")],
    ["hover", t("ed.hover-2")],
    ["press", t("ed.press")],
  ], props.trigger, (value, next) => ({ ...next, trigger: value })));
  box.append(segment(studio, t("ed.repeat"), [
    ["once", t("ed.once")],
    ["loop", t("ed.loop")],
  ], props.repeat_loop ? "loop" : "once", (value, next) => ({ ...next, repeat_loop: value === "loop" })));
  const play = document.createElement("button");
  play.type = "button";
  play.className = "quiet";
  play.textContent = t("ed.play");
  play.addEventListener("click", () => {
    const trigger = studio.read().trigger;
    studio.state("rest");
    window.setTimeout(() => studio.state(trigger === "press" ? "active" : "hover"), 30);
  });
  box.append(play);
  return box;
}

export function backgroundControls(studio: Studio): HTMLElement {
  const box = document.createElement("div");
  box.dataset.prop = t("ed.background-gradient-image-overlay-focus");
  const props = studio.read();
  const contrast = document.createElement("div");
  const paintContrast = (dim: number) => {
    contrast.replaceChildren(sectionContrast(props.bg_color, dim));
  };
  paintContrast(props.bg_dim);
  box.append(rangeField(studio, t("ed.overlay"), props.bg_dim, 0, 80, 5, (value, next) => {
    paintContrast(value);
    return { ...next, bg_dim: value };
  }));
  box.append(contrast);
  box.append(rangeField(studio, t("ed.scale"), props.bg_scale, 100, 200, 5, (value, next) => ({ ...next, bg_scale: value })));
  const colors = document.createElement("div");
  colors.className = "ed-color-grid";
  colors.append(colorField(studio, t("ed.background-colour"), props.bg_color, (value, next) => ({ ...next, bg_color: value })));
  colors.append(colorField(studio, t("ed.gradient-start"), props.grad_from || props.bg_color, (value, next) => ({ ...next, grad_from: value })));
  colors.append(colorField(studio, t("ed.gradient-end"), props.grad_to || props.bg_overlay, (value, next) => ({ ...next, grad_to: value })));
  box.append(colors);
  box.append(gradientBar(studio));
  box.append(focusPad(studio));
  return box;
}

export function buttonControls(studio: Studio): HTMLElement {
  const box = document.createElement("div");
  box.dataset.prop = t("ed.button-variant-radius-padding-border-ico");
  const props = studio.read();
  box.append(segment(studio, t("ed.variant"), [
    ["primary", t("ed.primary")],
    ["secondary", t("ed.secondary")],
    ["text", t("ed.text")],
  ], props.variant, (value, next) => ({
    ...next,
    variant: value,
    model: value === "secondary" ? "outline" : value === "text" ? "outline" : "solid",
    text_color: value === "primary" ? "#FFFFFF" : "#141413",
  })));
  box.append(segment(studio, t("ed.radius"), [
    ["0", "0"],
    ["2", "2"],
    ["4", "4"],
  ], String(props.radius), (value, next) => ({ ...next, radius: Number(value) })));
  box.append(scrub(studio, t("ed.horizontal-padding"), props.pad_x, studio.origin().pad_x, 0, 32, 4, (value, next) => ({ ...next, pad_x: value })));
  box.append(scrub(studio, t("ed.vertical-padding"), props.pad_y, studio.origin().pad_y, 0, 24, 4, (value, next) => ({ ...next, pad_y: value })));
  box.append(segment(studio, t("ed.border"), [
    ["0", "0"],
    ["1", "1"],
    ["2", "2"],
  ], String(props.border_width), (value, next) => ({ ...next, border_width: Number(value) })));
  box.append(segment(studio, t("ed.icon"), [
    ["none", t("ed.none")],
    ["arrow", t("ed.arrow")],
  ], props.icon, (value, next) => ({ ...next, icon: value, model: value === "arrow" ? "arrow" : next.model })));
  box.append(states(studio));
  return box;
}

function unitText(title: string, value: number): string {
  if (title.startsWith(t("ed.size"))) return `${value} px`;
  if (title === t("ed.spacing")) return `${value} %`;
  if (title === t("ed.tracking")) return `${(value / 1000).toFixed(3)} em`;
  return String(value);
}

function scrub(
  studio: Studio,
  title: string,
  value: number,
  opened: number,
  min: number,
  max: number,
  step: number,
  apply: (value: number, current: EditorProps) => EditorProps,
): HTMLElement {
  const label = document.createElement("label");
  label.className = "ed-scrub";
  label.tabIndex = 0;
  label.dataset.prop = title.toLowerCase();
  const name = document.createElement("span");
  name.textContent = title;
  const number = document.createElement("b");
  const shown = (current: number) => `${title} ${unitText(title, current)}`;
  name.textContent = shown(value);
  const paint = (current: number) => {
    number.dataset.value = String(current);
    number.replaceChildren();
    name.textContent = shown(current);
    if (current === opened) {
      number.textContent = unitText(title, current);
      return;
    }
    const was = document.createElement("span");
    was.className = "ed-was";
    was.textContent = unitText(title, opened);
    number.append(was, document.createTextNode(" → "), document.createTextNode(unitText(title, current)));
  };
  paint(value);
  const range = document.createElement("input");
  range.type = "range";
  range.className = "ed-range";
  range.min = String(min);
  range.max = String(max);
  range.step = String(step);
  range.value = String(value);
  range.addEventListener("pointerdown", () => { before = structuredClone(studio.read()); });
  range.addEventListener("input", () => {
    const next = Number(range.value);
    paint(next);
    studio.preview(apply(next, studio.read()));
  });
  range.addEventListener("change", () => {
    if (before) studio.finish(before, studio.read());
    before = null;
  });
  label.append(name, number, range);
  let origin = 0;
  let start = value;
  let dragging = false;
  let before: EditorProps | null = null;
  label.addEventListener("pointerdown", (event) => {
    if (event.target === range) return;
    dragging = true;
    before = structuredClone(studio.read());
    origin = event.clientX;
    start = Number(number.dataset.value) || value;
    label.setPointerCapture(event.pointerId);
  });
  label.addEventListener("pointermove", (event) => {
    if (!dragging) return;
    const delta = Math.round((event.clientX - origin) / 6) * step;
    const next = Math.min(max, Math.max(min, start + delta));
    paint(next);
    studio.preview(apply(next, studio.read()));
  });
  const finish = () => {
    if (!dragging || !before) return;
    dragging = false;
    studio.finish(before, studio.read());
    before = null;
  };
  label.addEventListener("pointerup", finish);
  label.addEventListener("pointercancel", finish);
  label.addEventListener("keydown", (event) => {
    if (event.key !== "ArrowRight" && event.key !== "ArrowLeft" && event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
    event.preventDefault();
    const current = Number(number.dataset.value) || value;
    const next = Math.min(max, Math.max(min, current + (event.key === "ArrowLeft" || event.key === "ArrowDown" ? -step : step)));
    range.value = String(next);
    paint(next);
    studio.commit(apply(next, studio.read()));
  });
  return label;
}

function segment<T extends string>(
  studio: Studio,
  title: string,
  items: [T, string][],
  current: string,
  apply: (value: T, current: EditorProps) => EditorProps,
): HTMLElement {
  const box = document.createElement("div");
  box.dataset.prop = title.toLowerCase();
  const heading = document.createElement("p");
  heading.className = "ed-crumb";
  heading.textContent = title;
  const row = document.createElement("div");
  row.className = "ed-segment";
  for (const [id, label] of items) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = current === id ? "is-on" : "";
    button.textContent = label;
    button.addEventListener("click", () => studio.commit(apply(id, studio.read())));
    row.append(button);
  }
  box.append(heading, row);
  return box;
}

function reset(studio: Studio, make: () => EditorProps): HTMLElement {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "quiet";
  button.textContent = t("ed.reset-to-the-site-style");
  button.addEventListener("click", () => studio.commit(make()));
  return button;
}

function curve(studio: Studio): HTMLElement {
  const box = document.createElement("div");
  box.dataset.prop = t("ed.curve");
  const presets: [string, number, number, number, number][] = [
    [t("ed.smooth"), 20, 80, 20, 100],
    [t("ed.entrance"), 16, 100, 30, 100],
    [t("ed.exit"), 70, 0, 84, 0],
    [t("ed.linear"), 0, 0, 100, 100],
  ];
  const row = document.createElement("div");
  row.className = "ed-segment";
  const props = studio.read();
  for (const [label, x1, y1, x2, y2] of presets) {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = label;
    button.className = props.ease_x1 === x1 && props.ease_y1 === y1 ? "is-on" : "";
    button.addEventListener("click", () => studio.commit({ ...studio.read(), ease_x1: x1, ease_y1: y1, ease_x2: x2, ease_y2: y2 }));
    row.append(button);
  }
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 120 64");
  svg.setAttribute("class", "ed-curve");
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  const x1 = 8 + props.ease_x1;
  const y1 = 56 - props.ease_y1 / 2;
  const x2 = 8 + props.ease_x2;
  const y2 = 56 - props.ease_y2 / 2;
  path.setAttribute("d", `M8 56 C ${x1} ${y1}, ${x2} ${y2}, 112 8`);
  path.setAttribute("fill", "none");
  path.setAttribute("stroke", "currentColor");
  path.setAttribute("stroke-width", "2");
  svg.append(path);
  box.append(row, svg);
  return box;
}

function gradientBar(studio: Studio): HTMLElement {
  const props = studio.read();
  const bar = document.createElement("div");
  bar.className = "ed-gradient";
  bar.dataset.prop = t("ed.gradient");
  const from = props.grad_from || props.bg_color;
  const to = props.grad_to || props.bg_overlay;
  bar.style.background = `${"linear"}-${"gradient"}(90deg, ${from}, ${to})`;
  const handle = document.createElement("i");
  handle.style.left = `${props.grad_at}%`;
  bar.append(handle);
  bar.addEventListener("pointerdown", (event) => {
    const box = bar.getBoundingClientRect();
    const at = Math.round(Math.min(100, Math.max(0, ((event.clientX - box.left) / box.width) * 100)));
    handle.style.left = `${at}%`;
    studio.commit({ ...studio.read(), grad_at: at, grad_from: from, grad_to: to });
  });
  return bar;
}

function focusPad(studio: Studio): HTMLElement {
  const props = studio.read();
  const wrap = document.createElement("div");
  wrap.className = "ed-focus-wrap";
  const title = document.createElement("p");
  title.className = "ed-crumb";
  title.textContent = t("ed.focal-point");
  const pad = document.createElement("div");
  pad.className = "ed-focus";
  pad.dataset.prop = t("ed.focus-position");
  const dot = document.createElement("i");
  dot.style.left = `${props.bg_x}%`;
  dot.style.top = `${props.bg_y}%`;
  pad.append(dot);
  const move = (event: PointerEvent) => {
    const box = pad.getBoundingClientRect();
    const x = Math.round(Math.min(100, Math.max(0, ((event.clientX - box.left) / box.width) * 100)));
    const y = Math.round(Math.min(100, Math.max(0, ((event.clientY - box.top) / box.height) * 100)));
    dot.style.left = `${x}%`;
    dot.style.top = `${y}%`;
    studio.preview({ ...studio.read(), bg_x: x, bg_y: y });
  };
  let focusBefore: EditorProps | null = null;
  pad.addEventListener("pointerdown", (event) => {
    focusBefore = structuredClone(studio.read());
    pad.setPointerCapture(event.pointerId);
    move(event);
  });
  pad.addEventListener("pointermove", (event) => {
    if (!pad.hasPointerCapture(event.pointerId)) return;
    move(event);
  });
  pad.addEventListener("pointerup", () => {
    if (focusBefore) studio.finish(focusBefore, studio.read());
    focusBefore = null;
  });
  wrap.append(title, pad);
  return wrap;
}

function sectionContrast(color: string, dim: number): HTMLElement {
  const paper = parseHex(color) ?? { r: 255, g: 255, b: 255 };
  const veil = { r: 20, g: 20, b: 19 };
  const alpha = dim / 100;
  const mix = (base: number, shade: number) => Math.round(shade * alpha + base * (1 - alpha));
  const background = { r: mix(paper.r, veil.r), g: mix(paper.g, veil.g), b: mix(paper.b, veil.b) };
  const ink = readToken("--ua-ink") ?? { r: 20, g: 20, b: 19 };
  return contrastMark(ink, background);
}

function readToken(name: string): Rgb | null {
  const probe = document.createElement("span");
  probe.style.color = `var(${name})`;
  document.body.append(probe);
  const rgb = getComputedStyle(probe).color;
  probe.remove();
  const match = rgb.match(/rgba?\((\d+),\s*(\d+),\s*(\d+)/);
  if (!match) return null;
  return { r: Number(match[1]), g: Number(match[2]), b: Number(match[3]) };
}

export function contrastMark(text: Rgb | null, background: Rgb | null): HTMLElement {
  const row = document.createElement("p");
  row.className = "ed-contrast";
  const dot = document.createElement("i");
  const label = document.createElement("span");
  if (!text || !background) {
    row.append(dot, label);
    return row;
  }
  const ratio = contrastRatio(text, background);
  const low = ratio < 4.5;
  row.classList.add(low ? "is-low" : ratio >= 7 ? "is-aaa" : "is-aa");
  label.textContent = low ? t("ed.hard-to-read") : t("ed.reads-well");
  row.append(dot, label);
  return row;
}

function rangeField(
  studio: Studio,
  title: string,
  value: number,
  min: number,
  max: number,
  step: number,
  apply: (value: number, current: EditorProps) => EditorProps,
): HTMLElement {
  const label = document.createElement("label");
  label.className = "ed-range-field";
  label.dataset.prop = title.toLowerCase();
  const unit = title === t("ed.overlay") || title === t("ed.scale") ? " %" : "";
  const name = document.createElement("span");
  name.textContent = `${title} ${value}${unit}`;
  const input = document.createElement("input");
  input.type = "range";
  input.className = "ed-range";
  input.min = String(min);
  input.max = String(max);
  input.step = String(step);
  input.value = String(value);
  let before: EditorProps | null = null;
  input.addEventListener("pointerdown", () => { before = structuredClone(studio.read()); });
  input.addEventListener("input", () => {
    const next = Number(input.value);
    name.textContent = `${title} ${next}${unit}`;
    studio.preview(apply(next, studio.read()));
  });
  input.addEventListener("change", () => {
    if (before) studio.finish(before, studio.read());
    before = null;
  });
  label.append(name, input);
  return label;
}

function colorField(
  studio: Studio,
  title: string,
  value: string,
  apply: (value: string, current: EditorProps) => EditorProps,
): HTMLLabelElement {
  const label = document.createElement("label");
  label.className = "ed-swatch-field";
  label.dataset.prop = title.toLowerCase();
  const name = document.createElement("span");
  name.textContent = title;
  const input = document.createElement("input");
  input.type = "color";
  input.value = /^#[0-9a-fA-F]{6}$/.test(value) ? value : "#141413";
  input.addEventListener("input", () => studio.preview(apply(input.value.toUpperCase(), studio.read())));
  input.addEventListener("change", () => studio.commit(apply(input.value.toUpperCase(), studio.read())));
  label.append(name, input);
  return label;
}

function states(studio: Studio): HTMLElement {
  const box = document.createElement("div");
  box.className = "ed-segment";
  box.dataset.prop = t("ed.state-normal-hover-press-focus-disabled");
  for (const [id, label] of [["rest", t("ed.normal")], ["hover", t("ed.hover-2")], ["active", t("ed.press")], ["focus", t("ed.focus")], ["disabled", t("ed.disabled")]] as const) {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = label;
    button.addEventListener("click", () => studio.state(id));
    box.append(button);
  }
  return box;
}
