-- One-time owner provider link. The token itself is not stored.
CREATE TABLE owner_links (
    id TEXT PRIMARY KEY,
    token_hash BYTEA NOT NULL UNIQUE,
    provider TEXT NOT NULL,
    expires_at BIGINT NOT NULL,
    consumed_at BIGINT
);

ALTER TABLE oauth_flows ADD COLUMN owner_link_id TEXT;

-- The synthetic catalog is not the live storefront. Tests keep the old rows
-- in fixtures/catalog/synthetic-removed.json.
DELETE FROM products WHERE sku LIKE 'SYN-%';
DROP TABLE products;
