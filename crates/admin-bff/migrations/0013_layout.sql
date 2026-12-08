-- Layout rules of the visual editor (stage 1): slot catalog, one working draft, rules by identity, op history.
CREATE TABLE ly_slots (
    page TEXT NOT NULL,
    node TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('row', 'stack', 'section', 'text', 'media', 'action', 'block', 'run', 'hero')),
    PRIMARY KEY (page, node)
);

INSERT INTO ly_slots (page, node, kind) VALUES
    ('product', 'pdp.hero', 'row'),
    ('product', 'pdp.gallery', 'media'),
    ('product', 'pdp.info', 'stack'),
    ('product', 'pdp.title', 'text'),
    ('product', 'pdp.desc', 'text'),
    ('product', 'pdp.price', 'text'),
    ('product', 'pdp.buy', 'action'),
    ('product', 'pdp.specs', 'block');

CREATE TABLE ly_drafts (
    id TEXT PRIMARY KEY,
    page TEXT NOT NULL,
    rev BIGINT NOT NULL,
    updated_by TEXT NOT NULL,
    updated_at BIGINT NOT NULL
);

INSERT INTO ly_drafts (id, page, rev, updated_by, updated_at) VALUES ('product', 'product', 0, 'system', 0);

CREATE TABLE ly_rules (
    draft_id TEXT NOT NULL REFERENCES ly_drafts (id),
    node TEXT NOT NULL,
    prop TEXT NOT NULL,
    scope_level TEXT NOT NULL CHECK (scope_level IN ('template', 'category', 'item')),
    scope_key TEXT NOT NULL,
    bp TEXT NOT NULL CHECK (bp IN ('desktop', 'phone')),
    value TEXT NOT NULL,
    advanced BOOLEAN NOT NULL DEFAULT FALSE,
    updated_by TEXT NOT NULL,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY (draft_id, node, prop, scope_level, scope_key, bp)
);

CREATE TABLE ly_ops (
    id BIGSERIAL PRIMARY KEY,
    draft_id TEXT NOT NULL REFERENCES ly_drafts (id),
    group_key TEXT NOT NULL,
    label TEXT NOT NULL,
    forward TEXT NOT NULL,
    inverse TEXT NOT NULL,
    actor TEXT NOT NULL,
    started_at BIGINT NOT NULL,
    at BIGINT NOT NULL,
    undone BOOLEAN NOT NULL DEFAULT FALSE
);

CREATE INDEX ly_ops_draft ON ly_ops (draft_id, id);
