# UA-2b evidence map

Parent of this branch is `1f9b2148484e2db801b8b34d435a06db2e0e9404`. `ua-1` at `e87f5e84` and PR #2 are not moved. This map is the test inventory. It is not an acceptance decision.

The decisions in `docs/plan/2026-11-09-ua-2b.md` are the ones the tests follow.

## What a test actually checks

| ID | Named test | Assertion |
|---|---|---|
| P01 | `ua2b_p01_presets_fit_and_drop_metadata` | A 400×100 JPEG with an APP1 Exif marker becomes a 100×100 thumb and the output does not contain `Exif`. A 2000×1000 JPEG contained into content is 1200 on the long side. A 2×2 image at full stays 2×2. Two derives of the same buffer are byte-equal. |
| P02 | `ua2b_p02_crop_and_full_frame_both_fixtures` and `ua2b_n02_crop_range_and_empty_result` | Both fixtures store a full-frame content derivative and a half-width crop as two ids. GET `.../derivatives/content` with no query returns the full-frame bytes, not the crop. The sanitizer test shows the half crop's reencoded bytes differ from the full frame. |
| P03 | `ua2b_p03_same_key_returns_one_derivative` | Same idempotency key, preset, and crop returns the same derivative id on the second POST. Both fixtures. |
| P04 | `bundle.test.ts` and `scripts/media-evidence.mjs` | The media chunk stays in its own file, gzip ≤ 40 KiB, startup excluding pages and media ≤ 150 KiB. The browser script, on the node fixture and the rust fixture, records no `/assets/media-` request before «Медиа» and one after. Derive controls render only when the adapter manifest lists `media.derive`. |
| P05 | `ua2b_p05_derive_audit_has_no_filename_and_503_retries_same_key` and `ua2b_p05_reuses_the_derive_key_after_503_and_sends_no_filename` | A derive that sends `x-filename: secret-name.jpg` audits `created` without that name. Three injected audit faults return 503 and the response body does not contain the media id. The same key then returns 201 and `media_derives` has one row. The shell test sends no filename header and reuses the key across 503 then 200. Thumb of the 2×2 master is 2×2. |
| N01 | `ua2b_n01_derive_requires_capability_and_signature` | Missing signature is 401. Editor `media.derive` is 403. A body flipped after signing is 401. Both fixtures. |
| N02 | `ua2b_n02_unknown_preset_and_bad_crop_store_nothing`, `ua2b_n02_signed_overflow_crop_is_422_and_stores_nothing`, `ua2b_overflow_and_boundary_crops_are_rejected`, and `ua2b_n08_width_px_and_bad_crop_are_422_before_adapter` | Adapter unknown preset and a zero-width crop are 422 and the derivative list stays empty. A direct signed post of `cx=1000000, cw=2147483647` and the same pair on the y axis is 422 `invalid_crop` on both fixtures, the derivative list stays empty, and the full frame plus the `999999,999999,1,1` crop still return 201 as two ids. The same predicate rejects those overflow pairs, a sum of 1000001, zero spans, a negative origin, and a token above `i32::MAX`, and it accepts `0,0,1000000,1000000`. That predicate test is also run in the release profile, where the old `i32` addition accepted the overflow pair. BFF `width_px`, unknown preset, `w: 0`, and a `NaN` token are 422. The adapter write counter does not move. |
| N03 | `ua2b_n03_archived_media_is_not_derived` | Archive then derive is 409 `media_archived`. GET of the master is still 200. Both fixtures. |
| N04 | `ua2b_n04_derive_crash_stores_nothing_and_leaves_the_master` | After a successful upload, a crash script used as the sanitizer returns 502 `sanitizer_crashed`. The adapter write counter does not increase. `media_derives` stays empty. A second GET of the master matches the first. The scratch directory that holds the script does not contain the master bytes. This is not a scan of the rest of the machine. |
| N05 | `ua2_n05_probe_environment_is_empty` | Unchanged. Probe `E` after `env_clear` prints nothing. Derive uses that same `run_framed` spawn. This is not a kernel network-denial test. |
| N06 | `ua2b_n06_derive_requires_csrf` | Derive without the CSRF header is 403 and the adapter write counter stays 0. |
| N07 | `ua2b_n07_v12_fixture_has_no_derive` and `ua2b_n07_old_fixture_hides_derive` | A 1.2 fixture asked for 1.3 answers 1.2.0, does not advertise `media.derive`, and a page create still keeps `summary` `KEEP-ME`. The new BFF on a 1.2 fixture returns 409 `incompatible_adapter` for derive and does not call the adapter. The nested manifest is 1.2.0 without `media.derive`. The staff role list can still contain the capability. |
| N08 | `ua2b_n08_width_px_and_bad_crop_are_422_before_adapter` | Same request as N02's BFF half. `width_px` is 422 `invalid_payload` before any adapter write. |
| C01 | `ua2b_c01_parallel_same_key_one_derivative` | Two concurrent posts, one key, both 201, one id. Both fixtures. |
| C02 | `ua2b_c02_derive_races_archive_without_resurrection` | `race_barrier` holds the first derive and the first archive until both have entered. Derive is 201 or 409. Archive is 200. The master list is empty afterward and GET by id is still 200. The test does not require a particular winner. |
| C03 | `ua2b_c03_two_presets_both_succeed` | Concurrent thumb and full on one master are both 201 and different ids. Both fixtures. |
| M01 | `ua_m01_migration_checksum` and `ua2_m01_media_migration_is_additive` | `migrate()` twice is a no-op. SHA-256 of `0001_init.sql` stays `88291c4ca4fdac88a7a8a7a85ab18ddd02abd1b01214f1c41dba8f1aa9c2eb85`. SHA-256 of `0002_media_upload.sql` is `b8bcd58ec74404d87282d080a464b235adeb3662349de5d9fc21ea5ebfc9bd5c`. The checksum test copies `0001`, `0002`, and `0003`, applies `0004_probe.sql`, then changes that file and expects `VersionMismatch`. `media_uploads` and `media_derives` have no `bytes` or `filename` column. |
| M02 | `ua2b_m02_pinned_ua2a_runtime_keeps_page_and_media_on_v13_fixture` | The test builds admin-bff and admin-media-sanitizer from `1f9b214` into that tree's `target/` and does not edit the tree. Against both 1.3 fixtures, a plain manifest is 1.1.0 without media, `?ua-protocol=1.2` is 1.2.0 with media and without `media.derive`, and `?ua-protocol=1.3` is 1.3.0 with `media.derive`. The frozen binary, which still requests 1.2, creates, reads, and patches a page and keeps `summary` `KEEP-ME` then `KEEP-ME-2`. It uploads, lists, and archives one image through `UA_SANITIZER_BIN` pointed at the frozen sanitizer. `0001` and `0002` match `git show 1f9b214`. `0003` is absent at that commit. |
| B01 | `scripts/check-release-symbols.sh` | Unchanged fail-closed staff gate, sanitizer `--no-default-features`, probe sentinel absent, no hyper/sqlx/tokio/reqwest in the sanitizer tree. |

