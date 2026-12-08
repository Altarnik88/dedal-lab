CREATE TABLE staff_accounts (
    id TEXT PRIMARY KEY,
    login TEXT NOT NULL UNIQUE,
    role TEXT NOT NULL,
    password_phc TEXT NOT NULL,
    disabled BOOLEAN NOT NULL DEFAULT FALSE,
    created_at BIGINT NOT NULL
);

CREATE TABLE totp_factors (
    id TEXT PRIMARY KEY,
    staff_id TEXT NOT NULL REFERENCES staff_accounts (id) ON DELETE CASCADE,
    secret_nonce BYTEA NOT NULL,
    secret_ciphertext BYTEA NOT NULL,
    confirmed BOOLEAN NOT NULL DEFAULT FALSE,
    created_at BIGINT NOT NULL
);

CREATE TABLE totp_used_steps (
    factor_id TEXT NOT NULL REFERENCES totp_factors (id) ON DELETE CASCADE,
    step BIGINT NOT NULL,
    PRIMARY KEY (factor_id, step)
);

CREATE TABLE passkeys (
    id TEXT PRIMARY KEY,
    staff_id TEXT NOT NULL REFERENCES staff_accounts (id) ON DELETE CASCADE,
    credential_id BYTEA NOT NULL UNIQUE,
    passkey_json TEXT NOT NULL,
    sign_count BIGINT NOT NULL,
    label TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    revoked_at BIGINT
);

CREATE TABLE recovery_codes (
    id TEXT PRIMARY KEY,
    staff_id TEXT NOT NULL REFERENCES staff_accounts (id) ON DELETE CASCADE,
    code_hash BYTEA NOT NULL,
    used_at BIGINT
);

CREATE TABLE pending_logins (
    id TEXT PRIMARY KEY,
    staff_id TEXT NOT NULL REFERENCES staff_accounts (id) ON DELETE CASCADE,
    csrf_token TEXT NOT NULL,
    purpose TEXT NOT NULL,
    expires_at BIGINT NOT NULL
);

CREATE TABLE auth_failures (
    id BIGSERIAL PRIMARY KEY,
    subject_kind TEXT NOT NULL,
    subject TEXT NOT NULL,
    at_unix_ms BIGINT NOT NULL
);

CREATE INDEX auth_failures_subject ON auth_failures (subject_kind, subject, at_unix_ms);

ALTER TABLE sessions ADD COLUMN staff_id TEXT;
ALTER TABLE sessions ADD COLUMN step_up_until BIGINT NOT NULL DEFAULT 0;
