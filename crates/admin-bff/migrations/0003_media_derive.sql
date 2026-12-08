CREATE TABLE media_derives (
    id TEXT PRIMARY KEY,
    idem_key TEXT NOT NULL UNIQUE,
    media_id TEXT NOT NULL,
    preset TEXT NOT NULL,
    crop TEXT NOT NULL,
    sha256 TEXT,
    state TEXT NOT NULL,
    actor TEXT NOT NULL,
    created_at BIGINT NOT NULL
);
