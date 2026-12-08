ALTER TABLE staff_accounts ADD COLUMN site_user_id TEXT;
ALTER TABLE sessions ADD COLUMN created_at BIGINT NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN absolute_expires_at BIGINT NOT NULL DEFAULT 0;

CREATE TABLE staff_identities (
    provider TEXT NOT NULL,
    subject TEXT NOT NULL,
    staff_id TEXT NOT NULL REFERENCES staff_accounts (id) ON DELETE CASCADE,
    site_user_id TEXT NOT NULL,
    email_hint TEXT,
    PRIMARY KEY (provider, subject)
);

CREATE TABLE staff_invitations (
    id TEXT PRIMARY KEY,
    token_hash BYTEA NOT NULL UNIQUE,
    role TEXT NOT NULL,
    created_by TEXT NOT NULL,
    expires_at BIGINT NOT NULL,
    consumed_at BIGINT,
    provider TEXT,
    subject TEXT,
    staff_id TEXT
);

CREATE TABLE oauth_flows (
    id TEXT PRIMARY KEY,
    provider TEXT NOT NULL,
    state_hash BYTEA NOT NULL,
    nonce_hash BYTEA,
    pkce_verifier TEXT NOT NULL,
    cookie_hash BYTEA NOT NULL UNIQUE,
    invitation_id TEXT,
    expires_at BIGINT NOT NULL,
    consumed_at BIGINT
);

CREATE TABLE products (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    sku TEXT NOT NULL,
    price_minor BIGINT NOT NULL,
    summary TEXT NOT NULL,
    updated_at BIGINT NOT NULL
);

INSERT INTO products (id, title, sku, price_minor, summary, updated_at) VALUES
    ('p-kettle', 'Acme Electric Kettle 1.7 L', 'SYN-ACME-01', 2800, 'Synthetic card for the admin demo.', 0),
    ('p-fan', 'Acme Desk Fan 25 cm', 'SYN-ACME-07', 2400, 'Synthetic card for the admin demo.', 0),
    ('p-lamp', 'Acme LED Desk Lamp', 'SYN-ACME-13', 3700, 'Synthetic card for the admin demo.', 0);
