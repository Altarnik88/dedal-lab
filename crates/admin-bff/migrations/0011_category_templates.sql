ALTER TABLE ed_drafts DROP CONSTRAINT ed_drafts_element_check;
ALTER TABLE ed_drafts ADD CONSTRAINT ed_drafts_element_check
    CHECK (element IN ('button', 'heading', 'description', 'photo', 'section', 'header'));

CREATE TABLE ed_category_templates (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    places INTEGER NOT NULL,
    kind TEXT NOT NULL,
    note TEXT NOT NULL
);

CREATE TABLE ed_template_members (
    sku TEXT PRIMARY KEY,
    template_id TEXT NOT NULL REFERENCES ed_category_templates (id),
    name TEXT NOT NULL,
    price_amount INTEGER NOT NULL
);

CREATE TABLE ed_measures (
    id TEXT PRIMARY KEY,
    sku TEXT NOT NULL,
    kind TEXT NOT NULL,
    payload TEXT NOT NULL,
    measured_at BIGINT NOT NULL
);

-- Counts describe the synthetic Acme Store demo catalog (36 positions).
INSERT INTO ed_category_templates (id, name, places, kind, note) VALUES
    ('goods', 'Product', 30, 'product', 'Kitchen 6, Climate 6, Lighting 6, Stationery 6, Office 6'),
    ('accessory', 'Accessory', 6, 'product', 'Audio 6'),
    ('catalog', 'Catalog', 6, 'category', '6 catalog categories'),
    ('article', 'Article', 0, 'article', 'The journal is empty'),
    ('page', 'Page', 5, 'page', 'About, Contacts, Delivery, Reviews, Terms');

INSERT INTO ed_template_members (sku, template_id, name, price_amount) VALUES
    ('03', 'goods', 'Acme Hand Blender 600 W', 39),
    ('09', 'goods', 'Acme Ultrasonic Humidifier', 50),
    ('35', 'accessory', 'Acme Earbuds Case Charger', 11);
