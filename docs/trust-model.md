# Signed server trust

The adapter does not learn who a person is. A valid HMAC shows that the caller possesses the signing key configured on that adapter. In UA-1 that key is held by the BFF. The signed `actor` and `capability` are claims the BFF made, not a grant.

The adapter then applies its own actor→capability table. A signature that says `page.publish` for an actor whose table does not list `page.publish` is 403. A missing signature, a bad signature, an unknown key id, a key outside `not_before`/`not_after`, a lifetime above 60 seconds, or an expired `expires_at` is 401. A nonce is stored until `expires_at`; a repeat of that signed request is 401 and does not write. A later request with a new nonce and the same idempotency key is a retry, not a replay.

`ua-sig-v2` covers the key id, the time window, the nonce, the actor, the capability, the method, the normalized target authority (`scheme://host:port`), the path and query, the body hash, and the idempotency key (an empty line when the key is absent). Changing the key or the authority after signing fails verification and does not write. There is no second verifier for `ua-sig-v1`. Page documents stay on protocol 1.0 and 1.1; that version is not the signature version.

Browser headers `ua-actor`, `ua-capability`, and `ua-signature` are not an authentication mechanism. The BFF ignores them and uses the server session. The adapter ignores unsigned role headers.

The demo OTP is not an identity proof. It exists only in debug builds with the `dev-login` feature, and the release binary must not contain its sentinel. `UA_PROFILE=production` refuses to start when dev login is requested, and it also refuses to start until staff authentication is configured: `UA_FACTOR_KEY` (32 bytes hex), `UA_WEBAUTHN_RP_ID`, an `https` origin, and `UA_CLIENT_IP_HEADER` (the header the loopback proxy sets to one client IP). Lockout counts password, TOTP, recovery, passkey, and step-up failures for one account plus that client IP. It does not use a counter keyed only by the peer address. Revoking a factor locks the staff row and refuses to leave the account with none. The password hash is Argon2id (19 MiB, 2 iterations, parallelism 1). A staff session also requires a confirmed TOTP factor or a passkey. TOTP secrets are AES-256-GCM with the staff id as associated data. Recovery codes are HMAC-SHA256 under the same key. WebAuthn user verification is required. Audit rows for login, failure, enroll, revoke, and recovery do not store secrets. The debug listener refuses a non-loopback `UA_BIND`. The demo code is 128 bits of random hex, written once to a `0600` file and not to stdout, expires quickly, is consumed on success, and locks out after five wrong attempts or five starts in a minute. The first owner is created by `ua-staff-bootstrap`, not by a web route.

## SSRF

`ProductionClient` accepts only `https`. It refuses the URL before any dial when the scheme is `http`, so a signature is not sent in cleartext. After DNS, every answer must be public unicast: IANA special-purpose ranges are denied, including shared `100.64.0.0/10`, documentation, benchmarking, and `240.0.0.0/4`. IPv4-mapped addresses use that same IPv4 decision. 6to4 and NAT64 prefixes are denied whole. It resolves twice, dials the pinned address, and verifies the certificate hostname with the platform rustls verifier. It does not follow redirects. `FixtureClient` is the only HTTP client. It is compiled only with `test-resolver` and `debug_assertions`, and it dials only the single loopback socket it was given.

## Cookies

The session cookie is `__Host-ua_session` with `Secure`, `HttpOnly`, `SameSite=Strict`, and `Path=/`, and without `Domain`. Browsers will not store that cookie on plain HTTP. Tests assert the `Set-Cookie` header on a real socket. A browser pass needs HTTPS. The screenshot harness terminates TLS locally and proxies to the BFF; that is not a production deployment.

## Secrets

Schemas that mark a field secret without `x-ua-secret-ref` are rejected. Logs pass through `redact_for_log`. Audit rows store actor, capability, resource, revision, and result. They do not store bodies, cookies, signatures, or key material.
