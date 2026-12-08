# UA-4.1 closure

This is a local closure note for draft PR #7. It is not an acceptance or production approval. PR #6 was not moved. Nothing was merged or deployed. GitHub Actions was not run.

## Scope

UA-4.1 sits on the frozen UA-4 branch. It adds three checks to moderation submit:

- One form token can win only one parallel submit. Both fixtures wait on a barrier, then claim the nonce together.
- Stopword matching is a folded substring of `buy-now` and `casino-link`. The fold is NFKC, drop default-ignorable and format characters, NFKD, drop nonspacing marks, apply the shared confusable table, then drop whitespace and dashes. Stored text is not rewritten.
- Database teardown runs one statement per call and reports an error if the database name remains.

The confusable table is `fixtures/moderation/fold-classes.json`. Rust and Node both load it. Each entry names the character and the Latin letter its glyph renders as. Cyrillic у (U+0443) maps to Latin y. Cyrillic dze (U+0455) maps to Latin s. Greek small upsilon (U+03C5) maps to Latin u. Greek capital upsilon (U+03A5) maps to Latin y.

## Tested SHA

`35404acc647254e44fa2580f813d38545e33ce77`

Parent: `aa09c0637024c9da89de9ee22d9a41992995cd57`

The transcript is `docs/evidence/ua41-local-35404ac/local-run.txt`, from `2026-11-09T13:25:15Z` to `2026-11-09T13:26:02Z`. Tool versions in that file: rustc 1.99.1, cargo 1.99.1, Node v22.23.4, pnpm 10.33.4, TypeScript from the shell package, PostgreSQL 16.15. `git status --porcelain` at the start of the run listed only this evidence directory, which had not been committed yet.

## Results

Every command exited 0.

| Command | Result |
| --- | --- |
| `cargo test --offline -p conformance --test suite ua41_ -- --test-threads=1` | 4 passed, 0 failed |
| `cargo test --offline -p conformance --test suite ua4_ -- --test-threads=1` | 20 passed, 0 failed |
| `cargo test --offline --workspace --all-targets -- --test-threads=8` | 160 passed, 0 failed |
| `pnpm --filter @ua/site-node exec tsc --noEmit --pretty false` | exit 0 |
| `pnpm --filter @ua/shell exec tsc --noEmit --pretty false` | exit 0 |

The 160 are adapter-client 13, adapter-protocol 21, admin-bff lib 2, admin-bff integration 31, admin-core 8, sanitizer integration 7, conformance suite 76, and site-rust lib 2. Empty targets are not in that sum.

`bu` + U+0443 + `-now`, `ca` + U+0455 + `ino-link`, `b` + U+03C5 + `y-now`, and `bu` + U+03A5 + `-now` are `422 stopword_hit` on both fixtures. `покупатель` is stored and returned unchanged.

## Retained qualifications

- The confusable table is not full UTS-39. It is the documented list in the shared JSON file and nothing else.
- A stopword hit is a substring of the folded text. It is not a word-boundary or grammar check.
- Captcha remains a local stub. An ephemeral listener accepts nothing during a captcha refusal. That is not a system-wide egress deny.
- A failed mirror insert is still specified as 503 and is not separately fault-injected.
