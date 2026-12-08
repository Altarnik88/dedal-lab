CREATE TABLE ed_resources (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('font', 'animation', 'background')),
    name TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('ready', 'blocked')),
    license TEXT NOT NULL DEFAULT '',
    bytes INTEGER NOT NULL,
    meta TEXT NOT NULL,
    created_by TEXT NOT NULL,
    created_at BIGINT NOT NULL
);

CREATE TABLE ed_resource_files (
    id TEXT PRIMARY KEY,
    resource_id TEXT NOT NULL REFERENCES ed_resources (id) ON DELETE CASCADE,
    role TEXT NOT NULL,
    mime TEXT NOT NULL,
    width INTEGER,
    height INTEGER,
    bytes INTEGER NOT NULL,
    body BYTEA NOT NULL
);

CREATE TABLE ed_resource_uses (
    resource_id TEXT NOT NULL REFERENCES ed_resources (id),
    element TEXT NOT NULL,
    scope TEXT NOT NULL,
    scope_key TEXT NOT NULL,
    PRIMARY KEY (resource_id, element, scope, scope_key)
);

CREATE TABLE ed_resource_idem (
    key TEXT PRIMARY KEY,
    resource_id TEXT NOT NULL,
    created_at BIGINT NOT NULL
);

CREATE TABLE ed_documents (
    id TEXT PRIMARY KEY,
    schema_version INTEGER NOT NULL,
    number INTEGER NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('draft', 'published', 'rolled_back')),
    body TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    saved_by TEXT NOT NULL,
    saved_at BIGINT NOT NULL
);

CREATE TABLE ed_palette (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    value TEXT NOT NULL,
    created_by TEXT NOT NULL,
    created_at BIGINT NOT NULL
);
