# AGENTS.md

This repository is Dedal Lab, an admin panel for websites and shops. It talks to a site only through an adapter (`docs/adapters.md`). Keep site-specific auth, orders, reviews, and purchase policy in the adapter, not in this tree.

## What is authoritative

- Page content is written only by the site adapter. The BFF stores sessions, audit, settings, and a read-only page mirror refreshed from adapter responses.
- `protocol/schema` is the source for generated Rust (`crates/adapter-protocol/src/generated.rs`) and TypeScript (`packages/protocol-types/src/generated.ts`).
- Staff demo login exists only with Cargo feature `dev-login` and `debug_assertions`. A release binary must not contain the dev-login sentinel. Production refuses dev login. Production starts only when `UA_FACTOR_KEY`, `UA_WEBAUTHN_RP_ID`, an https WebAuthn origin, and `UA_CLIENT_IP_HEADER` are set. The first owner is created by `ua-staff-bootstrap`, not by a web route.
- The production adapter client rejects loopback, private, and link-local addresses, DNS rebinding, and redirects. `FixtureClient` exists only in debug builds with `test-resolver`, and only for one loopback socket.

## Checks

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-targets
bash scripts/check-release-symbols.sh
pnpm install
pnpm --filter @ua/shell check
pnpm --filter @ua/shell lint
pnpm --filter @ua/shell test
pnpm --filter @ua/shell build
pnpm --filter @ua/shell test:bundle
pnpm --filter @ua/site-node test
node scripts/generate-ts.mjs --check
```

`DATABASE_URL` defaults to a local PostgreSQL 16 socket for the `ubuntu` role. CI sets a TCP URL.

UA-1 is not a finished admin and not a security pass. Independent review is still required.
