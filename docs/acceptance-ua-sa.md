# UA-SA acceptance map

Staff login is a password plus at least one second factor. TOTP and passkeys can both be enrolled. The first owner comes from `ua-staff-bootstrap`. This map is evidence for the named tests. It is not an acceptance claim by itself. GitHub Actions is not the gate for this slice.

| ID | Test | What it shows |
| --- | --- | --- |
| T01 | `ua_sa_totp_rfc6238_sha1_appendix_b` | RFC 6238 SHA-1 appendix B, 8 digits, and the 6 digit default. |
| T02 | `ua_sa_totp_window_edges_and_replay` | Steps −1, 0, and +1 match. Steps −2 and +2 do not. A used step does not match again. |
| T03 | `ua_sa_argon2id_phc_records_the_documented_params` | The PHC string is Argon2id `m=19456,t=2,p=1`. A wrong password does not verify. |
| T04 | `ua_sa_uniform_errors_lockout_and_window` | Unknown user, bad password, and lockout return the same problem document. Failures older than 15 minutes do not count. |
| T04b | `ua_sa_locked_client_rejects_totp_recovery_and_passkey` | After the threshold, a correct TOTP, recovery code, or passkey from that client does not open a session. The recovery code stays unused. Another client IP for the same account still can. |
| T04c | `ua_sa_step_up_failures_lock_that_client_and_block_step_up` | Step-up failures count. A correct step-up from the locked client does not raise `step_up`, and password login from that client stays locked. Another client IP can still step up. |
| T04d | `ua_sa_shared_proxy_peer_does_not_lock_every_account` | Failures for an unknown login do not lock the owner. The owner's lock does not lock an editor on the same client IP, and it does not lock the owner on another trusted client IP. |
| T04e | `ua_sa_untrusted_peer_ignores_client_ip_header` | A client IP header from a peer outside the trusted proxy list does not split the counter. |
| T08b | `ua_sa_concurrent_revoke_leaves_one_factor` | Two overlapping revokes of the last two factors leave one factor. One response is 204 and the other is 409 `last_factor`. |
| T05 | `ua_sa_totp_replay_window_csrf_and_rotation` | Missing or foreign origin is 403. A missing CSRF token is 403. The step +2 code is rejected. The current step works once. A second login rotates the session id and the old cookie is 401. `POST /api/auth/bootstrap` is 404. |
| T06 | `ua_sa_recovery_single_use_regenerate_and_overlap` | A recovery code opens one session. Regeneration invalidates it. A new code works. |
| T07 | `ua_sa_recovery_overlap_allows_one_use` | Two blocked uses of one code produce one 204 and one 401. One session and one used row remain. |
| T08 | `ua_sa_passkey_sign_count_revoke_and_user_verification` | A virtual soft authenticator registers and signs in. A repeated sign count is rejected and audited as `sign_count`. A higher count still works. User verification is required. The last factor cannot be revoked. |
| T09 | `ua_sa_step_up_staff_changes_and_audit_keep_secrets_out` | Enrollment without a fresh second factor is 403 `step_up_required`. A role change deletes the other session. Audit text has no password, otpauth URI, or recovery code. |
| T10 | `ua_sa_bootstrap_cli_writes_secrets_once_and_not_to_stdout` | The CLI writes `0600` files, prints no secret, and a second run exits 2. |
| B01 | `scripts/staff-auth-evidence.mjs` | Login, factor choice, enrollment, recovery codes, manage, and passkey choice at 360 and 1440. The passkey path uses Chromium's virtual authenticator. |

Argon2id parameters, the 15 minute session, the 5 minute step-up, and the decision not to auto-revoke a passkey on counter regression are recorded in `docs/plan/2026-11-09-ua-sa.md`.
