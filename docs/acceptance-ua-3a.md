# UA-3a evidence map

Parent of this branch is `8b03252a6d693d11db62476fd85ec5afeb7ea550`. PR #1, PR #2, and PR #3 are not moved. This map is the test inventory. It is not an acceptance decision. The decisions are in `docs/plan/2026-11-09-ua-3a.md`.

## What a test actually checks

| ID | Named test | Assertion |
|---|---|---|
| P01 | `ua3_p01_round_trip_and_p02_render_both_fixtures` | Both fixtures: create a document and GET returns the same `document` object, including the heading text `Title <script>`. |
| P02 | the same test | Validate returns `rendered_html` with `<h2 id="h-0">`, a TOC link `href="#h-0"`, and `&lt;script&gt;`. The raw `<script` tag is absent. |
| P03 | the same test | The validate response HTML contains the YouTube, VK, and Rutube iframe templates, and the CSP header contains `frame-src https://www.youtube-nocookie.com https://vk.com https://rutube.ru`. A `javascript:` id is 422 and stores no page. |
| P04 | `ua3_p04_draft_and_published_refs_block_archive` | A draft image ref makes archive `409 media_in_use`. After publish, a draft save that removes the image leaves the page published and archive still `409`. The next publish drops the published ref and archive returns 200. |
| P05 | `scripts/document-evidence.mjs` and `bundle.test.ts` | Both fixtures, in a browser: the document chunk is absent until «Документ», then validate, save, and publish. Archive shows «Используется», and after the image block is removed and published again archive shows «В архиве». The document chunk is at most 50 KiB gzip. Startup excluding pages, media, and document stays at most 150 KiB gzip. |
| P06 | `ua3_p06_document_mutations_are_audited` and `ua3_p06_document_audit_failure_withholds_the_body_and_retries` | Adapter audit results include `created`, `updated`, `published`, and `unknown_block`. A BFF validate of an `html` block records `unknown_block`. Three audit faults on create return 503 without the slug or text. The adapter has already committed that one page. The same key then returns 201 and the list stays at one page. |
| N01 | `ua3_n01_n02_n07_rejected_documents_are_not_stored` and `document::tests::ua3_n01_unknown_mark_and_html_field` | Unknown block `html`, mark `font`, and an `html` field are rejected. The renderer test escapes `<script>` in text. |
| N02 | `document::tests::ua3_n02_embed_ids_are_not_urls` and the conformance unknown-id post | `javascript:`, a URL, a `://` id, and provider `vimeo` fail closed. No iframe is built for those values. |
| N03 | `ua3_n03_missing_derivative_is_rejected` | Media without the full-frame `content` derivative is `422 invalid_media_ref`. |
| N04 | `ua3_n04_viewer_and_unsigned_cannot_write_document` and `ua3_n04_document_post_requires_csrf` | Viewer is 403. A document post with no signature is 401. A signed document body flipped after signing is 401. A BFF document post without the CSRF header is 403 and the adapter write counter stays 0. |
| N05 | `ua3_n05_v13_fixture_rejects_document_and_keeps_summary` | A 1.3 fixture asked for 1.4 answers 1.3 and does not advertise `page.document`. A document post is `409 incompatible_adapter`. A page create still keeps `summary` `KEEP-ME`. |
| N06 | `ua3_n06_unknown_stored_block_is_not_dropped` | After a valid save, the stored document is replaced with a `html` block. GET is `422 unknown_block`. |
| N07 | `ua3_n01_n02_n07_rejected_documents_are_not_stored` and `document::tests::ua3_n07_width_and_layout` | `width_pct` 33 and layout `float` are 422 and store no page. |
| C01 | `ua3_c01_second_publish_conflicts` and `ua3_revision_cas_is_exclusive_on_both_fixtures` | Two publishes of revision 1 return 200 and 409. A barrier holds both document patches, and separately a patch and a publish, until both have arrived. Each pair is exactly one 200 and one 409. The stored page matches the 200 response. |
| C02 | `ua3_c02_archive_races_publish` | The race barrier holds publish and archive until both have entered. If the page is published and its first block is still the image, the media is still in the live list. |
| C03 | `ua3_c03_same_key_replays_one_revision` | Create, draft update, and publish each replay the same revision when the key and body are repeated. The same key with a different body is 409. |
| M01 | `ua_m01_migration_checksum` | `migrate()` twice is a no-op. The checksum probe copies `0001` through `0004` and drifts `0005_probe.sql`, which is `VersionMismatch`. `0001` through `0003` are not edited. |
| M02 | `ua3_m02_pinned_ua2b_runtime_keeps_page_and_media_on_v14_fixture` | The test builds admin-bff and the sanitizer from `8b03252` and does not edit that tree. A 1.4 fixture's 1.3 answer has `media.derive` and `page.export` and no `page.document`. Through the frozen binary the negotiated manifest says the same, a thumb derive returns 201, and page summary plus upload and archive still succeed. `0001`–`0003` match `git show 8b03252`. `0004` is absent there. |
| B01 | release script, fmt, clippy, both CI workflows | Staff release still exits before serving. The sanitizer release gate is unchanged. |

## Limits that are not assertions

- `env_clear` and the rlimits are not a network namespace or seccomp.
- A lost response after the adapter commit can leave one page or one derivative. Audit failure is still 503 without the adapter body. There is no cross-store rollback and no fsync.
- Node's directory lock, if the process dies inside it, stays on disk and later callers fail closed after the existing wait.
- The document names a full-frame preset. A cropped derivative is not selected and is not aliased.
- The upload fingerprint is still size and lastModified.
- C02's barrier releases both sides once both have entered. With a draft ref already stored, archive is expected to lose. The test checks the published-image invariant rather than requiring both winners.
- Rendered HTML is computed for the validate response. It is not stored.
