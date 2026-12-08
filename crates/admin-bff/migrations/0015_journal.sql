-- Layout stage 3, the Journal: one layout draft for articles, the article presets' skeleton nodes
-- in the slot catalog, article block ids (document/v3) as nodes, the presets' template-scope rules,
-- and the brightness grid measured by the sanitizer at upload (legibility guard, docs/journal.md).
INSERT INTO ly_drafts (id, page, rev, updated_by, updated_at) VALUES ('journal', 'journal', 0, 'system', 0)
    ON CONFLICT (id) DO NOTHING;

INSERT INTO ly_slots (page, node, kind) VALUES
    ('journal', 'lr_hero', 'hero'),
    ('journal', 'lr_lede', 'run'),
    ('journal', 'lr_lede.fig', 'media'),
    ('journal', 'lr_quote', 'block'),
    ('journal', 'lr_body', 'run'),
    ('journal', 'lr_wide', 'media'),
    ('journal', 'gd_head', 'text'),
    ('journal', 'gd_row', 'row'),
    ('journal', 'gd_row.media', 'media'),
    ('journal', 'gd_row.steps', 'block'),
    ('journal', 'gd_quote', 'block'),
    ('journal', 'ph_open', 'media'),
    ('journal', 'ph_head', 'text'),
    ('journal', 'ph_row', 'row'),
    ('journal', 'ph_row.text', 'run'),
    ('journal', 'ph_row.aside', 'block'),
    ('journal', 'ph_gal', 'block'),
    ('journal', 'rv_head', 'text'),
    ('journal', 'rv_fig', 'media'),
    ('journal', 'rv_body', 'run'),
    ('journal', 'rv_body.fig', 'media'),
    ('journal', 'rv_aside', 'block'),
    ('journal', 'bl_body', 'run')
    ON CONFLICT DO NOTHING;

-- Nodes of saved v3 articles (block ids), refreshed on every v3 write through the admin.
CREATE TABLE jr_blocks (
    article TEXT NOT NULL,
    node TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('row', 'stack', 'section', 'text', 'media', 'action', 'block', 'run', 'hero')),
    PRIMARY KEY (article, node)
);

-- Preset rules live at template scope (key = preset): improving a preset re-lays its articles.
INSERT INTO ly_rules (draft_id, node, prop, scope_level, scope_key, bp, value, advanced, updated_by, updated_at) VALUES
    ('journal', 'lr_lede.fig', 'wrap', 'template', 'longread', 'desktop', '"end"', FALSE, 'system', 0),
    ('journal', 'lr_hero', 'align', 'template', 'longread', 'desktop', '"end"', FALSE, 'system', 0),
    ('journal', 'lr_lede', 'dropCap', 'template', 'longread', 'desktop', '3', FALSE, 'system', 0),
    ('journal', 'lr_body', 'columns', 'template', 'longread', 'desktop', '2', FALSE, 'system', 0),
    ('journal', 'gd_row.media', 'sticky', 'template', 'guide', 'desktop', 'true', FALSE, 'system', 0),
    ('journal', 'gd_row', 'split', 'template', 'guide', 'desktop', '5', FALSE, 'system', 0),
    ('journal', 'ph_open', 'place', 'template', 'photo', 'desktop', '"full"', FALSE, 'system', 0),
    ('journal', 'ph_open', 'place', 'template', 'photo', 'phone', '"full"', FALSE, 'system', 0),
    ('journal', 'ph_open', 'aspect', 'template', 'photo', 'desktop', '"21:9"', FALSE, 'system', 0),
    ('journal', 'ph_row', 'split', 'template', 'photo', 'desktop', '8', FALSE, 'system', 0),
    ('journal', 'rv_body.fig', 'wrap', 'template', 'review', 'desktop', '"start"', FALSE, 'system', 0),
    ('journal', 'rv_fig', 'place', 'template', 'review', 'desktop', '"inset"', FALSE, 'system', 0)
    ON CONFLICT DO NOTHING;

-- 8×8 max-luminance grid (128 hex digits) of a stored picture, from the sanitizer frame.
CREATE TABLE media_luma (
    media_id TEXT PRIMARY KEY,
    grid TEXT NOT NULL CHECK (length(grid) = 128),
    width INTEGER NOT NULL,
    height INTEGER NOT NULL,
    measured_at BIGINT NOT NULL
);
