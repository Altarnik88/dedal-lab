# Site adapters

The admin never talks to your database. It talks to an **adapter**: a small HTTP service next to your site that answers a fixed protocol. The reference adapter is `crates/site-rust` (binary `site-fixture`). It serves the synthetic "Acme Store" catalog and is what `docker compose up` runs.

```
browser ── shell (static) ── admin-bff ──signed──▶ adapter /v1/*     (admin protocol)
                               │
                               └──session──▶ site origin  /api/*, /product/*, /assets/*   (public storefront)
```

## 1. Discovery

`GET /.well-known/admin-adapter?ua-protocol=<version>` returns the manifest. The adapter answers with the highest version it supports that is not newer than the request.

| Field | Meaning |
| --- | --- |
| `protocol_version` | Negotiated version, for example `1.7.0`. |
| `capabilities` | Capabilities the adapter implements (`page.read`, `catalog.publish`, …). |
| `optional_capabilities` | Capabilities the admin may use when present. |
| `modules` | Admin sections to show: `{id, title, capability}`. |
| `resources` | Resource kinds: `page`, `media`, `catalog`, `design`, `font`, `template`. |
| `limits.max_body_bytes` | Largest request body the adapter accepts. |

The full schema is `protocol/openapi.yaml` plus `protocol/schema/*.json`. Test vectors are in `protocol/vectors/`.

## 2. Trust

Every `/v1/*` request is signed by the BFF with `ua-sig-v2` (HMAC-SHA256 over key id, time window, nonce, actor, capability, method, authority, path, body hash and idempotency key). The adapter:

1. verifies the signature and rejects replays (401);
2. applies **its own** actor → capability table (403 when the actor lacks the capability);
3. treats `idempotency-key` retries as the same write.

Details: `docs/trust-model.md`. In production the BFF only dials `https` adapters on public addresses.

## 3. Modules

A module is available when the manifest lists its capability.

### Pages (`page.read`, `page.draft`, `page.publish`, `page.document`)

| Route | Purpose |
| --- | --- |
| `GET /v1/pages` | List pages with `id`, `slug`, `title`, `status`, `revision`. |
| `POST /v1/pages` | Create a draft. |
| `POST /v1/pages/validate` | Validate without writing. |
| `GET/PATCH /v1/pages/{id}` | Read or update with `base_revision` (409 on conflict). |
| `POST /v1/pages/{id}/publish`, `/archive` | Publish or archive. |

### Media (`media.read`, `media.upload`, `media.derive`, `media.archive`)

`GET/POST /v1/media`, `GET /v1/media/{id}`, `POST /v1/media/{id}/derivatives` (`thumb`, `content`, `hero` crops), `POST /v1/media/{id}/archive` (409 while in use). Uploads are sanitized by the BFF (`admin-media-sanitizer`) before they reach the adapter.

### Catalog (`catalog.read`, `catalog.draft`, `catalog.publish`, `catalog.price`, `catalog.unlock`, `catalog.rollback`)

| Route | Purpose |
| --- | --- |
| `GET /v1/catalog/fields` | Field definitions: `field`, `label`, `labels`, `label_ru` (deprecated), `group`, `tech`, `price`, `locked`. |
| `GET /v1/catalog/items` | List: `sku`, `name`, `gas` (category), `condition`, `price`, `page`, `revision`, `poster_stale`, `drift`. |
| `GET /v1/catalog/items/{sku}` | One card with `item` and `specs`. |
| `PUT /v1/catalog/items/{sku}/draft` | Draft edits `{base_revision, fields: {name: {value, source?}}}`. A `tech` field needs a `source`; a `price` field needs `catalog.price`. |
| `GET /v1/catalog/drafts/{id}/preview` | Before/after rows. |
| `POST /v1/catalog/publications`, `…/{id}/rollback` | Publish and roll back. |
| `GET /v1/catalog/changes`, `/v1/catalog/drift` | Journal and changes made outside the admin. |

Protocol field name `gas` is kept for wire compatibility with 1.6. `gas` is the generic category.

Field labels: `label` is the name in the default language (required). `labels` is an optional map from locale to name, for example `{"ru": "..."}`. The shell shows `labels[locale]`, then `label`, then `label_ru`. `label_ru` is a deprecated alias of `labels.ru` that adapters may still emit; clients must accept it when `label` is missing. Group names are ids (`main`, `specs`); the shell translates them. Item gaps are ids (`no_photo`, `no_price`, `no_name`).

Prices are whole numbers in the store currency. A site adapter publishes its name, currency and optional accent colour at `GET /api/public/store.json` (`{"name", "currency", "accent"}`, ISO 4217, `#RRGGBB`); the BFF serves it to the shell at `GET /api/store` and lets `UA_STORE_NAME` / `UA_CURRENCY` / `UA_ACCENT` override it. An invalid accent is dropped and the shell keeps its default brass. Page-speed reports use `price_amount` for the sample price and the zone ids `good`, `heavy` and `over`.

