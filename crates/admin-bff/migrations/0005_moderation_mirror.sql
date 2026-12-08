CREATE TABLE moderation_mirror (
    item_id TEXT PRIMARY KEY,
    revision BIGINT NOT NULL,
    status TEXT NOT NULL,
    reason_code TEXT,
    fetched_at BIGINT NOT NULL
);
