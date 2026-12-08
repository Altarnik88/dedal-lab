#!/usr/bin/env node
// Generates fixtures/catalog/acme-catalog.json: the synthetic "Acme Store" demo
// catalog (36 neutral goods). Photos are local placeholders rendered by the demo
// site at /assets/catalog/<sku>.svg. No external URLs, no real store data.
import { writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const SOURCE = "synthetic Acme Store demo data";

const categories = {
  Kitchen: { hue: "#E8EEF6", items: [
    ["Electric Kettle 1.7 L", 2490, "1.7 L, 2200 W", "22 × 16 × 24 cm", "1.1 kg", "Brushed steel"],
    ["Toaster 2-Slot", 2990, "850 W, 7 browning levels", "28 × 17 × 19 cm", "1.4 kg", "Matte white"],
    ["Hand Blender 600 W", 3490, "600 W, 2 speeds", "6 × 6 × 38 cm", "0.9 kg", "Graphite"],
    ["Coffee Grinder", 2790, "150 W, 60 g bowl", "10 × 10 × 18 cm", "0.8 kg", "Black"],
    ["Drip Coffee Maker", 5990, "1.25 L, 900 W", "25 × 20 × 33 cm", "2.2 kg", "Black"],
    ["Kitchen Scale", 1290, "up to 5 kg, 1 g step", "20 × 15 × 2 cm", "0.4 kg", "Glass"],
  ]},
  Climate: { hue: "#E7F3EE", items: [
    ["Desk Fan 25 cm", 2190, "35 W, 3 speeds", "28 × 22 × 40 cm", "1.6 kg", "White"],
    ["Ceramic Heater", 3990, "1500 W, thermostat", "18 × 14 × 26 cm", "1.3 kg", "Grey"],
    ["Ultrasonic Humidifier", 4490, "3 L tank, 25 m²", "17 × 17 × 30 cm", "1.0 kg", "White"],
    ["Air Purifier", 9990, "HEPA H13, 30 m²", "22 × 22 × 45 cm", "3.1 kg", "Light grey"],
    ["Tower Fan", 5490, "45 W, timer", "25 × 25 × 92 cm", "3.4 kg", "Black"],
    ["Digital Thermometer", 790, "indoor, humidity", "10 × 2 × 7 cm", "0.1 kg", "White"],
  ]},
  Lighting: { hue: "#F6F1E4", items: [
    ["LED Desk Lamp", 3290, "8 W, 3 colour modes", "16 × 16 × 45 cm", "0.9 kg", "Black"],
    ["Floor Lamp", 6990, "E27, up to 60 W", "30 × 30 × 160 cm", "4.2 kg", "Oak / white"],
    ["Clip Reading Light", 1190, "3 W, USB-C", "8 × 5 × 30 cm", "0.2 kg", "White"],
    ["LED Bulb E27 9 W", 290, "806 lm, 2700 K", "6 × 6 × 11 cm", "0.05 kg", "Frosted"],
    ["Night Light", 690, "0.5 W, light sensor", "7 × 4 × 9 cm", "0.08 kg", "White"],
    ["LED Strip 5 m", 1890, "12 W/m, warm white", "5 m", "0.3 kg", "White"],
  ]},
  Stationery: { hue: "#F3E9EE", items: [
    ["Notebook A5 Dotted", 490, "96 sheets, 100 g/m²", "14.8 × 21 cm", "0.3 kg", "Navy"],
    ["Gel Pen Set (6)", 390, "0.5 mm, 6 colours", "15 × 8 × 1 cm", "0.06 kg", "Assorted"],
    ["Sticky Notes 76 × 76", 190, "4 × 100 sheets", "7.6 × 7.6 cm", "0.2 kg", "Pastel"],
    ["Mechanical Pencil 0.5", 250, "0.5 mm, eraser", "14 cm", "0.01 kg", "Silver"],
    ["Ring Binder A4", 340, "2 rings, 40 mm", "32 × 29 × 5 cm", "0.4 kg", "Grey"],
    ["Highlighter Set (4)", 290, "chisel tip", "12 × 6 × 2 cm", "0.05 kg", "Neon"],
  ]},
  Office: { hue: "#ECEAF6", items: [
    ["Desk Organizer", 1490, "5 compartments", "25 × 12 × 10 cm", "0.6 kg", "Walnut"],
    ["Paper Shredder", 6490, "6 sheets, cross cut", "34 × 20 × 38 cm", "4.5 kg", "Black"],
    ["Stapler 24/6", 590, "up to 25 sheets", "15 × 4 × 7 cm", "0.3 kg", "Black"],
    ["Laminator A4", 3290, "2 rollers, 80–125 µm", "36 × 10 × 6 cm", "1.4 kg", "White"],
    ["Whiteboard 60 × 90", 2890, "magnetic, aluminium frame", "60 × 90 cm", "3.0 kg", "White"],
    ["Monitor Stand", 2190, "up to 20 kg, drawer", "54 × 22 × 10 cm", "1.9 kg", "Bamboo"],
  ]},
  Audio: { hue: "#E6F0F5", items: [
    ["Bluetooth Speaker", 3990, "10 W, 12 h battery", "18 × 7 × 7 cm", "0.5 kg", "Teal"],
    ["Wired Headphones", 1490, "40 mm drivers, 3.5 mm", "18 × 16 × 8 cm", "0.2 kg", "Black"],
    ["USB Microphone", 4990, "cardioid, 48 kHz", "6 × 6 × 18 cm", "0.4 kg", "Black"],
    ["Clock Radio", 2490, "FM, dual alarm", "15 × 9 × 7 cm", "0.4 kg", "White"],
    ["Earbuds Case Charger", 990, "USB-C, 5 W", "7 × 5 × 3 cm", "0.05 kg", "White"],
    ["Bookshelf Speakers (pair)", 11990, "2 × 20 W, Bluetooth", "15 × 20 × 25 cm", "4.8 kg", "Walnut"],
  ]},
};

// Field labels: neutral `label` (English) plus a `labels` map per locale.
const LABELS = {
  article: ["Article", "Артикул"], price: ["Price", "Цена"], category: ["Category", "Категория"],
  condition_display: ["Condition", "Состояние"], maker: ["Maker", "Производитель"], specs: ["Key specs", "Основные параметры"],
  dimensions: ["Dimensions", "Габариты"], weight_label: ["Weight", "Масса"], color: ["Colour", "Цвет"],
  warranty: ["Warranty", "Гарантия"], kit: ["In the box", "Комплектация"], material: ["Material", "Материал"],
  power: ["Power", "Мощность"], description: ["Description", "Описание"],
};
const spec = (field, value, extra = {}) => ({
  field,
  label: LABELS[field][0],
  labels: { ru: LABELS[field][1] },
  value: String(value),
  tech: Boolean(extra.tech),
  locked: Boolean(extra.locked),
  numeric_for_drawing: false,
  price: Boolean(extra.price),
  group: extra.group ?? "specs",
  source: SOURCE,
  status: "confirmed",
});
const slugify = (text) => text.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/(^-|-$)/g, "");

