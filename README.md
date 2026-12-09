<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/hero-dark-1440.png">
  <img src="docs/assets/hero-light-1440.png" alt="Dedal Lab shop home screen: waiting orders, catalog facts and collections, demo data" width="100%">
</picture>

# Dedal Lab

**An open-source admin panel for websites and shops. Your database stays in your backend.**

[Quick start](#quick-start) · [Connect your site](#connect-your-site) · [Features](#features) · [Architecture](#architecture) · [Security](#security-model) · English · [Русский](README.ru.md)

[![CI](https://github.com/Altarnik88/dedal-lab/actions/workflows/ci.yml/badge.svg)](https://github.com/Altarnik88/dedal-lab/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Version](https://img.shields.io/badge/version-0.1.0-C89B3C.svg)](CHANGELOG.md)
[![Rust](https://img.shields.io/badge/Rust-1.99-orange.svg)](rust-toolchain.toml)
[![TypeScript](https://img.shields.io/badge/TypeScript-shell-3178C6.svg)](packages/shell)
[![PostgreSQL](https://img.shields.io/badge/PostgreSQL-16-336791.svg)](compose.yaml)

</div>

Dedal Lab gives the people who run a site a fast, readable place to work: products, orders, pages, media, design and reviews. It talks to your site through a small signed HTTP protocol, so your data and your business rules never leave your own backend.

Version 0.1.0 is the first tagged version. No independent security audit has been done (see [Security model](#security-model)).

## Highlights

- **Bring your own backend.** The admin never opens your database. It calls an adapter, a small HTTP service next to your site. Two reference adapters are included: PostgreSQL and JSON files.
- **Staff sign-in is built in.** Password plus TOTP, or passkeys, with recovery codes. Yandex and Google OAuth are optional.
- **Signed calls, second permission check.** The admin signs every request to the adapter, and the adapter applies its own table of who may do what.
- **Screens for daily work.** Products, orders, pages and articles, media, design templates, review moderation, staff accounts.
- **Works on a phone.** Under 768 px a bottom bar holds search and the main action of the screen.
- **Light and dark theme, English and Russian interface.**

## Quick start

You need Docker with Compose v2 and free ports 8080, 8081 and 8443 on localhost.

```bash
git clone https://github.com/Altarnik88/dedal-lab.git
cd dedal-lab
docker compose up
```

The first run builds the image from source (Rust and Node), so it takes several minutes. The stack is ready when the log prints `ua-demo-ready`.

1. Open <https://localhost:8443>. The demo uses a self-signed certificate, so the browser shows a warning. Accept it.
2. The login field is filled with `demo-owner`. Press **Request code**, then **Sign in**. The demo fills in the one-time code for you.
3. Open the demo storefront at <http://localhost:8081> to see the site the admin is editing.

`demo-editor` and `demo-viewer` also exist, with fewer permissions. The demo data is a synthetic shop called Acme Store: 36 products in 6 categories and 10 orders in all 6 order statuses.

To stop the demo press `Ctrl+C`. To stop it and delete its database run `docker compose down -v`. If a port is taken, set `UA_HTTP_PORT`, `UA_HTTPS_PORT` or `UA_STOREFRONT_PORT`, for example `UA_HTTPS_PORT=9443 docker compose up`.

The demo is not a production setup. It runs a debug build with a one-time-code login instead of password and TOTP, and its PostgreSQL accepts connections without a password on the internal Docker network. Ports are bound to `127.0.0.1` only. `.env.example` lists the variables for the demo and for production.

## Screenshots

All screenshots come from the demo stack (the real admin server and the Acme Store adapter).

| Catalog as poster cards | Order drawer, dark theme |
| --- | --- |
| ![Catalog as storefront poster cards with colour filters and search](docs/assets/catalog-light-1440.png) | ![Order drawer with the status rail and one next step](docs/assets/order-dark-1440.png) |
| **Visual product card editor** | **Find or do palette (Ctrl+K)** |
| ![Visual product card editor with the live product page](docs/assets/editor-light-1440.png) | ![Find or do palette over the shop screen](docs/assets/palette-light-1440.png) |

On a phone (390 px wide):

| Shop | Catalog | Order, dark | Editor |
| --- | --- | --- | --- |
| <img src="docs/assets/shop-light-390.png" alt="Shop screen on a phone with the bottom bar" width="200"> | <img src="docs/assets/catalog-light-390.png" alt="Catalog on a phone" width="200"> | <img src="docs/assets/order-dark-390.png" alt="Order drawer on a phone, dark theme" width="200"> | <img src="docs/assets/editor-light-390.png" alt="Product card editor on a phone" width="200"> |

## Architecture

```text
Browser (admin shell, TypeScript)
   |  HTTPS, session cookie
   v
admin-bff (Rust, PostgreSQL)           staff, sessions, drafts, journals
   |  signed HTTP, ua-sig-v2
   v
Site adapter (your service)            applies its own permission table
   |
   v
Your database
```

| Part | Where | What it does |
| --- | --- | --- |
| Admin shell | `packages/shell` | The browser interface in TypeScript. The article editor is built on Lexical. |
| Admin server | `crates/admin-bff` | Staff sign-in, sessions, drafts, journals. Signs every call to the adapter. |
| Protocol | `protocol/`, `crates/adapter-protocol` | OpenAPI 1.7.0, JSON Schemas, signature test vectors. |
| Reference adapters | `crates/site-rust`, `fixtures/site-node` | PostgreSQL and JSON-file adapters. `crates/conformance` runs the same scenarios against both. |
| Media and fonts | `crates/admin-media-sanitizer`, `crates/admin-font-intake` | Uploads are sanitized and font files are checked in separate processes. |

## Connect your site

1. Read [docs/adapters.md](docs/adapters.md). It describes the manifest, the signing scheme, and every module route.
2. Start from `fixtures/site-node` (TypeScript, pages only) or `crates/site-rust` (all modules).
3. Point the admin at your adapter with `UA_ADAPTER_URL` and `UA_SITE_ORIGIN`. Production accepts `https` adapters on public addresses only.

The conformance suite needs Rust (installed from `rust-toolchain.toml`), Node.js 22 with pnpm 10, the `woff2` package, and a PostgreSQL 16 server you may create databases in:

```bash
pnpm install --frozen-lockfile
export DATABASE_URL=postgres://postgres:postgres@127.0.0.1:5432/postgres
cargo test -p conformance --test suite -- --test-threads=1
```

There is no ready-made harness for third-party adapters yet. The suite is the executable spec, and the place to add one.

For production, build the release binary and run it behind a TLS reverse proxy. [docs/ops/deploy.md](docs/ops/deploy.md) has the steps. The first owner is created on the server with `ua-staff-bootstrap`. There is no web route for that.

## Features

| Feature | Status | Notes |
| --- | --- | --- |
| Adapter protocol, OpenAPI 1.7.0 | Available | Signed requests (`ua-sig-v2`), replay protection, idempotency keys. |
| Staff sign-in: password + TOTP, passkeys | Available | Recovery codes and a repeat check before sensitive actions. The demo uses a one-time code instead. |
| OAuth sign-in (Yandex, Google) | Available | Optional. Configure none, one, or both. |
| Staff accounts and roles | Available | Owner, administrator, manager, editor, viewer. |
| Products | Available | Fields come from the adapter. Drafts with a before/after preview, publish, rollback, and detection of changes made outside the admin. Price edits need a separate permission. |
| Orders | Available | Search and filters. The order opens in a drawer with a status rail (New, In progress, Invoiced, Ready for pickup, Delivered) and one next-step button. A stale status change is refused. Assignee, lines, messages, cancel, journal. |
| Pages and articles | Available | Draft, publish, archive. Article editor built on Lexical. |
| Media | Available | Uploads are sanitized in a separate process. Crops (`thumb`, `content`, `full`). A file in use cannot be archived. |
| Visual product card editor | Available | Live preview of the product page, layout inspector, publish and rollback. |
| Design tokens, templates, fonts | Available | Font files are checked on upload. Site speed budget view. |
| Review moderation | Available | Queue with approve, reject and hide decisions. |
| Find or do palette (`Ctrl+K`) | Available | Products, orders, pages, settings and the actions of the current screen. Works from the keyboard. |
| Audit trail | Partial | The server records audit rows for sign-in, permission denials and writes. There is no audit log screen yet. Products and orders have their own journals. |

## Roadmap

None of these is in the code today. They will be tracked as GitHub milestones.

- [ ] Inventory with a movement journal
- [ ] CSV import and export with a dry run
- [ ] Saved list views, one shared list component
- [ ] Permission groups and an audit log screen
- [ ] WCAG 2.2 AA pass
- [ ] Webhooks
- [ ] Optional AI Assist, off by default, with your own API key

## Security model

- Staff passwords are hashed with Argon2id. TOTP secrets are encrypted with AES-256-GCM. Passkeys require user verification.
- The session cookie is `__Host-ua_session` with `Secure`, `HttpOnly` and `SameSite=Strict`.
- Every adapter request is signed with HMAC-SHA256. The adapter rejects replays and applies its own permission table. The browser never signs anything.
- In production the adapter client accepts only `https` and only public addresses. It does not follow redirects.
- A release build contains no demo login. The production profile refuses to start until staff sign-in is configured. CI checks both (`scripts/check-release-symbols.sh`).
- Audit rows do not store request bodies, cookies, signatures or keys.

**No independent security audit has been done.** The checks above are the project's own tests. Read [docs/trust-model.md](docs/trust-model.md) for the full model. To report a vulnerability, follow [SECURITY.md](SECURITY.md).

## Built with Grok

The code base was written with AI coding agents. The instructions the agents work from are in [AGENTS.md](AGENTS.md).

## Contributing

Bug reports, fixes and new adapters are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) first. Changes are listed in [CHANGELOG.md](CHANGELOG.md). Everyone taking part follows the [Code of Conduct](CODE_OF_CONDUCT.md).

## License

Licensed under the Apache License, Version 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).

## Acknowledgements

- [Lexical](https://lexical.dev) powers the article editor.
- [webauthn-rs](https://github.com/kanidm/webauthn-rs) handles passkeys.
- The interface fonts Manrope, Unbounded, IBM Plex Mono and JetBrains Mono are licensed under the SIL Open Font License 1.1. The texts are in `packages/shell/public/fonts/licenses/`.
