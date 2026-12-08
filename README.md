# Dedal Lab

An open-source admin panel for websites and shops. It talks to your site through a small signed HTTP protocol, so your database and your business rules stay in your own backend.

[![CI](https://github.com/Altarnik88/dedal-lab/actions/workflows/ci.yml/badge.svg)](https://github.com/Altarnik88/dedal-lab/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

![Shop home screen of the admin: waiting orders, facts from the catalog and collections, dark theme, demo data](docs/screenshots/shop-dark-1440.png)

Version 0.1.0 is the first tagged version. No independent security audit has been done (see [Security model](#security-model)).

## Why

- **Bring your own backend.** The admin never opens your database. It calls an adapter, a small HTTP service next to your site. The repository has two reference adapters: one on PostgreSQL and one on JSON files.
- **Staff sign-in is built in.** Password plus TOTP, or passkeys, with recovery codes. Yandex and Google OAuth are optional.
- **Signed calls with a second permission check.** The admin signs every request to the adapter, and the adapter applies its own table of who may do what.
- **Screens for daily work.** Products, orders, pages and articles, media, design templates, review moderation, staff accounts.
- **English and Russian interface.**

## Quick start

You need Docker with Compose v2 and free ports 8080, 8081 and 8443 on localhost.

```bash
git clone https://github.com/Altarnik88/dedal-lab.git
cd dedal-lab
docker compose up
```

The first run builds the image from source (Rust and Node), so it takes much longer than later runs. The stack is ready when the log prints `ua-demo-ready`.

Measured on a Linux machine with 8 cores and a cold Docker build cache: the first run takes about 2.5 minutes to the sign-in screen, almost all of it building the image; starting after the build takes about 6 seconds.

1. Open <https://localhost:8443>. The demo uses a self-signed certificate, so the browser shows a warning. Accept it.
2. The login field is filled with `demo-owner`. Press **Request code**, then **Sign in**. The demo fills in the one-time code for you.
3. Open the demo storefront at <http://localhost:8081> to see the site the admin is editing.

`demo-editor` and `demo-viewer` also exist, with fewer permissions.

The demo data is a synthetic shop called Acme Store: 36 products in 6 categories, each with its own drawing, and 10 orders across all 6 order statuses (New, In progress, Invoiced, Ready for pickup, Delivered, Cancelled).

To stop the demo, press `Ctrl+C`. To stop it and delete its database, run `docker compose down -v`.

The demo is not a production setup. It runs a debug build with a one-time-code login instead of password and TOTP, and its PostgreSQL accepts connections without a password on the internal Docker network. Ports are bound to `127.0.0.1` only. The demo needs no configuration. `.env.example` lists the variables for the demo and for production.

![Catalog as storefront poster cards with colour filters and search, demo data](docs/screenshots/products-light-1440.png)

## Screenshots

All screenshots are taken from the demo stack (the real admin server and the Acme Store adapter), in the light and the dark theme.

| | |
| --- | --- |
| ![Sign-in screen with the store wordmark, light theme](docs/screenshots/sign-in-light-1440.png) | ![Order drawer with the status rail and one next step, dark theme](docs/screenshots/order-dark-1440.png) |
| ![Find or do palette (Ctrl+K) over the shop screen, light theme](docs/screenshots/palette-light-1440.png) | ![Shop screen on a phone with the bottom bar, light theme](docs/screenshots/shop-light-390.png) |
| ![Visual product card editor with the live product page, light theme](docs/screenshots/editor-light-1440.png) | ![Template gallery, light theme](docs/screenshots/templates-light-1440.png) |
| ![Products on a phone, light theme](docs/screenshots/products-light-390.png) | ![Product card editor on a phone, dark theme](docs/screenshots/editor-dark-390.png) |

## Connect your own site

1. Read [docs/adapters.md](docs/adapters.md). It describes the manifest, the signing scheme, and every module route.
2. Start from `fixtures/site-node` (TypeScript, pages only) or `crates/site-rust` (all modules).
3. Point the admin at your adapter with `UA_ADAPTER_URL` and `UA_SITE_ORIGIN`. Production accepts `https` adapters on public addresses only.

`crates/conformance` runs the same HTTP scenarios against both reference adapters. It needs a PostgreSQL database in `DATABASE_URL`:

```bash
cargo test -p conformance --test suite -- --test-threads=1
```

There is no ready-made harness for third-party adapters yet. The suite is the executable spec, and the place to add one.

For production, build the release binary and run it behind a TLS reverse proxy. [docs/ops/deploy.md](docs/ops/deploy.md) has the steps. The first owner is created on the server with `ua-staff-bootstrap`. There is no web route for that.

## Features

| Feature | Status | Notes |
| --- | --- | --- |
| Adapter protocol, OpenAPI 1.7.0 | Available | Signed requests (`ua-sig-v2`), replay protection, idempotency keys. Reference adapters: `crates/site-rust` (PostgreSQL) and `fixtures/site-node` (JSON files). |
| Staff sign-in: password + TOTP, passkeys | Available | Production profile. Includes recovery codes and a repeat check before sensitive actions. The demo uses a one-time code instead. |
| OAuth sign-in (Yandex, Google) | Available | Optional. Configure none, one, or both. |
| Staff accounts and roles | Available | Owner, administrator, manager, editor, viewer. Add and remove logins in the Staff screen. |
| Products | Available | Fields come from the adapter. Drafts with a before/after preview, publish, rollback, and detection of changes made outside the admin. Technical fields need a source, and price edits need a separate permission. |
| Orders | Available | List with search and filters. The order opens in a drawer with a status rail (New, In progress, Invoiced, Ready for pickup, Delivered) and one next-step button. Status change refuses a stale update. Assignee, lines, messages, cancel, order journal. |
| Pages and articles | Available | Page list, draft, publish, archive. Article editor built on Lexical. |
| Media | Available | Uploads are sanitized in a separate process. Crops (`thumb`, `content`, `hero`). Archive is refused while a file is in use. |
| Visual product card editor | Available | Live preview of the product page, publish and rollback. |
| Design tokens, templates, fonts | Available | Font files are checked on upload. Site speed budget view. |
| Review moderation | Available | Queue of items with approve, reject and hide decisions. |
| English and Russian interface | Available | Language switch in the header. The page reloads when you switch. |
| Storefront-style navigation | Available | Top navigation (Shop, Catalog, Orders with the new count, Pages, Editor), a Menu drawer with every section, a shop home with waiting orders, catalog facts and collections, and the catalog as poster cards with a passport. |
| Find or do palette (`Ctrl+K`) | Available | Products, orders, pages, settings and the actions of the current screen. Keyboard only works: arrows, Home, End, Enter, Esc. |
| Phone bottom bar | Available | Under 768 px: search and the primary action of the screen (for example Open order, or Publish with Roll back in the editor). |
| Light and dark theme on CSS tokens | Available | `packages/shell/src/theme/tokens.css`. System, light or dark from the header. One accent colour from `UA_ACCENT` or the adapter's `store.json`. |
| Audit trail | Partial | The server records audit rows for sign-in, permission denials and writes. There is no audit log screen yet. Products and orders have their own journals. |
| Inventory with a movement journal | Planned | |
| CSV import and export with a dry run | Planned | |
| Saved list views, one shared list component | Planned | |
| Permission groups and an audit log screen | Planned | |
| WCAG 2.2 AA pass | Planned | |
| AI Assist on the Grok API | Planned | Optional, off by default, your own `XAI_API_KEY`. |
| Webhooks | Planned | |

## Security model

- Staff passwords are hashed with Argon2id. TOTP secrets are encrypted with AES-256-GCM. Passkeys require user verification.
- The session cookie is `__Host-ua_session` with `Secure`, `HttpOnly` and `SameSite=Strict`.
- Every adapter request is signed with HMAC-SHA256. The adapter rejects replays and applies its own permission table. The browser never signs anything.
- In production the adapter client accepts only `https` and only public addresses. It does not follow redirects.
- A release build contains no demo login. The production profile refuses to start until staff sign-in is configured. CI checks both (`scripts/check-release-symbols.sh`).
- Audit rows do not store request bodies, cookies, signatures or keys.

**No independent security audit has been done.** The checks above are the project's own tests. Read [docs/trust-model.md](docs/trust-model.md) for the full model and [SECURITY.md](SECURITY.md) to report a vulnerability.

## Built with Grok

<!-- TODO: awaiting owner confirmation. Name the parts that were built with Grok Build or Grok Bot, and how. List only what the commit history or the agent logs can show. Do not add numbers. -->

The code base was written with AI coding agents. The instructions the agents work from are in [AGENTS.md](AGENTS.md).

## Roadmap

The Planned rows in the feature table are the roadmap. None of them is in the code today. They will be tracked as GitHub milestones.

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md). Changes are listed in [CHANGELOG.md](CHANGELOG.md). Everyone taking part follows the [Code of Conduct](CODE_OF_CONDUCT.md).

## License

SPDX-License-Identifier: Apache-2.0

Licensed under the Apache License, Version 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).

## Acknowledgements

- [Lexical](https://lexical.dev) powers the article editor.
- [webauthn-rs](https://github.com/kanidm/webauthn-rs) handles passkeys.
- The interface fonts Manrope, Unbounded, IBM Plex Mono and JetBrains Mono are licensed under the SIL Open Font License 1.1. The texts are in `packages/shell/public/fonts/licenses/`.