const detailed = {
  "03": { kit: "Blender, 600 ml beaker, whisk, quick start guide", material: "Stainless steel, BPA-free plastic", power: "600 W", description: "Compact hand blender for soups, smoothies and sauces. Two speeds and a detachable steel shaft." },
  "04": { kit: "Grinder, cleaning brush, quick start guide", material: "Stainless steel blades, ABS body", power: "150 W", description: "Blade grinder for coffee beans and spices. One-button pulse control." },
  "13": { kit: "Lamp, USB-C cable, quick start guide", material: "Aluminium, polycarbonate diffuser", power: "8 W", description: "Adjustable LED desk lamp with three colour temperatures and memory of the last brightness." },
};

const usd = (rub) => Math.max(5, Math.round(rub / 90));
const money = (amount) => `$${String(amount).replace(/\B(?=(\d{3})+(?!\d))/g, ",")}`;

const items = [];
let n = 0;
for (const [category, { hue, items: rows }] of Object.entries(categories)) {
  for (const [title, rub, subtext, dimensions, weight, color] of rows) {
    const price = usd(rub);
    n += 1;
    const sku = String(n).padStart(2, "0");
    const name = `Acme ${title}`;
    const condition = n % 7 === 0 ? "Refurbished" : "New";
    const slug = slugify(name);
    const photos = [`assets/catalog/${sku}.svg`];
    const item = {
      sku, slug, name, category, condition, price, photos, subtext, dimensions, color,
      maker: "Acme Corp.", weight_label: weight, bg_hex: hue,
      warranty: condition === "New" ? "24 months" : "12 months",
    };
    const specs = [
      spec("article", sku, { locked: true, group: "main" }),
      spec("price", money(price), { price: true, group: "main" }),
      spec("category", category),
      spec("condition_display", condition),
      spec("maker", "Acme Corp.", { tech: true }),
      spec("specs", subtext, { tech: true }),
      spec("dimensions", dimensions, { tech: true }),
      spec("weight_label", weight, { tech: true }),
      spec("color", color),
      spec("warranty", item.warranty),
    ];
    const more = detailed[sku];
    if (more) {
      Object.assign(item, { kit: more.kit, material: more.material, power: more.power, description: more.description });
      specs.push(
        spec("kit", more.kit, { tech: true }),
        spec("material", more.material, { tech: true }),
        spec("power", more.power, { tech: true }),
        spec("description", more.description, { group: "main" }),
      );
    }
    items.push({
      sku, name, gas: category, condition, price,
      page: `/product/${slug}`,
      revision: 1, poster_stale: n === 5, drift: n === 11,
      item, specs,
    });
  }
}

const out = { captured: "synthetic", source: "Acme Store demo catalog (scripts/gen-acme-catalog.mjs)", items };
writeFileSync(path.join(root, "fixtures/catalog/acme-catalog.json"), `${JSON.stringify(out, null, 2)}\n`);
console.log(`acme catalog: ${items.length} items`);
