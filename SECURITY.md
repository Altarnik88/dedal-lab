# Security policy

## Reporting a vulnerability

Do not open a public issue for a security problem.

Report it with GitHub private vulnerability reporting: open the **Security** tab of this repository and choose **Report a vulnerability**. The direct link is `https://github.com/Altarnik88/dedal-lab/security/advisories/new`.

There is no email address for security reports. GitHub offers private vulnerability reporting for public repositories only, so this channel is switched on when the repository is published; until then the link above does not open.

Please include:

- the affected commit or version;
- the steps to reproduce, or a proof of concept;
- what an attacker gains;
- whether the problem needs a signed-in staff account.

## What to expect

`TODO: awaiting owner confirmation.` Response targets, for example the time to a first reply and the time to a fix or a decision, are not set yet. The owner must write the real numbers here. Do not publish this file with numbers nobody has agreed to keep.

## Supported versions

Version 0.1.0 is the first tagged version. Only the latest commit on the default branch receives security fixes. `TODO: awaiting owner confirmation.`

## Audit status

**No independent security audit has been done.** The project has its own tests for the security-relevant code. They are not a substitute for a review by a third party. Treat the code as unaudited when you decide where to run it.

[docs/trust-model.md](docs/trust-model.md) describes what the code is meant to guarantee: signed requests to adapters, the session cookie, staff authentication, the adapter client's network rules, and what audit records hold.

## Scope

In scope:

- authentication and session handling in `crates/admin-bff` (password, TOTP, passkeys, recovery codes, OAuth, step-up);
- request signing and replay protection in `crates/adapter-protocol` and `crates/adapter-client`;
- the adapter client's address and redirect rules;
- permission checks (`crates/admin-core`, and the permission tables of the reference adapters);
- upload handling (`crates/admin-media-sanitizer`, `crates/admin-font-intake`);
- the admin interface in `packages/shell`, for example cross-site scripting and CSRF;
- secrets in logs, audit records or responses.

Out of scope:

- The demo stack started by `docker compose up`. It is a debug build with a one-time-code login, and its PostgreSQL accepts connections without a password. These are by design. A report that shows the demo login or the passwordless database in a **release** build is in scope. `scripts/check-release-symbols.sh` is meant to prevent exactly that.
- Problems in an adapter you wrote yourself, or in a deployment that does not follow [docs/ops/deploy.md](docs/ops/deploy.md).
- Findings that need physical access to the server, or a stolen signing key or factor key.
- Results from automated scanners without a demonstrated impact.

## Handling secrets

Do not send real credentials, customer data or production keys in a report. Use test data.
