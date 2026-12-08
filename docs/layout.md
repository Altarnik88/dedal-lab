# Layout rules

The visual editor stores layout as rules, not as CSS. A rule says "on this node, at this scope and breakpoint, set this property to this step". The server checks every rule, compiles all of them into one stylesheet, and the preview applies it. The storefront's own CSS reads the resulting custom properties, so an empty rule set changes nothing.

## Rule

```json
{"node": "pdp.hero", "scope": {"level": "item", "key": "03"}, "bp": "desktop", "set": {"prop": "split", "value": 8}}
```

| Field | Values |
| --- | --- |
| `node` | A slot of the page template, for example `pdp.hero`, `pdp.gallery`, `pdp.info`, `pdp.title`, `pdp.desc`, `pdp.price`, `pdp.buy`, `pdp.specs` (`GET /api/editor/layout/slots`). |
| `scope.level` | `item`, `category` or `template`. `key` is the SKU, the category or the template id. |
| `bp` | `desktop` or `phone`. |
| `set.prop` | One of the properties below; `value` must be one of its steps. |

A rule is identified by `node|prop|level:key|bp`; writing the same identity again replaces the value. Unknown keys, values outside the steps, a property on the wrong kind of node, and node or scope keys outside `[a-z0-9._-]` are refused with 422 and a list of problems.

## Properties and steps

| Property | Steps | Inherits to phone |
| --- | --- | --- |
| `split` | 3..9 of 12 columns (photo side) | no |
| `order`, `place`, `columns`, `wrap`, `sticky` | fixed lists | no |
| `gap`, `padBlock` | `none`, `2xs`, `xs`, `s`, `m`, `l`, `xl`, `2xl`, `3xl` (the `--ua-space-*` scale) | yes |
| `type` | -1..6 (the `--ua-type-*` / `--ua-lead-*` scale; 4..6 are fluid) | yes |
| `aspect`, `align`, `visible`, `dropCap`, `scrim`, `motion` | fixed lists | yes |

Raw pixel sizes are only accepted through `typePx` on a rule marked `"advanced": true`.

## Resolution

For a property that inherits, the value comes from the first rule found in this order: item at the breakpoint, item desktop, category at the breakpoint, category desktop, template at the breakpoint, template desktop. Properties that do not inherit (`split`, `order`, ...) only use rules of the same breakpoint. The inspector shows where each value comes from ("from Template · desktop") and notes when a narrower scope hides the value you are editing.

## Compiled CSS

`@layer ua-base, ua-template, ua-category, ua-item;` so a narrower scope always wins without `!important`. Desktop-only values sit in `@container ua-page (min-width: 768px)`, phone values in `(max-width: 767px)`. Selectors are `[data-ua-<level>="<key>"] [data-ua-node="<node>"]` and the output is sorted, so the same rules always give the same bytes. `fixtures/layout/golden.json` pins the Rust and TypeScript compilers to the same output (`UA_UPDATE_LAYOUT_GOLDEN=1 cargo test -p admin-bff --lib layout` regenerates it).

## API

| Route | Use |
| --- | --- |
| `GET /api/editor/layout` | `{rev, rules, css, history: {undo, redo}}` for the product draft. |
| `GET /api/editor/layout/slots` | Slot catalog of the product template. |
| `POST /api/editor/layout/ops` | `{rev, group, label, ops: [{op: "set", rule} or {op: "unset", id}]}`. A stale `rev` returns 409 with the current `rev`. |
| `POST /api/editor/layout/undo`, `/redo` | One history step. Writes of the same group by the same person within 800 ms are one step, so a slider drag undoes at once. |

Writes need the `template.write` permission and the CSRF header, like other editor writes, and are written to the audit log.

## Storefront markup

Your product page needs `data-ua-item="<sku>"` on the page root (the preview adds `data-ua-template` and `data-ua-category`), `data-ua-node` on the slots, a `container: ua-page / inline-size` on the page container, and base CSS that reads the variables with your defaults, for example `grid-column: span var(--ua-l-a, 6)`. See `crates/site-rust/src/storefront.rs`.

## Preview and guardrails

The Preview button opens the page at 1440 and 390 for one sample per touched scope (`template|category|sku`). A script in the frame reports facts (boxes, colours, targets, text length, photo size), and the shell turns them into findings:

| Finding | Level | Fix |
|---|---|---|
| Sideways scroll or a node wider than its column at 390 | error | the largest type step that fits |
| Target under 44 px on phone (24 px on desktop) | error | none, shown on the node |
| Text contrast under AA (3:1 for large bold text) | error | ink colour |
| Hidden buy button | error | Show it (removes the hiding rule) |
| Line length outside 35 to 90 characters | warning | none |
| Page weight over 350 KB | warning | a flatter photo aspect |
| Page weight over 700 KB | error, can be confirmed | a flatter photo aspect |

Page weight is the first visit of the sample plus the change of the photo box: `kb = first_kb + photo(current) - photo(base)`, `photo = w * h * 4 * 0.1 / 1024`. Reports are stored in `ly_guard_reports` keyed by draft, revision, CSS hash, sample and width. Publish needs a fresh report for every touched scope at both widths and no error; a weight error passes with `confirm_weight`. Warnings never block.

## Releases and delivery

A publish writes an immutable row to `ly_releases` (a trigger refuses updates) and sends the compiled CSS to the adapter with `PUT /v1/design/layout` (capability `layout.publish`). The storefront links it as `<link rel="stylesheet" href="/layout/<sha>.css" data-ua-layout>`; the path differs from ARCH `/layout.<sha>.css` because axum matches whole path segments. Restore of release N makes a new release with the rules of N, so its CSS and hash are the same and nothing is overwritten.

The toolbar counts layout edits as unpublished changes. While they wait, Publish opens the preview, and the preview's Publish also ships waiting style drafts.

## History

Every edit is an op group in `ly_ops` with its inverse; writes of one group within 800 ms are one step, and one edge drag is one step however long it takes. The history list goes to any point; undoing a step someone else touched later is refused.

## Slots

Slots come from the adapter (`GET /v1/templates/{id}/slots`) with a 60 s cache, then the last good answer, then the seed in `0013_layout.sql`. The Node reference adapter does not speak protocol 1.7 yet and always gets the seed.

## Notes

The site weight gauge counts the layout stylesheet (`Layout CSS +N`). Journal layouts (`document/v3`) use the same pipeline, see `docs/journal.md`.

A page-level sideways overflow at 390 has no single one-click fix; the guard points at the widest node.
