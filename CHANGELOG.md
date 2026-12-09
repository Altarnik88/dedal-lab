# Changelog

All notable changes to this project are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project aims to follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed

- README and README.ru rewritten with an architecture overview, a roadmap and fresh screenshots (`docs/assets/`). The media crop presets are named `thumb`, `content` and `full`, as in the code.

## [0.1.0] - 2026-12-08

The first release, tagged v0.1.0.

### Added

- Adapter protocol 1.7.0 with an OpenAPI description, JSON Schemas and test vectors in `protocol/`. Requests to adapters are signed with `ua-sig-v2` (HMAC-SHA256) and protected against replay.
- Admin server (`crates/admin-bff`) and admin interface (`packages/shell`, TypeScript).
- Staff sign-in with password and TOTP, or passkeys. Recovery codes, a repeat check before sensitive actions, and a bootstrap tool for the first owner (`ua-staff-bootstrap`).
- Optional OAuth sign-in with Yandex and Google. Providers are configured through environment variables (`UA_OAUTH_*`, `UA_PASSWORD_LOGIN`). See `.env.example`.
- Roles: owner, administrator, manager, editor, viewer. Staff screen to add and remove logins.
- Products screen driven by the adapter's field list: drafts, before and after preview, publish, rollback, and detection of changes made outside the admin.
- Orders screen: list, order card, status change that refuses stale updates, assignee, messages, cancel, order journal.
- Pages and article editor (Lexical), media upload with sanitizing and crops, review moderation queue.
- Visual product card editor with live preview, publish and rollback.
- Design tokens, templates and font upload with file checks.
- Reference adapters: `crates/site-rust` on PostgreSQL and `fixtures/site-node` on JSON files. `crates/conformance` runs the same scenarios against both.
- Demo stack: `docker compose up` starts PostgreSQL, the admin, and the Acme Store demo storefront (36 products with their own drawings, 10 orders, synthetic data). The admin is served over HTTPS on `localhost:8443`.
- English and Russian interface. English is the default.
- Light and dark theme built on CSS tokens, with a System / Light / Dark switch in the header and one accent colour from `UA_ACCENT` or the adapter's `store.json`. The store name is the header mark and a fitted wordmark on the sign-in screen.
- Storefront-style admin layout: top navigation with the new-orders count and a Menu drawer instead of the sidebar, a shop home (waiting orders with one call to action, catalog facts from the API, collections), the catalog as poster cards with colour filters and a product passport, and orders in a drawer with a five-station status rail and one next-step button.
- Design acceptance pass: the palette covers the whole page, reduced motion reaches every button, the order drawer reads rail, items, customer (phone and email are links), assignee, a cancelled order shows its rail in the error colour, the work queue has no side stripes, and the editor toolbar uses one button family with one brass Publish.
- Find or do palette on `Ctrl+K` / `Cmd+K` (products, orders, pages, settings, screen actions) and a phone bottom bar with search and the primary action.
- Apache-2.0 license, NOTICE with font license references, and a `cargo-deny` policy.
- Layout inspector in the visual editor: photo and info proportion with a stepper and a hint (`split 8 · --ua-l-a: 8 · 707 px`), gaps as space-scale chips, type steps, aspect, and presets instead of the old layout buttons. Edits go to one item, its category or the whole template, are checked on the server, compiled into cascade layers, and can be undone with one step per drag. See `docs/layout.md`.
- Layout preview at 1440 and 390 with publish guardrails (overflow at 390, 44 px targets, AA contrast, line length, page weight, hidden buy button) and one-click fixes; errors block Publish, a heavy page can be confirmed. Immutable layout releases with Restore, a history list that goes to any point, per-scope override counts with reset, a canvas edge handle with column snapping and keyboard steps. The storefront loads the published layout from `/layout/<sha>.css`.
- Journal on `document/v3`: stable block ids, a 12/4 column grid, placements (text, inset, wide, bleed, wrap, drop cap, columns, pull quote, sidebar, sticky story, gallery), presets Longread, Guide in steps, Photo story, Review and Blank, phone restrictions, a legibility guard on the brightness measured at upload (scrim = max(chosen, needed)), Upgrade of v2 articles, and storefront pages `/journal` and `/journal/{slug}`. See `docs/journal.md`.
- Editor toolbar states: clean, unpublished changes, publishing and a failed publish. Publish is brass only while something waits and publishing the live version again does nothing. The Actions sheet at 390 shows the state and holds Undo, Redo, Before and Roll back (which asks twice).

### Changed

- The editor card fields are generic: `material`, `key_spec`, `second_spec` and `category` instead of shop-specific names.
- Product characteristics in the public product list are a generic `specs` list (`label`, `value`, optional `unit`), see `docs/adapters.md` §4. The shell no longer knows shop-specific fields; items without `specs` fall back to the generic flat fields `subtext`, `dimensions`, `weight_label`, `color`, `warranty`, `maker`. The reference adapter `crates/site-rust` emits `specs`.
- Product field layout in the products screen (monospace, multi-line) is decided from the value, not from a list of shop field ids.
- Reference adapter template ids are `main` and `accessory` (product templates of the Acme demo).

### Fixed

- Visual editor: a section edit for all cards of a template was saved under `products` but read under the template id, so it applied to every template and disappeared after reload.

### Security

- No independent security audit has been done.
- The production profile refuses to start without staff authentication, and a release build contains no demo login. CI checks this with `scripts/check-release-symbols.sh`.

### Known gaps

- The audit trail is recorded on the server. There is no audit log screen yet.
- There is no ready-made test harness for third-party adapters.
- The protocol keeps the field names `gas` and `label_ru` for compatibility with protocol 1.6. `gas` holds the product category.

[0.1.0]: https://github.com/Altarnik88/dedal-lab/commits/main
[Unreleased]: https://github.com/Altarnik88/dedal-lab/compare/v0.1.0...HEAD