### Orders (`orders.read`, `orders.phase`, `orders.assign`, `orders.message`, `orders.cancel`)

`GET /v1/orders`, `POST /v1/orders/intake`, `GET /v1/orders/{id}`, `POST /v1/orders/{id}/phase|assignee|items|cancel`, `GET /v1/orders/{id}/journal`. Phase changes use compare-and-set: the request carries the phase it expects and gets 409 `cas_mismatch` when another manager changed it first.

### Design and templates (`design.*`, `template.*`, `content.fill`)

`/v1/design/draft`, `/v1/design/draft/tokens`, `/v1/design/publications`, `/v1/fonts` (a POST answers the library plus `upload: {family, duplicate}`), `DELETE /v1/fonts/{id}` (uploaded fonts only; 409 while a font token of the draft or the live design names it), `/v1/templates[/{id}[/publications|/copies]]`, `/v1/speed/budget`. Tokens are CSS custom properties (`--ua-*`). The default set is `packages/shell/src/theme/tokens.css`.

### Moderation (`moderation.read`, `moderation.decide`, `moderation.submit`)

`/v1/moderation/form-token`, `/v1/moderation/items[/{id}[/public|/decide]]`.

## 4. Public storefront

The catalog list, the "Workshop" home and the editor preview read the site's public pages through the BFF. These routes are unsigned on the site and session-protected on the BFF.

| Site route | BFF route | Contract |
| --- | --- | --- |
| `GET /api/catalog/products` | `GET /api/catalog/products` | JSON `{"items": [...]}`; each item has at least `sku`, `name`, `price`, `photos`. Optional: `category`, `slug`, `old_price`, `bg_hex`, and `specs`, see below. |
| `GET /api/public/overrides.json` | `GET /api/catalog/overrides` | `{"sku_overrides": {"<sku>": {"fields": {...}}}}`; override fields win over the product list. |
| `GET /product/{slug}` | editor preview | HTML product page. |
| `GET /assets/...` | `GET /api/site/assets/{path}` | Images and fonts only (`png`, `jpg`, `webp`, `svg`, `woff2`, …). Scripts and HTML are refused. The admin accepts a staff session or a preview token (`?pt=`), not anonymous calls. |

Product characteristics in that list go in `specs`, an array of `{"label": "Power", "value": "600", "unit": "W"}` (`unit` optional, appended when `value` has none; at most 12 rows are shown). The shell shows them in article passport and compare blocks in the given order. Items without `specs` still work: the shell then reads the generic flat fields `subtext`, `dimensions`, `weight_label`, `color`, `warranty`, `maker`. Other flat fields are ignored, so put anything shop-specific into `specs`.

The preview fills these element ids when present: `#siteHeader`, `#view-product`, `#pdpGallery`, `#pdpTitle`, `#pdpShortDesc`, `#pdpAddToCartBtn`. For the layout inspector, mark the slots with `data-ua-node` and let your CSS read the `--ua-l-*` variables (`docs/layout.md`). Add `data-ua-preview-hide` to anything the preview should hide (cookie banners, chat widgets). Photo paths may be relative (`assets/catalog/03.svg`); the shell loads them through `/api/site/assets/`.

## 5. Configuration

| Variable | Where | Meaning |
| --- | --- | --- |
| `UA_ADAPTER_URL` | admin-bff (release) | Adapter base URL, `https` only. |
| `UA_SITE_ORIGIN` | admin-bff | Public site origin for section 4. Defaults to the fixture socket in debug builds, then `UA_ADAPTER_URL`. Unset: storefront features answer 503 `site_not_configured`. |
| `UA_SITE_ASSET_BASE` | admin-bff | Where preview assets load from. Defaults to `/api/site/assets` for private origins and to the origin itself otherwise. |
| `UA_SIGNING_KEY_ID`, `UA_SIGNING_KEY` | both | Shared HMAC key: hex, at least 32 bytes (64 hex digits), for example `openssl rand -hex 32`. The BFF refuses to start with a shorter key, a non-hex character or an odd length, and says why. |
| `FIXTURE_CATALOG` | site-fixture | Path to a catalog JSON in the `fixtures/catalog/acme-catalog.json` shape. Default: the built-in Acme catalog. |
| `FIXTURE_PROTOCOL` | site-fixture | Protocol version to announce. |

## 6. Writing your own adapter

1. Start from `fixtures/site-node` (TypeScript, pages only) or `crates/site-rust` (all modules).
2. Implement the manifest and the modules you need. Unlisted modules are hidden in the admin.
3. Use `crates/conformance` as the executable spec: it runs the same scenarios against both reference adapters (`cargo test -p conformance`) and is the place to add a harness for yours.
4. Point the BFF at it with `UA_ADAPTER_URL` and `UA_SITE_ORIGIN`.
