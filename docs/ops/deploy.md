# Production deployment

Build on a build machine, not on the server. Rust comes from `rust-toolchain.toml`.

```
cargo build --release --locked -p admin-bff
scripts/check-release-symbols.sh
pnpm install --frozen-lockfile
pnpm --filter @ua/shell build
```

Put the `admin-bff` and `ua-staff-bootstrap` binaries in `/opt/universal-site-admin/bin/` and the shell build in `/var/www/admin-shell/`. Run as a system user without a shell (`ua-admin` below). The database is `ua_admin`, owned by that role, with peer authentication.

A database created by a binary from before the published migration baseline (commit `2855d08` and earlier on this branch, when `0007` still used a different column name) will fail to start with `migrations: VersionMismatch(7)`. Recreate that database. Do not apply this branch's migrations to a production database that was not created from this baseline.


The process is ready when the log prints `ua-bff-listen 127.0.0.1:8090`.

Variables: `docs/ops/admin-bff.production.env.example`. The adapter contract: `docs/adapters.md`.

## systemd

`admin-bff.service`:

```
[Service]
User=ua-admin
EnvironmentFile=/etc/universal-site-admin/admin-bff.env
EnvironmentFile=/etc/universal-site-admin/secrets/admin-bff.env
ExecStart=/opt/universal-site-admin/bin/admin-bff
Restart=on-failure
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
ReadOnlyPaths=/etc/universal-site-admin
```

First owner: `ua-staff-bootstrap --login ... --password-file ... --sink-dir ...`. With OAuth configured, link the owner with `ua-staff-bootstrap link-owner --provider yandex|google --sink-dir ...`. The file `owner-link.txt` in the sink has mode 0600. The database stores only an HMAC hash; the token never reaches the log.

## nginx

Serve the admin on its own host name (`admin.example.com` below) over 443 and keep it out of search engines.

```
add_header X-Robots-Tag "noindex, nofollow" always;
root /var/www/admin-shell;
location / {
    try_files $uri /index.html;
    # nginx drops server-level add_header lines once a location has its own, so repeat them here.
    add_header X-Robots-Tag "noindex, nofollow" always;
    add_header Content-Security-Policy "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https:; font-src 'self'; connect-src 'self'; frame-src 'self' https://www.youtube-nocookie.com https://vk.com https://rutube.ru; object-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'" always;
    add_header Strict-Transport-Security "max-age=31536000" always;
    add_header X-Content-Type-Options "nosniff" always;
    add_header X-Frame-Options "DENY" always;
    add_header Referrer-Policy "same-origin" always;
}
# /api/ responses already carry their own security headers from the BFF; do not add them again here.
# Put this zone in the http block (not inside server):
#   limit_req_zone $binary_remote_addr zone=ua_auth:10m rate=5r/s;
# Rate-limit login, OTP, passkeys and OAuth callbacks separately from the rest of the API.

location /api/auth/ {
    limit_req zone=ua_auth burst=10 nodelay;
    proxy_pass http://127.0.0.1:8090;
    proxy_set_header Host $host;
    proxy_set_header X-UA-Client-IP $remote_addr;
    proxy_set_header X-Forwarded-For "";
}
location /api/ {
    proxy_pass http://127.0.0.1:8090;
    proxy_set_header Host $host;
    proxy_set_header X-UA-Client-IP $remote_addr;
    proxy_set_header X-Forwarded-For "";
}
```

`/api/site/assets/` is not public: the BFF accepts a staff session cookie or a short-lived preview token (`?pt=`) bound to that session. Do not open it anonymously in nginx.

The shell is the only page the admin serves, so its policy is strict: no inline script, no external script or font, framing forbidden (`frame-ancestors 'none'`). The editor preview is a same-origin frame with its own response policy (`sandbox allow-scripts`, no `allow-same-origin`), which the BFF sets; do not override it in nginx. Check after every change: `curl -sI https://admin.example.com/ | grep -i -E 'content-security|frame|strict-transport'` and the same for `/api/session`.

`X-UA-Client-IP` is always overwritten with the client address and matches `UA_CLIENT_IP_HEADER=x-ua-client-ip`. An empty or malformed value is refused with 400 `bad_client_ip`.

If the adapter runs on the same host, expose `/.well-known/admin-adapter` and `/v1/` only to the BFF host:

```
location ~ ^/(\.well-known/admin-adapter|v1/) {
    allow 192.0.2.10;   # BFF host
    allow 127.0.0.1;
    deny all;
    proxy_pass http://127.0.0.1:8080;
}
```
