# UA-3b acceptance map

This maps each brief ID to the assertion that actually runs. It is not an acceptance decision.

| ID | Assertion |
|---|---|
| P01 | `ua3b_p01_lexical_round_trip` loads every allowlisted block into a headless Lexical editor and reads the same JSON back, including mark order `italic` then `bold`. The browser script stores a pasted document and reads it back on both fixtures. |
| P02 | `ua3b_p02_paste_keeps_marks_and_headings` keeps bold, italic, and the heading. The browser paste stores those blocks and not the script tag. |
| P03 | The width control has no `33`. A saved image block is `content`, `center`, `50`. The browser session also posts `width_pct` 33 and gets 422, and that slug is not stored. |
| P04 | After validate, the iframe `src` is the server template for YouTube, VK (`video_ext.php?oid=-123&id=456`), and Rutube. |
| P05 | After validate, the toc preview lists the heading and links to `#h-0`. The stored block stays `{ "type": "toc" }`. |
| P06 | The browser records the autosave response. 201 then «Сохранено». 409 then «Конфликт», and the status does not say «Сохранено». The keep PATCH that follows is 200 and only then says «Сохранено». |
| P07 | A 409 shows «Оставить мою версию» and «Загрузить серверную» in the document editor. Screenshots are `editor-conflict-{node,rust}-{1440,390}.png`. Reload sends no PATCH. Keep re-reads the page and PATCHes that revision with no `force` field. |
| P08 | `scripts/document-evidence.mjs` and `scripts/editor-evidence.mjs` run the editor on site-node and site-rust. |
| P09 | `ua3b_p09_editor_chunk_stays_within_120kb` keeps the editor chunks at or under 120 KiB gzip and the startup set at or under 150 KiB gzip. |
| N01 | An underline mark and a node type `spy` refuse the read. Heading level 4, image preset `crop`, layout `float`, width 33, and provider `vimeo` refuse the load. The browser shows «Неподдерживаемое содержимое», sends no PATCH, and leaves the stored document unchanged. A table covers every schema enum and the out-of-enum values. |
| N02 | `ua3b_n02_paste_xss_corpus_is_stripped` drops script, svg, img, handlers, style, and `javascript:` links. |
| N03 | A viewer has no Документ button and requests no editor chunk. `ua3b_n03_document_post_without_csrf_is_forbidden` is 403 and does not write. |
| N04 | A 1.3 fixture does not advertise the document module, a document POST is `409 incompatible_adapter`, and the browser does not request the editor chunk. |
| N05 | `scripts/check-editor-licenses.mjs` fails closed on a denied name or a non-allowlisted license, and the installed Lexical packages pass. |
| C01 | The other session's PATCH wins the revision. The editor's autosave shows «Конфликт» and does not say «Сохранено». |
| C02 | Publish of that revision wins. The following autosave shows «Конфликт». The stored page stays published with the server text. |
| M01 | `ua3b_m01_migrations_match_frozen_ua3a` compares `0001` through `0004` with `b755a2d`. There is no `0005`. |
| M02 | `ua3b_m02_pinned_ua3a_runtime_keeps_document_and_media` runs the `b755a2d` admin-bff and sanitizer against this branch's 1.4 fixtures: validate, publish, content derive, and `409 media_in_use`. |
| B01 | fmt, clippy, debug, release, Node, shell, the license script, both browser scripts, and the bundle budget run in CI on the commit. |

Protocol 1.4 is unchanged. `env_clear` and the rlimits are not a kernel network denial. A lost response after commit can leave one object. There is no cross-store rollback and no fsync.
