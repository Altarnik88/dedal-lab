# OAuth secrets

OAuth is optional. With no provider configured the admin uses password + TOTP (and passkeys). You can configure Yandex ID, Google, or both. Variables without secrets: `docs/ops/admin-bff.production.env.example`.

| Provider | Client ID variable | Redirect URI | Scopes |
|---|---|---|---|
| Yandex ID | `UA_OAUTH_YANDEX_CLIENT_ID` | `https://admin.example.com/api/auth/yandex/callback` | `login:info login:email` |
| Google | `UA_OAUTH_GOOGLE_CLIENT_ID` | `https://admin.example.com/api/auth/google/callback` | `openid email profile` |

Client IDs are public. Client secrets never go into git, a unit file, chat, or the `UA_OAUTH_*_CLIENT_SECRET` variables in production. The release build reads secrets only from files (`UA_OAUTH_*_CLIENT_SECRET_FILE`).

## Secret files

Create them on the server as root. The process user is `ua-admin` below; the file owner must match the systemd user.

```bash
install -d -o root -g ua-admin -m 0750 /etc/universal-site-admin/secrets
umask 077
printf '%s' 'PASTE_YANDEX_SECRET' > /etc/universal-site-admin/secrets/yandex_client_secret
chown ua-admin:ua-admin /etc/universal-site-admin/secrets/yandex_client_secret
chmod 0400 /etc/universal-site-admin/secrets/yandex_client_secret
```

Repeat for `google_client_secret` when Google is enabled. Write first, then `chmod 0400`. An empty file is refused. Only one trailing newline is stripped; inner spaces are kept.

Check permissions without printing the content:

```bash
stat -c '%a %U %n' /etc/universal-site-admin/secrets/*_client_secret
```

Expect `400 ua-admin`. Modes `0600`, `0640` and `0644` are refused.

## Restart

Restart `admin-bff` after changing a secret or its mode. Before `ua-bff-listen` the process checks every configured secret file. A missing, empty or wrongly-moded file exits non-zero and prints only the path and the reason.

## Check without a real secret

On a staging host, put any non-empty string in the file, set `0400`, and start the process. Do not follow the redirect, so nothing reaches the provider:

```bash
curl -sS -D - -o /dev/null --max-redirs 0 'https://admin.example.com/api/auth/yandex/start'
curl -sS -D - -o /dev/null --max-redirs 0 'https://admin.example.com/api/auth/google/start'
```

`Location` must contain your `client_id` and the URL-encoded `redirect_uri`, and must not contain the secret. Replace the staging file with the real secret afterwards.
