# SPDX-License-Identifier: Apache-2.0
# Demo image: admin shell + admin BFF (development profile) + demo storefront adapter.
# Not a production image: it runs debug builds with dev login enabled.

FROM node:22-bookworm-slim AS shell
WORKDIR /src
RUN corepack enable && corepack prepare pnpm@10.34.6 --activate
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
COPY packages/shell/package.json packages/shell/
COPY fixtures/site-node/package.json fixtures/site-node/
RUN pnpm install --frozen-lockfile --filter @ua/shell...
COPY packages/shell packages/shell
COPY protocol protocol
RUN pnpm --filter @ua/shell build

FROM rust:1.99.1-bookworm AS rust
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --locked -p admin-bff --bin admin-bff \
 && cargo build --locked -p admin-media-sanitizer --bin admin-media-sanitizer \
 && cargo build --locked -p admin-font-intake --bin admin-font-intake \
 && cargo build --locked -p site-rust --bin site-fixture \
 && mkdir -p /out \
 && cp target/debug/admin-bff target/debug/admin-media-sanitizer target/debug/admin-font-intake target/debug/site-fixture /out/

FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl nginx openssl woff2 \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=rust /out/ /app/bin/
COPY --from=shell /src/packages/shell/dist /app/shell
COPY fixtures /app/fixtures
COPY packages/shell/public/fonts /app/fonts
COPY deploy/demo/entrypoint.sh deploy/demo/nginx.conf.template /app/
RUN chmod +x /app/entrypoint.sh
EXPOSE 8080 8443 8081
ENTRYPOINT ["/app/entrypoint.sh"]
