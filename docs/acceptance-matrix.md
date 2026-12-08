# UA-1 acceptance matrix

22 IDs: P01–P05, N01–N11, C01–C03, M01, M02, B01. Counts below are from the tests named here, not from an earlier 17/18 tally.

| ID | Assertion |
|---|---|
| UA-P01 | `conformance` `cycle` manifest title «Страницы»; shell `menuFromManifest` |
| UA-P02 | `cycle` on both fixtures at 1.0 and 1.1; `ua_bff_staff_flow_rust` and `ua_bff_staff_flow_node` |
| UA-P03 | `ua_p03_rust_1_1`, `ua_p03_node_1_1`, `ua_p03_rust_1_0`, `ua_p03_node_1_0` run the same `cycle` at the same protocol version on both fixtures |
| UA-P04 | `openModule` unit test; `bundle.test.ts` sums startup HTML+JS+CSS gzip excluding the pages chunk and checks it is not referenced from `index.html`. `scripts/ui-evidence.mjs` records request time and asserts no pages-chunk request before the Pages control is used |
| UA-P05 | `cycle` adapter audit contains `created`. `ua_p05_audit_keeps_revision_and_withholds_on_insert_failure` retries a fixed key. `scripts/audit-retry.mjs` (`ua_p05_shell_retries_same_idempotency_key_after_audit_503`) clicks the real save control twice after one injected audit failure and checks that both requests use that key, the fixture has one page, and the BFF audit row has the adapter revision and `created` |
| UA-N01 | `cycle` viewer 403 and unsigned 401; `ua_bff_staff_flow_rust` and `ua_bff_staff_flow_node` viewer 403 and zero adapter writes |
| UA-N02 | `ua_bff_staff_flow_*` cookie flags, foreign Origin 403, missing CSRF 403 on the socket. Browser HTTPS: `scripts/ui-evidence.mjs` reads Chromium's cookie jar (`secure`, `httpOnly`, `sameSite=Strict`, `path=/`) and a same-origin `fetch` without CSRF returns 403. This is a local TLS proxy in front of the HTTP BFF, not a production TLS deployment |
| UA-N03 | `cycle` empty slug and extra field 422; BFF empty slug 422; `ua_n03_empty_slug_extra_field_and_length` |
| UA-N04 | policy vectors for loopback, private, shared `100.64.0.0/10`, documentation, benchmarking, reserved, and IPv6 transition/mapped forms; injected resolver; `ua_n04_loopback_listener_receives_no_connection`; mixed DNS answer does not dial. No contact with real private infrastructure |
| UA-N05 | `ua_n05_major_and_missing_capability` and `ua_n05_major_two_manifest_disables_bff_mutations` (BFF HTTP, compatible false, mutation 409, adapter POST count 0) |
| UA-N06 | `ua_n06_secret_without_ref_rejected`, `ua_n06_redaction_strips_signature_cookie_and_secret`, shell `projectSecret`, manifest has no `secret` |
| UA-N07 | `cycle` audit contains `forbidden`; BFF audit contains `forbidden` |
| UA-N08 | boot unit tests; debug staff flow reaches `POST /api/dev/login/start` (202); OTP tests cover `0600`, attempt lockout, reuse, parallel consume, start rate, and immediate expiry; `require_loopback_bind` rejects non-loopback IPv4 and IPv6; `ua_n08_debug_binary_contains_sentinels`; `scripts/check-release-symbols.sh`. Markers are `#[used]` static bytes. Production without the staff factor key, RP ID, and https origin still exits non-zero. A configured staff authenticator is `ServeStaff` and is covered by `docs/acceptance-ua-sa.md`. |
| UA-N09 | `cycle` replay 401, page count unchanged aside from the first insert, audit result `replay`; expired window 401; `key_outside_window_fails` |
| UA-N10 | `cycle` foreign key 401; `ua_n10_adapter_policy_denies_signed_owner_publish` signs `page.publish` on the publish route while the adapter policy omitted that grant (Rust and Node), revision unchanged; BFF ignores browser `ua-actor` / `ua-capability` |
| UA-N11 | `ua_n11_system_resolver_rejects_loopback_url`, `ua_n11_fixture_client_dials_only_its_loopback_socket`, debug binary contains the resolver sentinel, release binary does not. The old `cfg == cfg` assertion is gone |
| UA-C01 | `ua_c01_barrier_rust` and `ua_c01_barrier_node`: both publishes wait on a fixture barrier, both `x-ua-observed-revision` headers are 2, statuses 200 and 409, final revision 3. BFF stale publish is also 409 |
| UA-C02 | `cycle` compares the full JSON response. `ua_c02_parallel_different_payloads_rust` and `_node` send 24 parallel creates with one key and different bodies: one 201, twenty-three 409s, one stored page. Same-body parallel calls return that full response. A reservation failure returns 503 with no page, and the retry writes one. A tampered key or authority is 401 with no page. Nonce replay stays 401 and is distinct from a new-nonce retry |
| UA-C03 | `ua_bff_staff_flow_rust` (SQL) and `ua_bff_staff_flow_node` (JSON file) direct fixture edits are what the next BFF GET returns; write counter unchanged; mirror revision matches |
| UA-M01 | `ua_m01_migration_checksum` clean apply, second apply, modified checksum `VersionMismatch` |
| UA-M02 | Requests stay closed (`summary` on a 1.0 fixture body is 422; `nope` is 422). The BFF validates against the 1.1 write schema and projects onto the fixture minor, so a 1.1 client body against a 1.0 fixture succeeds without `summary` (`ua_m02_bff_projects_summary_and_keeps_closed_requests`). A 1.1 fixture round-trips `summary`. Unknown response fields are ignored by `parse_page_document`. Rename/remove still fails `check_minor_additive` |
| UA-B01 | `.github/workflows/ci.yml` on push and pull_request. The rust job installs Node 22 and pnpm before `cargo test`, so the Node fixture can listen, and the release step is not skipped by an earlier failure. A browser job runs the HTTPS cookie/CSRF/lazy-chunk script. A green run on the successor SHA is the evidence; a queued run is not. |

HTTPS browser storage of `__Host-` cookies is not claimed from the HTTP socket tests. See `docs/trust-model.md`.
