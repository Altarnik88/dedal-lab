# Fixtures

Everything here is synthetic. The demo store is called **Acme Store**; its goods, buyers and
photos are invented. Nothing comes from a real shop, and no file contains secrets.

| Path | What it is | Used by |
| --- | --- | --- |
| `catalog/acme-catalog.json` | The demo catalog: 36 goods in 6 categories, each with a card (`specs`) of labelled fields. Generated, do not edit by hand. | `site-fixture` (bundled in the binary), conformance tests |
| `catalog/synthetic-removed.json` | Three rows that an old migration seeded and a later one removed. Kept so a test can prove they are gone. | `admin-bff` migration tests |
| `editor/cards.json` | Three sample product cards with page-weight numbers for the editor and template previews. | `admin-bff` editor tests |
| `moderation/fold-classes.json` | Unicode character classes for the moderation text fold (matching only, stored text is unchanged). | `site-rust`, `site-node`, conformance |
| `site-node/` | A second reference adapter in TypeScript (`@ua/site-node`). It speaks the same protocol as the Rust one and is used to prove that the contract is not tied to one implementation. | conformance tests, `pnpm --filter @ua/site-node test` |
| `synthetic/tiny.jpg` | A 1-pixel-class JPEG for upload tests. | media and editor browser scripts |
| `images/` | One flat drawing per demo product (`01.svg` ... `36.svg`): ink lines on the category tint, one accent detail, no text in the picture. | `site-fixture` via `FIXTURE_IMAGES_DIR` (the demo image sets it) |
| `synthetic/art1/` | Generated sample images and a 3-frame GIF for media upload and animation tests. | media tests |

## Product pictures

`site-fixture` draws a small flat SVG for every product, with no caption in the picture. The demo
image sets `FIXTURE_IMAGES_DIR=/app/fixtures/images`, so the drawings in `fixtures/images/` are used.
To use your own pictures, point `FIXTURE_IMAGES_DIR` at a folder with one file per SKU (`01.svg`,
`02.svg`, ...). A file that exists wins over the built-in drawing; a missing one falls back to it.

## Catalog format

```json
{
  "items": [{
    "sku": "03",
    "name": "Acme Hand Blender 600 W",
    "category": "Kitchen",
    "price": 39,
    "specs": [{
      "field": "price",
      "label": "Price",
      "labels": { "ru": "Цена" },
      "value": "$39",
      "price": true,
      "group": "main"
    }]
  }]
}
```

- `price` is a whole number in the store currency. The demo uses USD; set `FIXTURE_CURRENCY`
  (an ISO 4217 code such as `EUR` or `RUB`) to show another currency. Prices are formatted by
  locale in the admin shell.
- `gas` is a legacy wire name (protocol 1.6) and holds the category. It is not renamed so older
  adapters stay compatible.
- `label` is the field name in the default language (English). `labels` maps other locales to
  their names, for example `{ "ru": "Цена" }`. The older single-language `label_ru` is still
  accepted on input and emitted on output as a deprecated alias when `labels.ru` exists.
- `group` is `"main"` or `"specs"`; the shell translates the group names.

## Regenerate the catalog

```sh
node scripts/gen-acme-catalog.mjs
```

The generator holds the English and Russian field labels and the price conversion. Run it after
editing it, then commit `fixtures/catalog/acme-catalog.json`.

## Use your own data

| Variable | Effect |
| --- | --- |
| `FIXTURE_CATALOG` | Path to a JSON file in the format above. Replaces the bundled demo catalog. |
| `FIXTURE_STORE_NAME` | Store name shown in the admin header and on the storefront. Default `Acme Store`. |
| `FIXTURE_CURRENCY` | ISO 4217 currency code. Default `USD`. |

The admin BFF can override the name and currency with `UA_STORE_NAME` and `UA_CURRENCY`.

## Demo orders

The Rust fixture seeds ten requests with Latin-script buyer names in every phase (new, accepted,
invoice sent, ready, handed over, cancelled). They live in `crates/site-rust/src/orders.rs`.
