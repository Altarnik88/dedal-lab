CREATE TABLE ds_versions (
    id TEXT PRIMARY KEY,
    number INTEGER NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('draft', 'published', 'archived')),
    parent_id TEXT REFERENCES ds_versions (id),
    published_at BIGINT,
    published_by TEXT
);

CREATE TABLE ds_tokens (
    ds_version_id TEXT NOT NULL REFERENCES ds_versions (id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    token_group TEXT NOT NULL,
    value TEXT NOT NULL,
    note TEXT,
    PRIMARY KEY (ds_version_id, name)
);

CREATE TABLE fonts (
    id TEXT PRIMARY KEY,
    family TEXT NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('upload', 'builtin')),
    license TEXT,
    CHECK (
        (source = 'builtin' AND license IN ('OFL-1.1', 'Apache-2.0'))
        OR (source = 'upload' AND license IS NULL)
    )
);

CREATE TABLE font_files (
    id TEXT PRIMARY KEY,
    font_id TEXT NOT NULL REFERENCES fonts (id) ON DELETE CASCADE,
    weight INTEGER NOT NULL,
    style TEXT NOT NULL,
    unicode_range TEXT NOT NULL,
    media_id TEXT,
    bytes INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    original_format TEXT NOT NULL
);

CREATE TABLE templates (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('product', 'category', 'article', 'page')),
    name TEXT NOT NULL,
    parent_id TEXT REFERENCES templates (id),
    origin TEXT NOT NULL CHECK (origin IN ('live', 'blank', 'copy'))
);

CREATE TABLE template_versions (
    id TEXT PRIMARY KEY,
    template_id TEXT NOT NULL REFERENCES templates (id) ON DELETE CASCADE,
    number INTEGER NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('draft', 'published', 'archived')),
    ds_version_id TEXT,
    layout JSONB NOT NULL DEFAULT '{}',
    schema JSONB NOT NULL DEFAULT '{}',
    speed JSONB,
    published_over_budget BOOLEAN NOT NULL DEFAULT FALSE,
    UNIQUE (template_id, number)
);

CREATE TABLE speed_budgets (
    id TEXT PRIMARY KEY,
    scope TEXT NOT NULL CHECK (scope IN ('global', 'template')),
    template_id TEXT,
    page_kb INTEGER NOT NULL,
    font_kb INTEGER NOT NULL,
    css_kb INTEGER NOT NULL,
    lcp_ms INTEGER NOT NULL
);