## Limits that are not assertions

- `env_clear` plus rlimits (CPU 5s, address space 256 MiB, 3 open files) is not a network namespace or seccomp. No test claims the kernel denies sockets.
- A lost BFF response after the adapter commits a derivative can leave that one object. Audit failure returns 503 and withholds the adapter body. The same key retries. There is no cross-store rollback.
- An image inside the byte, side, and pixel caps can still be rejected when the rlimit budget is exhausted.
- ICC profiles are dropped. There is no second EXIF orientation pass.
- The upload fingerprint is still size and lastModified, not the bytes.
- Media publish and derivative publish are renames, without fsync.
- `GET /v1/media/{id}/derivatives/{preset}` with no query returns only the full-frame crop `0,0,1000000,1000000`. A different crop is a different object and needs the four millionths.
- C02's barrier releases both sides once both have entered. It does not freeze the reader until the rename finishes. The allowed outcomes are a committed derivative on a master that ends archived, or derive seeing the archived master and returning 409. The test accepts either.
- N04's filesystem check is the scratch directory of that test, plus `media_derives` and the adapter write counter.
- A crop that is positive in millionths and rounds, with floor origin and ceil far edge, to at least one pixel is stored. `EmptyResult` is the guard when that rectangle is degenerate. `w` or `h` of 0, a sum above 1, and non-finite JSON are 422 before that guard.
- The Node fixture checks preset and crop inside the idempotency reservation. A 422 for that request is stored and the same key replays it. Rust rejects those values before taking the key. Neither path writes derivative bytes.
- The browser derive/crop/lazy trace runs both fixtures at protocol 1.3. The 1.2 hide-derive behavior is the BFF and conformance tests above, not a second browser pass.
