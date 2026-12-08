import { t } from "./i18n.ts";
import { speedZone } from "./speed.ts";

export interface GaugeZone {
  from: number;
  to: number;
  name: string;
}

/** One semicircle, 180° at the left to 0° at the right. Zones share endpoints. */
export function gaugeZones(goodKb: number, heavyKb: number, scaleMax: number): GaugeZone[] {
  const ang = (kb: number) => 180 - (Math.min(scaleMax, Math.max(0, kb)) / scaleMax) * 180;
  return [
    { from: ang(0), to: ang(goodKb), name: "good" },
    { from: ang(goodKb), to: ang(heavyKb), name: "heavy" },
    { from: ang(heavyKb), to: ang(scaleMax), name: "bad" },
  ];
}

/** `labels: false` draws the dial without its scale numbers: the 96 px editor button, where they are 2-5 px tall
 *  and unreadable; the full dial in its pop-up keeps them (R9 minor 2: the numbers were visible text the name lacked). */
export function mountGauge(host: HTMLElement, kb: number, goodKb: number, heavyKb: number, labels = true): void {
  host.replaceChildren();
  const scaleMax = Math.max(1000, kb);
  const zones = gaugeZones(goodKb, heavyKb, scaleMax);
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 220 132");
  svg.setAttribute("class", "gauge");
  const zone = speedZone(kb, goodKb, heavyKb);
  svg.setAttribute("role", "img");
  svg.setAttribute("aria-label", `${kb} ${t("speed.kb")}, ${t(`speed.zone.${zoneSlug(zone)}`)}`);
  for (const part of zones) svg.append(arc(part.from, part.to, `gauge-${part.name}`));
  for (const mark of [0, goodKb, heavyKb, scaleMax]) svg.append(tick(mark, scaleMax, labels));
  const ang = 180 - (Math.min(scaleMax, Math.max(0, kb)) / scaleMax) * 180;
  const [x, y] = polar(110, 112, 62, ang);
  const needle = document.createElementNS("http://www.w3.org/2000/svg", "line");
  needle.setAttribute("x1", "110");
  needle.setAttribute("y1", "112");
  needle.setAttribute("x2", x.toFixed(1));
  needle.setAttribute("y2", y.toFixed(1));
  needle.setAttribute("class", "gauge-needle");
  const hub = document.createElementNS("http://www.w3.org/2000/svg", "circle");
  hub.setAttribute("cx", "110");
  hub.setAttribute("cy", "112");
  hub.setAttribute("r", "5");
  hub.setAttribute("class", "gauge-hub");
  svg.append(needle, hub);
  const figure = document.createElement("figure");
  figure.className = "gauge-wrap";
  const reading = document.createElement("div");
  reading.className = "gauge-read";
  const num = document.createElement("b");
  num.textContent = String(kb);
  const word = document.createElement("span");
  word.className = `zone-${zoneSlug(zone)}`;
  word.textContent = t(`speed.zone.${zoneSlug(zone)}`);
  reading.append(num, document.createTextNode(` ${t("speed.kb")} `), word);
  const legend = document.createElement("p");
  legend.className = "gauge-legend";
  legend.textContent = t("speed.legend", { good: goodKb, heavy: heavyKb });
  figure.append(svg, reading, legend);
  host.append(figure);
}

function zoneSlug(zone: string): "good" | "heavy" | "bad" {
  if (zone === "good") return "good";
  if (zone === "heavy") return "heavy";
  return "bad";
}

function polar(cx: number, cy: number, radius: number, deg: number): [number, number] {
  const rad = (deg * Math.PI) / 180;
  return [cx + radius * Math.cos(rad), cy - radius * Math.sin(rad)];
}

function arc(from: number, to: number, className: string): SVGPolylineElement {
  const line = document.createElementNS("http://www.w3.org/2000/svg", "polyline");
  const steps = Math.max(12, Math.ceil(Math.abs(from - to) / 3));
  const points: string[] = [];
  for (let step = 0; step <= steps; step += 1) {
    const deg = from + ((to - from) * step) / steps;
    const [x, y] = polar(110, 112, 78, deg);
    points.push(`${x.toFixed(2)},${y.toFixed(2)}`);
  }
  line.setAttribute("points", points.join(" "));
  line.setAttribute("class", className);
  return line;
}

function tick(kb: number, scaleMax: number, labels: boolean): SVGGElement {
  const group = document.createElementNS("http://www.w3.org/2000/svg", "g");
  const deg = 180 - (Math.min(scaleMax, Math.max(0, kb)) / scaleMax) * 180;
  const [x0, y0] = polar(110, 112, 70, deg);
  const [x1, y1] = polar(110, 112, 86, deg);
  const mark = document.createElementNS("http://www.w3.org/2000/svg", "line");
  mark.setAttribute("x1", x0.toFixed(1));
  mark.setAttribute("y1", y0.toFixed(1));
  mark.setAttribute("x2", x1.toFixed(1));
  mark.setAttribute("y2", y1.toFixed(1));
  mark.setAttribute("class", "gauge-tick");
  const [lx, ly] = polar(110, 112, 96, deg);
  const label = document.createElementNS("http://www.w3.org/2000/svg", "text");
  label.setAttribute("x", lx.toFixed(1));
  label.setAttribute("y", (ly + 3).toFixed(1));
  label.setAttribute("class", "gauge-tick-label");
  label.textContent = String(kb);
  group.append(mark);
  if (labels) group.append(label);
  return group;
}
