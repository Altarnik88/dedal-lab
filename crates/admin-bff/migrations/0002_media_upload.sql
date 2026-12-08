CREATE TABLE media_uploads (
    id TEXT PRIMARY KEY,
    idem_key TEXT NOT NULL UNIQUE,
    sha256 TEXT,
    state TEXT NOT NULL,
    actor TEXT NOT NULL,
    created_at BIGINT NOT NULL
);
