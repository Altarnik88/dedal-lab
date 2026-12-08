CREATE TABLE ed_drafts (
    id TEXT PRIMARY KEY,
    element TEXT NOT NULL CHECK (element IN ('button', 'heading', 'description')),
    scope TEXT NOT NULL CHECK (scope IN ('product', 'template', 'category')),
    scope_key TEXT NOT NULL,
    props TEXT NOT NULL,
    updated_by TEXT NOT NULL,
    updated_at BIGINT NOT NULL,
    UNIQUE (element, scope, scope_key)
);

CREATE TABLE ed_publications (
    id TEXT PRIMARY KEY,
    number INTEGER NOT NULL UNIQUE,
    css TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    css_bytes INTEGER NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('published', 'rolled_back')),
    published_by TEXT NOT NULL,
    published_at BIGINT NOT NULL
);
