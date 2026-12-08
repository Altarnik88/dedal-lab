# UA-2a evidence map

Parent of this branch is `e87f5e8451c374216812edbab5cb2416c3639884`. UA-1 branch `ua-1` is unchanged. This map is the test inventory. It is not an acceptance decision.

## What a test actually checks

| ID | Named test | Assertion |
|---|---|---|
| P01 | `ua2_p01_jpeg_reencode_drops_app1` and `ua2_p01_bff_upload_drops_app1_before_the_adapter` | The crate test reencodes a synthetic JPEG with APP1 Exif/GPS/XMP. The BFF test uploads that dirty buffer and the bytes stored by the adapter do not contain those markers. The stored sha256 is not the sha256 of the original upload. |
| P02 | `ua2_p02_png_and_webp_drop_text_metadata` | The fixture PNG contains `tEXt`, `iTXt`, and `eXIf` chunks before `sanitize`. The fixture WebP contains an `EXIF` chunk and an `XMP ` chunk. Those sequences are absent after reencode, and the PNG dimensions stay 2×2. |
| P03 | `ua2_p03_upload_list_archive_rust_and_node` | Both fixtures: 201, list length 1, archive, list empty. |
| P04 | `ua2_p04_same_key_same_body_one_object` | Same key and same bytes replay one id. Same key and a different body is 409 `idempotency_mismatch` and the list stays at one object. |
| P05 | `ua2_p05_media_chunk_is_separate` and `scripts/media-evidence.mjs` | The bundle test checks `index.html`, the entry sentinel, gzip ≤ 40 KiB for the media chunk, and startup gzip ≤ 150 KiB excluding pages and media. The browser script, on both fixtures, records that no `/assets/media-` request exists before «Медиа» is opened and that one exists after. |
| P06 | `ua2_p06_audit_has_no_client_filename` | BFF audit/upload rows for a request that sent `x-filename: secret-name.jpg` do not contain that name. Shell test: 503 retry keeps the same idempotency key and the upload request has no filename header. |
| N01 | `ua2_n01_upload_forbidden_unsigned_and_tampered` | Viewer and editor upload are 403 on both fixtures. Missing signature is 401. Tampered body is 401. List stays empty. BFF editor upload is 403 and the adapter write counter stays 0. |
| N02 | `ua2_n02_signature_not_extension` | GIF, SVG, and HEIC are `UnsupportedType`. A JPEG with an HTML tail and a ZIP local header (`PK\x03\x04`) either fails decode or reencodes without those tails. A PNG byte signature is `image/png`. |
| N03 | `ua2_n03_dimensions_and_bytes_rejected_before_decode` | Declared side, pixel product, and body length over the caps return TooLarge before decode. |
| N04 | `ua2_n04_probe_hang_and_crash_store_nothing` | Probe `H` times out. Probe `C` is a non-zero exit. The BFF crash script returns 502, the adapter write counter stays 0, and the upload row is `rejected`. The original marker is absent from that row and from the scratch directory that holds the script. This is not a scan of the rest of the machine. |
| N05 | `ua2_n05_probe_environment_is_empty` | Probe `E` after `env_clear` prints nothing. `PATH` and `HOME` from the parent process are absent. This is not a kernel network-denial test. |
| N06 | `ua2_n06_media_get_nosniff_and_safe_name` | GET bytes equal the stored object and the adapter sets `nosniff` plus `filename="<id>.jpg"`. |
| N07 | `ua2_n07_v11_fixture_hides_media` | 1.1 manifests have no media module. Media POST is not 201. A page draft still returns 201. |
| N08 | `ua2_n08_media_post_requires_csrf` | Media POST without the CSRF header is 403 and does not call the adapter. Multipart with a valid CSRF header is 415 and does not call the adapter. |
| C01 | `ua2_c01_parallel_same_key_one_object` | Two concurrent posts of the same key and body both return 201 and the same id. List length is 1. |
| C02 | `ua2_c02_archive_beside_get_and_list` | Both fixtures hold archive until a get and a list have entered, then two distinct idempotency keys archive the same id. None return 500. The same key replays 200. The list is empty afterward and GET by id is still 200. `media-archive.test.ts` overlaps three `archiveMedia` calls and expects zero `ENOENT`. |
| C03 | `ua2_c03_sanitizer_concurrency_and_no_orphans` | Eight overlapping uploads against the hang probe finish as 503 or 504. Peak in-flight sanitizer processes ≤ 2. Adapter writes stay 0. `pgrep` shows no leftover probe. |
| M01 | `ua2_m01_media_migration_is_additive` | Real `migrate()` twice. SHA-256 of `0001_init.sql` is `88291c4ca4fdac88a7a8a7a85ab18ddd02abd1b01214f1c41dba8f1aa9c2eb85`. `media_uploads` has no `bytes` or `filename` column. The older checksum-mismatch test still expects `VersionMismatch`. |
| M02 | `ua2_m02_v12_is_additive_and_pages_still_pass` and `ua2_m02_pinned_ua1_admin_mutates_pages_on_v12_fixture` | The unit test accepts minor 2 with page capabilities and rejects minor 3 or a 1.2 manifest missing them. The pinned test builds admin-bff from `e87f5e84` and runs it against both 1.2 fixtures. A direct signed create, update, and read keeps `summary` `KEEP-ME` then `KEEP-ME-2`. The frozen admin create, GET, and PATCH do the same. A 201 whose body omits `summary` fails the test. The unnegotiated manifest is 1.1.0 without media. `?ua-protocol=1.2` is 1.2.0 with media and still advertises `page.export`. Protocol 1.0 still rejects `summary`. |
| B01 | release script | Existing admin-bff symbol gate, then `admin-media-sanitizer` built `--no-default-features`, probe sentinel absent, dependency tree has no hyper/sqlx/tokio/reqwest. |

## Limits that are not assertions

- `ua2_child_rlimits_are_cpu_address_and_nofile` reads `/proc/<pid>/limits` and checks CPU 5 seconds, address space 268435456 bytes, and 3 open files. `env_clear` is covered by N05. Neither test shows that the kernel denies network sockets. There is no seccomp or namespace sandbox.
- A sanitizer timeout, crash, or reject does not call the adapter. After the adapter commit, a lost BFF response can leave one object. There is no rollback across the adapter store and the BFF audit store.
- An image inside the 10 MiB, 8192 px, and 40_000_000 pixel caps can still be `SanitizerCrashed` or `SanitizerTimeout` when the 256 MiB or 5 s budget is exhausted.
- ICC profiles are dropped. Pixels are not converted to a profile.
- Node slug locks and pending idempotency keys stay fail-closed, as in UA-1. Media file publish is a rename, without fsync.
- The media chunk gzip cap remains a build measurement. `scripts/media-evidence.mjs` is the request log for open-time loading, upload, list, and archive. It writes `docs/evidence/media-lazy-node.json` and `docs/evidence/media-lazy-rust.json` when it runs.
- N04's filesystem check is the scratch directory of that test, plus the upload row and the adapter write counter.
- Archive audit failure returns 503 and does not return the adapter body. The same key retries. A 404 is audited as `adapter_error`, not `archived`.
- An upload fingerprint is still size and lastModified, not the bytes. A different file with the same size and mtime can reuse a key and then receive 409.
- Probes exist only in `admin-media-sanitizer-probe`, which the release build does not produce. Debug builds can point `UA_SANITIZER_BIN` at that binary.
