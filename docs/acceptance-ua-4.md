# UA-4 acceptance map

Protocol 1.5 is additive. The adapter is the only writer of moderation items. The BFF mirror stores `item_id`, `revision`, `status`, and `reason_code` only. Captcha is a local stub. Synthetic authors are `guest-1` and `user-fixture`. Client keys use the `ip-fixture-` prefix. Stopwords are the case-sensitive substrings `buy-now` and `casino-link`.

This map is evidence for the named tests. It is not an acceptance claim.

| ID | Test | What it shows |
| --- | --- | --- |
| P01 | `ua4_p01_pending_item_lists_and_gets` plus the browser script | A pending item is listed and opened on both fixtures. The staff screen lists it. |
| P02 | `ua4_p02_approve_is_audited_and_public` and `ua4_n01_bff_missing_csrf_does_not_decide` | Approve is audited once. Public read returns the body. The mirror row has no body, note, or author. |
| P03 | `ua4_p03_reject_hide_and_unknown_reason` | Reject and hide persist. An unknown reason is 422 and does not change status. |
| P04 | `ua4_p04_moderation_chunk_stays_within_40kb` and `scripts/moderation-evidence.mjs` | The queue chunk is separate and at most 40 KiB gzip. The screen opens one item and «Следующий» shows the other. |
| P05 | `ua4_p05_rate_limit_stores_nothing` | The third success over the fixture limit is 429 and is not stored. The refusal is audited. |
| P06 | `ua4_p06_honeypot_time_trap_and_stopword` | Honeypot, a short fill, and a stopword are 422 and store nothing. |
| P07 | `ua4_p07_captcha_stub_pass_fail_and_disabled` | Disabled needs no token. Pass accepts only `stub-pass`. Fail rejects every token. |
| N01 | `ua4_n01_viewer_unsigned_and_csrf` and `ua4_n01_bff_missing_csrf_does_not_decide` | Viewer and unsigned adapter calls do not decide. Missing CSRF is 403 and does not call the adapter. An editor cannot decide. |
| N02 | `ua4_n02_second_decide_is_already_decided` | A later hide of an approved item is 409 `already_decided`. Status stays approved. |
| N03 | `ua4_n03_v14_fixture_hides_moderation` and the browser script | A 1.4 fixture has no queue module. Decide is 409 `incompatible_adapter`. The frozen client path stays covered by M02 and the existing editor and document scripts. |
| N04 | `ua4_n04_extra_field_and_wrong_type_store_nothing` | An extra field and `text/plain` are 422 and store nothing. |
| N05 | `ua4_n05_captcha_secret_is_not_exposed` | The setting response is `{configured: bool}`. A raw secret is 422 and is not echoed. A secret ref is not echoed. |
| N06 | `ua4_n06_captcha_stub_accepts_no_connection` | The stub sources contain no HTTP client. An ephemeral listener accepts nothing while a captcha refusal runs. This is not a system-wide egress deny. |
| C01 | `ua4_c01_parallel_decide_has_one_winner` | A two-party barrier produces one 200 and one 409. The store matches the 200. |
| C02 | `ua4_c02_same_key_does_not_decide_twice` | The same key and body replay one revision and one audit. A different body is 409. |
| C03 | `ua4_c03_parallel_submit_stops_at_the_limit` | Three blocked submits with limit 2 store two items. The rest are 429. |
| M01 | `ua4_m01_migrations_match_frozen_ua3b` | Migrations 0001–0004 match `eaa4f599`. `0005_moderation_mirror.sql` adds a mirror with no body column. |
| M02 | `ua4_m02_pinned_ua3b_runtime_keeps_page_media_and_document` | The `eaa4f599` admin binary, speaking 1.4 to these fixtures, still validates a document, creates the page, and derives media. |
| B01 | fmt, clippy, debug and release tests, Node, shell, bundle, and the browser jobs | Existing gates stay, and CI runs `scripts/moderation-evidence.mjs`. |

Departures recorded in `docs/plan/2026-11-09-ua-4.md` stand: mirror failure is 503, signal refusals are not a comment policy, captcha is the local stub, and protocol 1.6 is rejected.

After the source review of `9b79d30`, the time trap is a server-issued HMAC form token. The server measures elapsed time from the token's issued-at. `filled_ms` is ignored, including fractional values. A token is single-use, expires after 15 minutes, and must be at least 3000 ms old. The honeypot field must be absent or exactly `""`. Stopword matching uses `fixtures/moderation/fold-classes.json`: NFKC, drop default-ignorable and format characters, NFKD, drop nonspacing marks, then a small Latin-Cyrillic-Greek skeleton that is not UTS-39 (each entry is documented in the table; Cyrillic у maps to Latin y). Hangul fillers U+115F, U+1160, U+3164, and U+FFA0 are ignorable. Whitespace and dashes are removed before the substring check. Stored text is not rewritten. C0 controls other than tab, LF, and CR are 422 `invalid_payload` before idempotency. The per-key quota remains, and an actor-wide ceiling of four times that limit stops unlimited client-key rotation. A new client key still gets its own per-key quota until that ceiling.
