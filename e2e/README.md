# Browser gates

Playwright scripts that drive the real admin shell against a local stack. They are the accessibility and layout gates the project is held to: **axe-core 4.14.0 with every rule enabled** (AAA contrast is reported, not counted), a 44 px touch target check on phones (360 and 390), forced-hover contrast on every control, and an end-to-end font flow.

## Run

```sh
cargo build --workspace
pnpm install && pnpm --filter @ua/shell build        # the stack serves packages/shell/dist
cd e2e && npm install && npx playwright install chromium   # or set CHROME=/path/to/chromium

# 1. a stack on throwaway databases (needs openssl, psql and a PostgreSQL you may create databases in)
UA_PG=postgres://user:password@127.0.0.1:5432 node stack.mjs &

# 2. the gates (they read the stack from $UA_STACK, default <tmp>/ua-e2e-stack/stack.json; results go to e2e/out or $OUT)
node seed-journal.mjs                       # four articles, published, through the admin UI
node acc.mjs                                # 18 screens x 1440/390/360 x light/dark, exit 1 if anything is counted
node wf2.mjs light en pass                  # phone bar and Check result at 390 (also: dark ru quiet)
node wfa.mjs light 1440 "Family Name" /path/to/font.ttf   # font flow, use an open-licence font not installed on this machine
node hover-forced.mjs dark 390              # forced :hover on a button, picker width
```

Restart `stack.mjs` (fresh databases) before each gate that edits data (`wf2`, `wfa`), then run `seed-journal.mjs` again. Credentials never live in these files: the database URL comes from `UA_PG`, the dev stack uses the fixture's fixed demo signing key, the login code is read from the stack's one-time-code file.
