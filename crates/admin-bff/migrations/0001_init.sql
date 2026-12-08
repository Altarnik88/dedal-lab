CREATE TABLE sessions (
    id TEXT PRIMARY KEY,
    actor TEXT NOT NULL,
    role TEXT NOT NULL,
    csrf_token TEXT NOT NULL,
    expires_at BIGINT NOT NULL
);

CREATE TABLE audit_events (
    id BIGSERIAL PRIMARY KEY,
    at_unix_ms BIGINT NOT NULL,
    actor TEXT NOT NULL,
    capability TEXT NOT NULL,
    resource TEXT NOT NULL,
    revision BIGINT,
    result TEXT NOT NULL
);

CREATE TABLE settings (
    key TEXT PRIMARY KEY,
    value JSONB NOT NULL
);

CREATE TABLE page_mirror (
    page_id TEXT PRIMARY KEY,
    revision BIGINT NOT NULL,
    document TEXT NOT NULL,
    fetched_at_unix_ms BIGINT NOT NULL
);

INSERT INTO settings (key, value) VALUES ('mirror', '{"mode":"read-only"}');
