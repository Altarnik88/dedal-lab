-- Layout stage 2: frame guard reports per draft revision and CSS hash, immutable releases
-- (restore = a new release), and the slot catalog the adapter sends (the 0013 seed stays as fallback).
CREATE TABLE ly_guard_reports (
    draft_id TEXT NOT NULL REFERENCES ly_drafts (id),
    rev BIGINT NOT NULL,
    css_sha256 TEXT NOT NULL,
    sample TEXT NOT NULL,
    width INTEGER NOT NULL CHECK (width IN (390, 1440)),
    findings TEXT NOT NULL,
    actor TEXT NOT NULL,
    at BIGINT NOT NULL,
    PRIMARY KEY (draft_id, rev, css_sha256, sample, width)
);

CREATE TABLE ly_releases (
    draft_id TEXT NOT NULL REFERENCES ly_drafts (id),
    number INTEGER NOT NULL,
    rules TEXT NOT NULL,
    css TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    css_bytes INTEGER NOT NULL,
    guard TEXT NOT NULL,
    op_id BIGINT,
    restored_from INTEGER,
    delivered BOOLEAN NOT NULL,
    published_by TEXT NOT NULL,
    published_at BIGINT NOT NULL,
    PRIMARY KEY (draft_id, number)
);

CREATE FUNCTION ly_releases_immutable() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'layout releases are immutable';
END
$$;

CREATE TRIGGER ly_releases_no_change BEFORE UPDATE OR DELETE ON ly_releases
    FOR EACH ROW EXECUTE FUNCTION ly_releases_immutable();

CREATE TABLE ly_slot_cache (
    page TEXT PRIMARY KEY,
    template TEXT NOT NULL,
    catalog TEXT NOT NULL,
    fetched_at BIGINT NOT NULL
);
