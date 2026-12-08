## What changed

<!-- One or two sentences. -->

## Why

<!-- The problem this solves. Link the issue: Fixes #123 -->

## How you tested it

<!-- Commands you ran and what you saw. -->

## Checklist

- [ ] `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace --all-targets` pass.
- [ ] `pnpm --filter @ua/shell check`, `lint`, `test` and `build` pass (if the interface changed).
- [ ] `node scripts/generate-ts.mjs --check` passes (if `protocol/schema` changed).
- [ ] I added or changed a test for this behavior.
- [ ] I updated the docs for any changed command, variable, route or permission.
- [ ] I added a line to `CHANGELOG.md` if users or adapter authors will notice the change.
- [ ] New interface strings are in both `en.ts` and `ru.ts`.
- [ ] No secrets, real customer data or `.env` files are included.
- [ ] I understand my contribution is licensed under Apache-2.0.
