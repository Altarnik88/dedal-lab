# Journal

The journal is the magazine part of the storefront: articles on a 12-column grid (4 on phone) with
placements, presets and the same rules, history, guard and releases as the product layout
(`docs/layout.md`). Articles are pages with a `document/v3` body.

## document/v3

A v3 document is `{"schema": "document/v3", "preset", "rubric", "blocks": [...]}`. Every block has a
stable id (`blk_` + 8 base32 characters, assigned once on creation or upgrade, never renumbered), so
layout rules keep pointing at the same block after text edits. Block types:

| Block | What it is | Layout node |
| --- | --- | --- |
| `hero` | picture with the title, lede and a scrim | `<id>` |
| `run` | text run: paragraphs, optional wrapped figures (`<id>.<fig>`) | `<id>`, `<id>.<fig>` |
| `figure` | one picture with alt and an optional caption | `<id>` |
| `quote` | pull quote with a source | `<id>` |
| `gallery` | 2 to 4 pictures, arrangement `even` or `lead` | `<id>` |
| `row` | text beside a sidebar (`aside`: dated items) | `<id>`, `<id>.text`, `<id>.aside` |
| `steps` | sticky story: one picture, steps scrolling beside it | `<id>` |

v2 block types (heading, paragraph, quote, table, cta) are accepted inside a v3 document as they are.
Pictures must have a stored full-frame `content` derivative; the editor makes it before create.

## Placements

Settings a block takes (all compile to CSS variables in cascade layers, see `docs/layout.md`):

- place: text (columns 3 to 11), inset, wide, bleed;
- wrap left or right for a figure in a run (42 % width);
- drop cap 2 or 3 lines; 2 or 3 columns for a run;
- photo shape (1:1 to 21:9), text box top / middle / bottom, scrim auto / soft / strong, type step.

Phone (390) restrictions, enforced by the compiler and the storefront CSS: one column, no wrap (the
picture takes the full width), no sticky pictures, a drop cap is at most 2 lines.

## Presets

New article offers Longread, Guide in steps, Photo story, Review and Blank. A preset is a skeleton
document plus template-level rules in the journal draft (`ly_rules`, draft `journal`). The first
journal layout release needs one checked article per preset: the release gate refuses with
"Not checked yet: Preset Review · 1440, 390" until each has been checked.

## Legibility guard

At upload the bff measures an 8 by 8 brightness grid of the picture (the brightest pixel per cell, so a lamp counts) (`media_luma`, migration 0015) and
stamps it into the hero block on every save; a client value is never trusted. Check computes the scrim
a title needs for 4.5:1 over the brightest cell under the text box and the storefront applies
`scrim = max(chosen, needed)`. The inspector shows `needed 0.80 · 4.5:1` and
`applied 0.80 (raised from Soft · 0.38)`.

A hero whose picture has no grid (stored before 0015) is an error at both widths: "the brightness of
the picture under the title is not measured". The fix "Measure brightness" derives the picture again,
the bff notes the grid (also when the derivative already exists), and Check is clean.

## v2 articles

A v2 article opens with a card: "This article is document/v2 (N blocks): one column, as before." and
the button Upgrade to the Journal grid. Upgrade (`POST /api/journal/upgrade`) assigns ids once, joins
consecutive paragraphs into runs, turns pictures into figures (alt and caption kept) and proposes a
place per v2 image layout (full to wide, left/right to inset, center to text) as item rules. It is
one history step. Before the upgrade the storefront renders the article in a 720 px legacy column.

## Storefront

`GET /journal` lists published articles, `GET /journal/{slug}` renders one, `GET /media/{id}` serves the
full-frame picture of media referenced by a page. Light and dark follow `prefers-color-scheme`. The
page has no script; the published layout comes from `/layout/<sha>.css`.

Fonts follow the site's design system: the Journal reads `--ua-font-sans` and `--ua-font-mono` of the
latest published design version (before the first publication, the shipped design) and sets them as
`--uj-font` and `--uj-mono`; `system-ui` and `ui-monospace` stay only as fallbacks in the stack. On
the demo site that is Manrope for text and IBM Plex Mono for captions, kickers and dates, both built
in under the SIL Open Font License 1.1 (texts in `packages/shell/public/fonts/licenses/`). Built-in
faces are served by `GET /fonts/{file}` with `Access-Control-Allow-Origin: *`, because the editor
preview runs with an opaque origin and fonts load in CORS mode; the bff asset proxy passes the same
header for font files. A font uploaded to the design system reaches the Journal too: its faces are
served as `GET /fonts/u-{first 16 hex of sha256}.woff2` from the stored upload, and the stack puts the
site's built-in family right after it (`'Uploaded', 'Manrope', system-ui, sans-serif`), so a file that
does not load falls back to the site font, not the system one.

## Known deviations

- Sidebar items are an `aside` list inside `row`, not separate ARCH blocks.
- Sticky story keeps one picture; the proto swaps pictures per step.
- The drop cap is a floated first letter, not `initial-letter`: Chrome drops `initial-letter` on
  relayout when a float shares the flow.
- Draft media is served by id to staff previews through the bff asset proxy (rasters only, by magic
  bytes).
