# Contributing to Dedal Lab

Bug reports, fixes, documentation changes and new adapters are welcome. This file explains how to build the project, which checks must pass, and what a good pull request looks like.

Everyone taking part follows the [Code of Conduct](CODE_OF_CONDUCT.md). To report a security problem, do not open an issue. Follow [SECURITY.md](SECURITY.md).

## Before you start

- For a bug, search the open issues first, then open one with the bug report form.
- For a feature or a larger change, open an issue with the feature request form before you write code. A short agreement up front saves a rewrite later.
- Small fixes (typos, a wrong command in the docs, a failing test) can go straight to a pull request.
- Site-specific logic belongs in an adapter, not in this tree. The admin talks to a site only through the adapter protocol ([docs/adapters.md](docs/adapters.md)). Auth rules for your shop, order handling and purchase policy stay in the adapter.

## Set up

You need:

| Tool | Version | Where it comes from |
| --- | --- | --- |
| Rust | 1.99.1 | `rust-toolchain.toml`. rustup installs it on the first `cargo` call. |
| Node.js | 22 | The version CI uses. |
| pnpm | 10.34.6 | `pnpm/action-setup` in CI uses this version. |
| PostgreSQL | 16 | CI runs `postgres:16`. The Rust tests and the conformance suite need a database. |
| `woff2` | any | Font tests decode WOFF2 with `/usr/bin/woff2_decompress`. On Debian and Ubuntu: `sudo apt-get install woff2`. Set `UA_WOFF2_DECOMPRESS` to use another path. |

Point the tests at a database through `DATABASE_URL`. CI uses this one:

```bash
export DATABASE_URL=postgres://postgres:postgres@127.0.0.1:5432/postgres
```

Without `DATABASE_URL`, the tests use a local PostgreSQL 16 socket and the `ubuntu` role.

Install the JavaScript dependencies:

```bash
pnpm install --frozen-lockfile
```

To run the demo stack instead of the tests, see Quick start in the [README](README.md).

## Repository layout

| Path | What is there |
| --- | --- |
| `crates/admin-bff` | The server the browser talks to: sessions, staff sign-in, audit, signed calls to the adapter. Also the `ua-staff-bootstrap` binary. |
| `crates/adapter-protocol`, `crates/adapter-client` | Protocol types and signing, and the HTTP client that calls adapters. |
| `crates/admin-core` | Roles, permissions, boot rules, TOTP. |
| `crates/site-rust` | Reference adapter on PostgreSQL. Runs as `site-fixture` in the demo. |
| `crates/conformance` | The same HTTP scenarios run against both reference adapters. |
| `crates/admin-media-sanitizer`, `crates/admin-font-intake` | Separate processes that clean uploaded images and check font files. |
| `fixtures/site-node` | Reference adapter on JSON files (TypeScript). |
| `fixtures/catalog` | The synthetic Acme Store catalog. |
| `packages/shell` | The admin interface (TypeScript, no framework). Translations are in `src/locales/`. |
| `protocol` | OpenAPI file, JSON Schemas and test vectors. |
| `docs` | Adapter contract, trust model, deployment notes. |

## Checks

Run these before you push. CI runs the same commands.

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-targets
bash scripts/check-release-symbols.sh
pnpm --filter @ua/shell check
pnpm --filter @ua/shell lint
pnpm --filter @ua/shell test
pnpm --filter @ua/shell build
pnpm --filter @ua/shell test:bundle
pnpm --filter @ua/site-node test
node scripts/generate-ts.mjs --check
```

Notes:

- `scripts/check-release-symbols.sh` builds a release binary and fails if it contains the demo login. It takes a while.
- If `woff2_decompress` is missing, the WOFF2 font test prints `SKIP` and passes. CI sets `UA_REQUIRE_WOFF2=1`, which turns the skip into a failure. Set it too if you touch font code.
- The browser checks in `scripts/*-evidence.mjs` run in CI with Playwright. Run them locally only if you change the shell or the session code.

## Changing the protocol

`protocol/schema` is the source for the generated types in `crates/adapter-protocol/src/generated.rs` and `packages/protocol-types/src/generated.ts`. Do not edit the generated files by hand.

1. Change the schema and `protocol/openapi.yaml` together.
2. Run `node scripts/generate-ts.mjs` to rewrite the TypeScript file. A unit test in `adapter-protocol` compares the Rust file with the schema.
3. Update `docs/adapters.md` and add or change a scenario in `crates/conformance`. Run it against every reference adapter that supports the feature.

## Translations

The interface strings live in `packages/shell/src/locales/en.ts` and `ru.ts`. English is the default. Add every new string to both files. A missing key falls back to English.

## Pull requests

- Keep one change per pull request.
- Say what changed and why, and how you tested it. The pull request template asks for this.
- Add or update a test for each behavior change. For a bug fix, the test should fail without the fix.
- Update the docs when you change a command, a variable, a route or a permission.
- Add a line to the Unreleased section of [CHANGELOG.md](CHANGELOG.md) for any change a user or an adapter author would notice.
- Do not commit secrets, real customer data, or a `.env` file. `.env.example` holds placeholders only.
- By submitting a pull request you agree that your contribution is licensed under the Apache License 2.0, as described in section 5 of the license.

## Security-sensitive code

Changes to sign-in, sessions, signing, the adapter client, or upload handling get a closer review. Explain the threat you considered in the pull request description. Do not weaken a check to make a test pass.
