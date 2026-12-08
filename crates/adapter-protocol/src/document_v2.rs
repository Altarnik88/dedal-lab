//! `document/v2` for ART-1.
//!
//! v1 stays closed. A later `document/v3` can add concept C (`theme`, margin notes)
//! by the same upgrade path this module uses for v1. v2 itself does not grow those fields.

use serde_json::{json, Map, Value};

use crate::document::{
    check_embed, embed_src, escape, invalid, safe_media_id, validate_document, CheckedDocument,
    DocumentError, MAX_TEXT, MAX_TEXT_TOTAL,
};

pub const SCHEMA_V2: &str = "document/v2";
const MAX_BLOCKS_V2: usize = 120;
const MAX_BYTES_V2: usize = 64_000;
const MAX_DEPTH_V2: usize = 16;
const MAX_ALT: usize = 160;
const MAX_GALLERY: usize = 6;
const MIN_GALLERY: usize = 2;
const MAX_TABLE_ROWS: usize = 30;
const MAX_TABLE_COLS: usize = 6;
const GIF_MAX_SIDE: u64 = 1080;

const STYLES: &[&str] = &["title", "section", "body", "small", "label", "digits"];
const TONES: &[&str] = &["ink", "muted", "brass", "night", "plate"];
const ALIGNS: &[&str] = &["start", "center"];
/// Call-to-action labels the shell offers: English, then the Russian locale (as escapes).
const CTA_LABELS: &[&str] = &["Place an order", "Go to the catalog", "View product", "\u{041e}\u{0441}\u{0442}\u{0430}\u{0432}\u{0438}\u{0442}\u{044c} \u{0437}\u{0430}\u{044f}\u{0432}\u{043a}\u{0443}", "\u{041f}\u{0435}\u{0440}\u{0435}\u{0439}\u{0442}\u{0438} \u{0432} \u{043a}\u{0430}\u{0442}\u{0430}\u{043b}\u{043e}\u{0433}", "\u{0421}\u{043c}\u{043e}\u{0442}\u{0440}\u{0435}\u{0442}\u{044c} \u{0442}\u{043e}\u{0432}\u{0430}\u{0440}"];

pub fn allows_document_v2(header: Option<&str>) -> bool {
    matches!(header, Some("v2" | "v3"))
}

pub fn validate_for_write(value: &Value, allow_v2: bool) -> Result<CheckedDocument, DocumentError> {
    if value.get("schema").and_then(Value::as_str) == Some(SCHEMA_V2) {
        if !allow_v2 {
            return Err(invalid("document schema must be document/v1"));
        }
        return validate_v2(value);
    }
    if value.get("schema").and_then(Value::as_str) == Some(crate::document_v3::SCHEMA_V3) {
        if !allow_v2 {
            return Err(invalid("document schema must be document/v1"));
        }
        return crate::document_v3::validate_v3(value);
    }
    validate_document(value)
}

pub fn project_document(stored: &Value, allow_v2: bool) -> Result<Value, DocumentError> {
    match stored.get("schema").and_then(Value::as_str) {
        Some("document/v1") => {
            let checked = validate_document(stored)?;
            if allow_v2 {
                Ok(upgrade_v1_to_v2(&checked.value))
            } else {
                Ok(checked.value)
            }
        }
        Some(crate::document_v3::SCHEMA_V3) => {
            crate::document_v3::validate_v3(stored)?;
            if allow_v2 {
                Ok(stored.clone())
            } else {
                Ok(read_only_sentinel())
            }
        }
        Some(SCHEMA_V2) => {
            validate_v2(stored)?;
            if allow_v2 {
                Ok(stored.clone())
            } else {
                Ok(read_only_sentinel())
            }
        }
        _ => Err(invalid("document schema must be document/v1")),
    }
}

pub fn upgrade_v1_to_v2(value: &Value) -> Value {
    let blocks = value
        .get("blocks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let upgraded: Vec<Value> = blocks.iter().map(upgrade_block).collect();
    json!({"schema": SCHEMA_V2, "blocks": upgraded})
}

fn read_only_sentinel() -> Value {
    json!({
        "schema": "document/v1",
        "blocks": [{"type": "paragraph", "text": "", "marks": ["v2"]}]
    })
}

fn upgrade_block(block: &Value) -> Value {
    let kind = block.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "paragraph" => json!({
            "type": "paragraph",
            "runs": [{"text": block.get("text").cloned().unwrap_or(json!("")), "marks": block.get("marks").cloned().unwrap_or(json!([]))}],
            "style": "body",
            "align": "start"
        }),
        "heading" => {
            let level = block.get("level").and_then(Value::as_u64).unwrap_or(1);
            let style = if level == 1 { "title" } else { "section" };
            json!({
                "type": "heading",
                "level": level,
                "runs": [{"text": block.get("text").cloned().unwrap_or(json!("")), "marks": []}],
                "style": style,
                "align": "start"
            })
        }
        "quote" => json!({
            "type": "quote",
            "runs": [{"text": block.get("text").cloned().unwrap_or(json!("")), "marks": []}],
            "style": "body",
            "align": "start"
        }),
        "image" => {
            let mut image = block.clone();
            if let Some(map) = image.as_object_mut() {
                map.entry("alt".to_owned()).or_insert(json!(""));
            }
            image
        }
        _ => block.clone(),
    }
}

struct Draft {
    images: Vec<(String, String)>,
    plain: Vec<(String, String)>,
    text: Vec<String>,
    total: usize,
    blocks: usize,
}

pub fn validate_v2(value: &Value) -> Result<CheckedDocument, DocumentError> {
    if depth(value, 1) > MAX_DEPTH_V2 {
        return Err(invalid("document nesting is too deep"));
    }
    if serde_json::to_vec(value)
        .map(|bytes| bytes.len())
        .unwrap_or(MAX_BYTES_V2 + 1)
        > MAX_BYTES_V2
    {
        return Err(invalid("document is too large"));
    }
    let root = object(value)?;
    exact_keys(root, &["schema", "blocks"], &[])?;
    if root.get("schema").and_then(Value::as_str) != Some(SCHEMA_V2) {
        return Err(invalid("document schema must be document/v2"));
    }
    let blocks = array(root, "blocks")?;
    let mut draft = Draft {
        images: Vec::new(),
        plain: Vec::new(),
        text: Vec::new(),
        total: 0,
        blocks: 0,
    };
    check_blocks(blocks, &mut draft, true)?;
    if draft.blocks > MAX_BLOCKS_V2 {
        return Err(invalid("too many blocks"));
    }
    if draft.total > MAX_TEXT_TOTAL {
        return Err(invalid("document text is too long"));
    }
    let html = render_blocks(blocks);
    Ok(CheckedDocument {
        value: value.clone(),
        html: format!("<article class=\"uad-article\">{html}</article>"),
        text: draft.text.join("\n"),
        images: draft.images,
        plain: draft.plain,
    })
}

fn check_blocks(blocks: &[Value], draft: &mut Draft, top: bool) -> Result<(), DocumentError> {
    for block in blocks {
        check_block(object(block)?, draft, top)?;
    }
    Ok(())
}

fn check_block(
    item: &Map<String, Value>,
    draft: &mut Draft,
    top: bool,
) -> Result<(), DocumentError> {
    draft.blocks += 1;
    if draft.blocks > MAX_BLOCKS_V2 {
        return Err(invalid("too many blocks"));
    }
    let kind = item.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "paragraph" => check_text_block(item, draft, &["type", "runs", "style", "align"]),
        "heading" => {
            exact_keys(
                item,
                &["type", "level", "runs", "style", "align"],
                &["tone", "color"],
            )?;
            let level = item.get("level").and_then(Value::as_u64).unwrap_or(0);
            if !(1..=3).contains(&level) {
                return Err(invalid("heading level is not 1, 2, or 3"));
            }
            check_look(item)?;
            check_runs(item, draft)
        }
        "quote" => check_text_block(item, draft, &["type", "runs", "style", "align"]),
        "toc" => exact_keys(item, &["type"], &[]),
        "image" => check_image(item, draft),
        "gallery" => check_gallery(item, draft),
        "animation" => check_animation(item, draft),
        "video" => check_video(item),
        "cta" => check_cta(item, draft),
        "table" => check_table(item, draft),
        "section" => {
            if !top {
                return Err(invalid("section cannot contain a section"));
            }
            exact_keys(item, &["type", "surface", "blocks"], &[])?;
            let surface = item.get("surface").and_then(Value::as_str).unwrap_or("");
            if !matches!(surface, "night" | "plate") {
                return Err(invalid("surface is not in the allowlist"));
            }
            check_blocks(array(item, "blocks")?, draft, false)
        }
        "composition" => check_composition(item, draft, top),
        "" => Err(DocumentError {
            code: "unknown_block",
            detail: "block type is missing",
        }),
        _ => Err(DocumentError {
            code: "unknown_block",
            detail: "block type is not in the allowlist",
        }),
    }
}

fn check_text_block(
    item: &Map<String, Value>,
    draft: &mut Draft,
    required: &[&str],
) -> Result<(), DocumentError> {
    exact_keys(item, required, &["tone", "color"])?;
    check_look(item)?;
    check_runs(item, draft)
}

fn check_look(item: &Map<String, Value>) -> Result<(), DocumentError> {
    let style = item.get("style").and_then(Value::as_str).unwrap_or("");
    if !STYLES.contains(&style) {
        return Err(invalid("style is not in the allowlist"));
    }
    let align = item.get("align").and_then(Value::as_str).unwrap_or("");
    if !ALIGNS.contains(&align) {
        return Err(invalid("align is not in the allowlist"));
    }
    tone_pair(item)
}

fn tone_pair(item: &Map<String, Value>) -> Result<(), DocumentError> {
    let tone = item.get("tone").and_then(Value::as_str);
    let color = item.get("color");
    match tone {
        None => {
            if color.is_some() {
                return Err(invalid("color requires tone free"));
            }
            Ok(())
        }
        Some("free") => {
            let Some(value) = color.and_then(Value::as_str) else {
                return Err(invalid("color must be six hex digits"));
            };
            if !hex_color(value) {
                return Err(invalid("color must be six hex digits"));
            }
            Ok(())
        }
        Some(name) if TONES.contains(&name) => {
            if color.is_some() {
                return Err(invalid("color requires tone free"));
            }
            Ok(())
        }
        Some(_) => Err(invalid("tone is not in the allowlist")),
    }
}

fn hex_color(value: &str) -> bool {
    let Some(rest) = value.strip_prefix('#') else {
        return false;
    };
    rest.len() == 6 && rest.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn check_runs(item: &Map<String, Value>, draft: &mut Draft) -> Result<(), DocumentError> {
    let runs = array(item, "runs")?;
    for run in runs {
        let run = object(run)?;
        exact_keys(run, &["text", "marks"], &["tone", "color"])?;
        tone_pair(run)?;
        let text = text_of(run)?;
        draft.total += text.chars().count();
        if !text.is_empty() {
            draft.text.push(text);
        }
        let marks = run
            .get("marks")
            .and_then(Value::as_array)
            .ok_or_else(|| invalid("marks must be an array"))?;
        let mut seen = Vec::new();
        for mark in marks {
            let name = match mark {
                Value::String(name) => name.as_str(),
                Value::Object(link) => {
                    exact_keys(link, &["type", "href"], &[])?;
                    if link.get("type").and_then(Value::as_str) != Some("link") {
                        return Err(DocumentError {
                            code: "invalid_mark",
                            detail: "mark is not in the allowlist",
                        });
                    }
                    let href = link.get("href").and_then(Value::as_str).unwrap_or("");
                    own_path(href)?;
                    "link"
                }
                _ => {
                    return Err(DocumentError {
                        code: "invalid_mark",
                        detail: "a mark is not a string",
                    })
                }
            };
            if !matches!(name, "bold" | "italic" | "mark" | "link") || seen.contains(&name) {
                return Err(DocumentError {
                    code: "invalid_mark",
                    detail: "mark is not in the allowlist",
                });
            }
            seen.push(name);
        }
    }
    Ok(())
}

fn own_path(href: &str) -> Result<(), DocumentError> {
    let ok = !href.is_empty()
        && !href.contains(':')
        && !href.contains('\\')
        && !href.contains("//")
        && !href.contains('<')
        && !href.contains('>')
        && (href.starts_with("/catalog/")
            || href.starts_with("/product/")
            || href.starts_with("/journal/")
            || href == "/contacts"
            || href.starts_with("/contacts/")
            || href == "/delivery"
            || href.starts_with("/delivery/"));
    if ok {
        Ok(())
    } else {
        Err(invalid("link href is not a site path"))
    }
}

fn check_image(item: &Map<String, Value>, draft: &mut Draft) -> Result<(), DocumentError> {
    exact_keys(
        item,
        &["type", "media_id", "preset", "layout", "width_pct", "alt"],
        &["caption"],
    )?;
    let media_id = media_of(item)?;
    let preset = item.get("preset").and_then(Value::as_str).unwrap_or("");
    let layout = item.get("layout").and_then(Value::as_str).unwrap_or("");
    let width = item.get("width_pct").and_then(Value::as_u64).unwrap_or(0);
    if !matches!(preset, "thumb" | "content" | "full") {
        return Err(invalid("preset is not thumb, content, or full"));
    }
    if !matches!(layout, "left" | "center" | "right" | "full") {
        return Err(invalid("layout is not in the allowlist"));
    }
    if !matches!(width, 25 | 50 | 75 | 100) {
        return Err(invalid("width_pct is not in the allowlist"));
    }
    read_alt(item)?;
    read_caption(item, draft)?;
    draft.images.push((media_id, preset.to_owned()));
    Ok(())
}

fn check_gallery(item: &Map<String, Value>, draft: &mut Draft) -> Result<(), DocumentError> {
    exact_keys(item, &["type", "items"], &["columns"])?;
    if let Some(columns) = item.get("columns") {
        if !matches!(columns.as_u64(), Some(2 | 3)) {
            return Err(invalid("gallery columns are not 2 or 3"));
        }
    }
    let items = array(item, "items")?;
    if !(MIN_GALLERY..=MAX_GALLERY).contains(&items.len()) {
        return Err(invalid("gallery must hold 2 to 6 photos"));
    }
    for photo in items {
        let photo = object(photo)?;
        exact_keys(photo, &["media_id", "alt"], &["caption"])?;
        let media_id = media_of(photo)?;
        let preset = "content";
        read_alt(photo)?;
        read_caption(photo, draft)?;
        draft.images.push((media_id, preset.to_owned()));
    }
    Ok(())
}

fn check_animation(item: &Map<String, Value>, draft: &mut Draft) -> Result<(), DocumentError> {
    exact_keys(
        item,
        &[
            "type",
            "media_id",
            "poster_media_id",
            "alt",
            "width",
            "height",
        ],
        &["caption"],
    )?;
    let media_id = media_of(item)?;
    let poster = item
        .get("poster_media_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    if !safe_media_id(poster) {
        return Err(DocumentError {
            code: "invalid_media_ref",
            detail: "media id is not a safe id",
        });
    }
    let width = item.get("width").and_then(Value::as_u64).unwrap_or(0);
    let height = item.get("height").and_then(Value::as_u64).unwrap_or(0);
    if width == 0 || height == 0 || width.max(height) > GIF_MAX_SIDE {
        return Err(invalid("animation is larger than 1080 px"));
    }
    read_alt(item)?;
    read_caption(item, draft)?;
    draft.plain.push((media_id, "gif".into()));
    draft.plain.push((poster.to_owned(), "raster".into()));
    Ok(())
}

fn check_video(item: &Map<String, Value>) -> Result<(), DocumentError> {
    exact_keys(item, &["type", "provider", "id"], &[])?;
    let provider = item.get("provider").and_then(Value::as_str).unwrap_or("");
    let id = item.get("id").and_then(Value::as_str).unwrap_or("");
    check_embed(provider, id)
}

fn check_cta(item: &Map<String, Value>, draft: &mut Draft) -> Result<(), DocumentError> {
    exact_keys(item, &["type", "label", "href"], &[])?;
    let label = item.get("label").and_then(Value::as_str).unwrap_or("");
    if !CTA_LABELS.contains(&label) {
        return Err(invalid("cta label is not in the allowlist"));
    }
    draft.total += label.chars().count();
    draft.text.push(label.to_owned());
    let href = item.get("href").and_then(Value::as_str).unwrap_or("");
    own_path(href)
}

fn check_table(item: &Map<String, Value>, draft: &mut Draft) -> Result<(), DocumentError> {
    exact_keys(item, &["type", "rows"], &[])?;
    let rows = array(item, "rows")?;
    if rows.is_empty() || rows.len() > MAX_TABLE_ROWS {
        return Err(invalid("table must have 1 to 30 rows"));
    }
    let mut width = None;
    for row in rows {
        let Some(cells) = row.as_array() else {
            return Err(invalid("a table row must be an array"));
        };
        if cells.is_empty() || cells.len() > MAX_TABLE_COLS {
            return Err(invalid("table must have 1 to 6 columns"));
        }
        if width.get_or_insert(cells.len()) != &cells.len() {
            return Err(invalid("table rows must be the same width"));
        }
        for cell in cells {
            let Some(text) = cell.as_str() else {
                return Err(invalid("a table cell must be text"));
            };
            if text.chars().count() > MAX_TEXT {
                return Err(invalid("a text block is too long"));
            }
            draft.total += text.chars().count();
            if !text.is_empty() {
                draft.text.push(text.to_owned());
            }
        }
    }
    Ok(())
}

fn check_composition(
    item: &Map<String, Value>,
    draft: &mut Draft,
    top: bool,
) -> Result<(), DocumentError> {
    if !top {
        return Err(invalid("composition cannot contain a composition"));
    }
    let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
    match kind {
        "photo_text" | "spread" => {
            exact_keys(item, &["type", "kind", "blocks"], &[])?;
            let blocks = array(item, "blocks")?;
            if blocks.is_empty() {
                return Err(invalid("composition has no blocks"));
            }
            for block in blocks {
                let inner = object(block)?;
                let inner_kind = inner.get("type").and_then(Value::as_str).unwrap_or("");
                if !matches!(inner_kind, "paragraph" | "heading" | "quote" | "image") {
                    return Err(invalid("composition block is not allowed"));
                }
                check_block(inner, draft, false)?;
            }
            Ok(())
        }
        "compare" => {
            exact_keys(item, &["type", "kind", "skus"], &[])?;
            let skus = array(item, "skus")?;
            if skus.len() != 2 {
                return Err(invalid("compare needs two skus"));
            }
            for sku in skus {
                sku_of(sku)?;
            }
            Ok(())
        }
        "passport" => {
            exact_keys(item, &["type", "kind", "sku"], &[])?;
            sku_of(item.get("sku").unwrap_or(&Value::Null))?;
            Ok(())
        }
        _ => Err(DocumentError {
            code: "unknown_block",
            detail: "composition kind is not in the allowlist",
        }),
    }
}

fn sku_of(value: &Value) -> Result<(), DocumentError> {
    let Some(sku) = value.as_str() else {
        return Err(invalid("sku must be a string"));
    };
    if (1..=16).contains(&sku.len())
        && sku
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
    {
        Ok(())
    } else {
        Err(invalid("sku is not a catalog id"))
    }
}

fn media_of(item: &Map<String, Value>) -> Result<String, DocumentError> {
    let media_id = item.get("media_id").and_then(Value::as_str).unwrap_or("");
    if safe_media_id(media_id) {
        Ok(media_id.to_owned())
    } else {
        Err(DocumentError {
            code: "invalid_media_ref",
            detail: "media id is not a safe id",
        })
    }
}

fn read_alt(item: &Map<String, Value>) -> Result<(), DocumentError> {
    let Some(alt) = item.get("alt").and_then(Value::as_str) else {
        return Err(invalid("alt must be a string"));
    };
    if alt.chars().count() > MAX_ALT {
        Err(invalid("alt is too long"))
    } else {
        Ok(())
    }
}

fn read_caption(item: &Map<String, Value>, draft: &mut Draft) -> Result<(), DocumentError> {
    let Some(caption) = item.get("caption") else {
        return Ok(());
    };
    let Some(text) = caption.as_str() else {
        return Err(invalid("caption must be a string"));
    };
    if text.chars().count() > MAX_TEXT {
        return Err(invalid("a text block is too long"));
    }
    draft.total += text.chars().count();
    if !text.is_empty() {
        draft.text.push(text.to_owned());
    }
    Ok(())
}

fn text_of(item: &Map<String, Value>) -> Result<String, DocumentError> {
    let Some(text) = item.get("text").and_then(Value::as_str) else {
        return Err(invalid("text must be a string"));
    };
    if text.chars().count() > MAX_TEXT {
        return Err(invalid("a text block is too long"));
    }
    Ok(text.to_owned())
}

fn render_toc_html(headings: &[(usize, String)]) -> String {
    let mut html = String::from("<nav class=\"toc uad-toc\"><ol>");
    for (index, text) in headings {
        html.push_str(&format!("<li><a href=\"#h-{index}\">"));
        html.push_str(&escape(text));
        html.push_str("</a></li>");
    }
    html.push_str("</ol></nav>");
    html
}

fn collect_headings(blocks: &[Value], into: &mut Vec<(usize, String)>, base: usize) {
    for (index, block) in blocks.iter().enumerate() {
        let Some(item) = block.as_object() else {
            continue;
        };
        if item.get("type").and_then(Value::as_str) == Some("heading") {
            into.push((base + index, run_text(item)));
        }
        if let Some(inner) = item.get("blocks").and_then(Value::as_array) {
            collect_headings(inner, into, base + index + 1);
        }
    }
}

fn run_text(item: &Map<String, Value>) -> String {
    item.get("runs")
        .and_then(Value::as_array)
        .map(|runs| {
            runs.iter()
                .filter_map(|run| run.get("text").and_then(Value::as_str))
                .collect::<String>()
        })
        .unwrap_or_default()
}

fn render_blocks(blocks: &[Value]) -> String {
    let mut headings = Vec::new();
    collect_headings(blocks, &mut headings, 0);
    render_blocks_with(blocks, &headings)
}

fn render_blocks_with(blocks: &[Value], headings: &[(usize, String)]) -> String {
    let mut html = String::new();
    for (index, block) in blocks.iter().enumerate() {
        html.push_str(&render_block(block, index, headings));
    }
    html
}

fn render_block(block: &Value, index: usize, headings: &[(usize, String)]) -> String {
    let item = block.as_object().expect("checked");
    match item.get("type").and_then(Value::as_str).unwrap_or("") {
        "paragraph" => format!("<p{}>{}</p>", look_attrs(item), render_runs(item)),
        "heading" => {
            let level = item.get("level").and_then(Value::as_u64).unwrap_or(1);
            format!(
                "<h{level} id=\"h-{index}\"{}>{}</h{level}>",
                look_attrs(item),
                render_runs(item)
            )
        }
        "quote" => format!(
            "<blockquote{}>{}</blockquote>",
            look_attrs(item),
            render_runs(item)
        ),
        "toc" => render_toc_html(headings),
        "image" => render_image(item),
        "gallery" => render_gallery(item),
        "animation" => render_animation(item),
        "video" => render_video(item),
        "cta" => {
            let label = escape(item.get("label").and_then(Value::as_str).unwrap_or(""));
            let href = escape(item.get("href").and_then(Value::as_str).unwrap_or(""));
            format!("<div class=\"uad-cta\" data-block=\"cta\"><p>{label}</p><a href=\"{href}\">{label}</a></div>")
        }
        "table" => render_table(item),
        "section" => {
            let surface = item.get("surface").and_then(Value::as_str).unwrap_or("");
            let inner = item
                .get("blocks")
                .and_then(Value::as_array)
                .map(|b| render_blocks(b))
                .unwrap_or_default();
            format!("<section class=\"uad-section\" data-surface=\"{surface}\">{inner}</section>")
        }
        "composition" => render_composition(item),
        _ => String::new(),
    }
}

fn look_attrs(item: &Map<String, Value>) -> String {
    let style = item.get("style").and_then(Value::as_str).unwrap_or("body");
    let align = item.get("align").and_then(Value::as_str).unwrap_or("start");
    let mut attrs = format!(" class=\"uad-style-{style}\" data-align=\"{align}\"");
    if let Some(tone) = item.get("tone").and_then(Value::as_str) {
        attrs.push_str(&format!(" data-tone=\"{tone}\""));
        if tone == "free" {
            let color = item.get("color").and_then(Value::as_str).unwrap_or("");
            attrs.push_str(&format!(" style=\"--uad-free:{}\"", escape(color)));
        }
    }
    attrs
}

fn render_runs(item: &Map<String, Value>) -> String {
    let mut html = String::new();
    let Some(runs) = item.get("runs").and_then(Value::as_array) else {
        return html;
    };
    for run in runs {
        let Some(run) = run.as_object() else { continue };
        let mut piece = escape(run.get("text").and_then(Value::as_str).unwrap_or(""));
        if let Some(marks) = run.get("marks").and_then(Value::as_array) {
            if marks.iter().any(|mark| mark.as_str() == Some("mark")) {
                piece = format!("<span class=\"uad-mark\">{piece}</span>");
            }
            if marks.iter().any(|mark| mark.as_str() == Some("italic")) {
                piece = format!("<em>{piece}</em>");
            }
            if marks.iter().any(|mark| mark.as_str() == Some("bold")) {
                piece = format!("<strong>{piece}</strong>");
            }
            if let Some(href) = marks.iter().find_map(|mark| {
                mark.as_object()
                    .filter(|link| link.get("type").and_then(Value::as_str) == Some("link"))
                    .and_then(|link| link.get("href").and_then(Value::as_str))
            }) {
                piece = format!("<a href=\"{}\">{piece}</a>", escape(href));
            }
        }
        if let Some(tone) = run.get("tone").and_then(Value::as_str) {
            if tone == "free" {
                let color = escape(run.get("color").and_then(Value::as_str).unwrap_or(""));
                piece =
                    format!("<span data-tone=\"free\" style=\"--uad-free:{color}\">{piece}</span>");
            } else {
                piece = format!("<span data-tone=\"{tone}\">{piece}</span>");
            }
        }
        html.push_str(&piece);
    }
    html
}

fn render_image(item: &Map<String, Value>) -> String {
    let id = item.get("media_id").and_then(Value::as_str).unwrap_or("");
    let preset = item.get("preset").and_then(Value::as_str).unwrap_or("");
    let layout = item.get("layout").and_then(Value::as_str).unwrap_or("");
    let width = item.get("width_pct").and_then(Value::as_u64).unwrap_or(100);
    let alt = escape(item.get("alt").and_then(Value::as_str).unwrap_or(""));
    let caption = caption_html(item);
    format!(
        "<figure class=\"uad-image\" data-layout=\"{layout}\" data-preset=\"{preset}\" data-width=\"{width}\"><img src=\"/v1/media/{id}/derivatives/{preset}\" alt=\"{alt}\" loading=\"lazy\" decoding=\"async\">{caption}</figure>"
    )
}

fn render_gallery(item: &Map<String, Value>) -> String {
    let columns = item.get("columns").and_then(Value::as_u64).unwrap_or(2);
    let mut html =
        format!("<div class=\"uad-gal\" data-cols=\"{columns}\" data-block=\"gallery\">");
    if let Some(items) = item.get("items").and_then(Value::as_array) {
        for photo in items {
            if let Some(photo) = photo.as_object() {
                let id = photo.get("media_id").and_then(Value::as_str).unwrap_or("");
                let alt = escape(photo.get("alt").and_then(Value::as_str).unwrap_or(""));
                html.push_str(&format!(
                    "<figure><img src=\"/v1/media/{id}/derivatives/content\" alt=\"{alt}\" loading=\"lazy\" decoding=\"async\">{}</figure>",
                    caption_html(photo)
                ));
            }
        }
    }
    html.push_str("</div>");
    html
}

fn render_animation(item: &Map<String, Value>) -> String {
    let gif = item.get("media_id").and_then(Value::as_str).unwrap_or("");
    let poster = item
        .get("poster_media_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    let alt = escape(item.get("alt").and_then(Value::as_str).unwrap_or(""));
    let width = item.get("width").and_then(Value::as_u64).unwrap_or(0);
    let height = item.get("height").and_then(Value::as_u64).unwrap_or(0);
    format!(
        "<figure class=\"uad-gif\" data-block=\"gif\" data-gif=\"/v1/media/{gif}\"><img src=\"/v1/media/{poster}\" alt=\"{alt}\" width=\"{width}\" height=\"{height}\" decoding=\"async\">{}</figure>",
        caption_html(item)
    )
}

fn render_video(item: &Map<String, Value>) -> String {
    let provider = item.get("provider").and_then(Value::as_str).unwrap_or("");
    let id = item.get("id").and_then(Value::as_str).unwrap_or("");
    let src = embed_src(provider, id).unwrap_or_default();
    format!(
        "<div class=\"uad-video\" data-block=\"video\" data-provider=\"{provider}\" data-id=\"{}\" data-src=\"{}\"><button type=\"button\">Play video</button></div>",
        escape(id),
        escape(&src)
    )
}

fn render_table(item: &Map<String, Value>) -> String {
    let mut html = String::from("<div class=\"uad-table\" data-block=\"table\"><table>");
    if let Some(rows) = item.get("rows").and_then(Value::as_array) {
        for row in rows {
            html.push_str("<tr>");
            if let Some(cells) = row.as_array() {
                for cell in cells {
                    html.push_str("<td>");
                    html.push_str(&escape(cell.as_str().unwrap_or("")));
                    html.push_str("</td>");
                }
            }
            html.push_str("</tr>");
        }
    }
    html.push_str("</table></div>");
    html
}

fn render_composition(item: &Map<String, Value>) -> String {
    let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
    match kind {
        "photo_text" => {
            let inner = item
                .get("blocks")
                .and_then(Value::as_array)
                .map(|b| render_blocks(b))
                .unwrap_or_default();
            format!(
                "<div class=\"uad-comp uad-comp-photo\" data-block=\"photo-text\">{inner}</div>"
            )
        }
        "spread" => {
            let inner = item
                .get("blocks")
                .and_then(Value::as_array)
                .map(|b| render_blocks(b))
                .unwrap_or_default();
            format!("<div class=\"uad-spread\" data-block=\"spread\" data-surface=\"night\">{inner}</div>")
        }
        "compare" => {
            let skus = item
                .get("skus")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|sku| sku.as_str())
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or_default();
            format!(
                "<div class=\"uad-compare\" data-block=\"compare\" data-skus=\"{}\"></div>",
                escape(&skus)
            )
        }
        "passport" => {
            let sku = escape(item.get("sku").and_then(Value::as_str).unwrap_or(""));
            format!("<div class=\"uad-pass\" data-block=\"passport\" data-sku=\"{sku}\"></div>")
        }
        _ => String::new(),
    }
}

fn caption_html(item: &Map<String, Value>) -> String {
    item.get("caption")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(|text| format!("<figcaption>{}</figcaption>", escape(text)))
        .unwrap_or_default()
}

fn object(value: &Value) -> Result<&Map<String, Value>, DocumentError> {
    value
        .as_object()
        .ok_or_else(|| invalid("expected an object"))
}

fn array<'a>(map: &'a Map<String, Value>, key: &str) -> Result<&'a Vec<Value>, DocumentError> {
    map.get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("expected an array"))
}

fn exact_keys(
    map: &Map<String, Value>,
    required: &[&str],
    optional: &[&str],
) -> Result<(), DocumentError> {
    if map
        .keys()
        .any(|key| !required.contains(&key.as_str()) && !optional.contains(&key.as_str()))
    {
        return Err(invalid("unknown field"));
    }
    for key in required {
        if !map.contains_key(*key) {
            return Err(invalid("required field is missing"));
        }
    }
    Ok(())
}

fn depth(value: &Value, level: usize) -> usize {
    match value {
        Value::Array(items) => items
            .iter()
            .map(|item| depth(item, level + 1))
            .max()
            .unwrap_or(level),
        Value::Object(map) => map
            .values()
            .map(|item| depth(item, level + 1))
            .max()
            .unwrap_or(level),
        _ => level,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paragraph(text: &str, marks: Value) -> Value {
        json!({
            "type": "paragraph",
            "runs": [{"text": text, "marks": marks}],
            "style": "body",
            "align": "start"
        })
    }

    #[test]
    fn art_c02_v1_upgrades_without_dropping_marks() {
        let v1 = json!({
            "schema": "document/v1",
            "blocks": [
                {"type": "heading", "level": 1, "text": "Чайник"},
                {"type": "paragraph", "text": "Мощность 2200 Вт", "marks": ["bold"]},
                {"type": "image", "media_id": "abc-1", "preset": "content", "layout": "center", "width_pct": 50},
                {"type": "video", "provider": "rutube", "id": "0123456789abcdef0123456789abcdef"}
            ]
        });
        let upgraded = project_document(&v1, true).unwrap();
        assert_eq!(upgraded["schema"], "document/v2");
        assert_eq!(upgraded["blocks"][1]["runs"][0]["marks"], json!(["bold"]));
        assert_eq!(upgraded["blocks"][1]["runs"][0]["text"], "Мощность 2200 Вт");
        assert_eq!(upgraded["blocks"][2]["alt"], "");
        let checked = validate_v2(&upgraded).unwrap();
        assert!(checked.html.contains("<strong>Мощность 2200 Вт</strong>"));
        assert!(checked.html.contains("data-width=\"50\""));
        assert!(!checked.html.contains("width=\"50%\""));
        assert!(checked
            .html
            .contains("data-src=\"https://rutube.ru/play/embed/"));
        assert!(!checked.html.contains("<iframe"));
    }

    #[test]
    fn art_p08_free_color_round_trip() {
        let doc = json!({
            "schema": "document/v2",
            "blocks": [{
                "type": "paragraph",
                "runs": [{"text": "Чайник", "marks": [], "tone": "free", "color": "#8FB3D9"}],
                "style": "body",
                "align": "start"
            }]
        });
        let checked = validate_for_write(&doc, true).unwrap();
        assert!(checked.html.contains("data-tone=\"free\""));
        assert!(checked.html.contains("#8FB3D9"));
    }

    #[test]
    fn art_n01_rejects_font_style_and_bad_color() {
        let font = json!({"schema":"document/v2","blocks":[{
            "type":"paragraph","runs":[{"text":"a","marks":[]}],"style":"body","align":"start","font":"Comic Sans"
        }]});
        assert_eq!(
            validate_for_write(&font, true).unwrap_err().code,
            "invalid_payload"
        );
        let style = json!({"schema":"document/v2","blocks":[{
            "type":"paragraph","runs":[{"text":"a","marks":[]}],"style":"hand","align":"start"
        }]});
        assert_eq!(
            validate_for_write(&style, true).unwrap_err().code,
            "invalid_payload"
        );
        let color = json!({"schema":"document/v2","blocks":[{
            "type":"paragraph","runs":[{"text":"a","marks":[],"tone":"free","color":"#12"}],"style":"body","align":"start"
        }]});
        assert_eq!(
            validate_for_write(&color, true).unwrap_err().code,
            "invalid_payload"
        );
        let bare = json!({"schema":"document/v2","blocks":[{
            "type":"paragraph","runs":[{"text":"a","marks":[]}],"style":"body","align":"start","color":"#8FB3D9"
        }]});
        assert_eq!(
            validate_for_write(&bare, true).unwrap_err().code,
            "invalid_payload"
        );
        assert!(validate_for_write(&font, true).is_err());
    }

    #[test]
    fn art_n02_rejects_vimeo_and_urls() {
        for (provider, id) in [
            ("vimeo", "123456789"),
            ("youtube", "https://youtu.be/dQw4w9WgXcQ"),
            ("youtube", "javascript:alert(1)"),
        ] {
            let doc = json!({"schema":"document/v2","blocks":[{"type":"video","provider":provider,"id":id}]});
            let err = validate_for_write(&doc, true).unwrap_err();
            assert!(
                err.code == "unknown_embed_provider" || err.code == "invalid_embed_id",
                "{}",
                err.code
            );
        }
    }

    #[test]
    fn art_n03_rejects_foreign_links() {
        for href in [
            "https://evil.example/",
            "javascript:alert(1)",
            "/etc/passwd",
        ] {
            let doc = json!({"schema":"document/v2","blocks":[{
                "type":"paragraph",
                "runs":[{"text":"сайт","marks":[{"type":"link","href":href}]}],
                "style":"body","align":"start"
            }]});
            assert_eq!(
                validate_for_write(&doc, true).unwrap_err().code,
                "invalid_payload"
            );
        }
        let ok = json!({"schema":"document/v2","blocks":[{
            "type":"paragraph",
            "runs":[{"text":"каталог","marks":[{"type":"link","href":"/catalog/kettles"}]}],
            "style":"body","align":"start"
        }]});
        assert!(validate_for_write(&ok, true)
            .unwrap()
            .html
            .contains("href=\"/catalog/kettles\""));
    }

    #[test]
    fn art_v2_is_not_stored_without_the_capability() {
        let doc = json!({"schema":"document/v2","blocks":[paragraph("a", json!([]))]});
        assert_eq!(
            validate_for_write(&doc, false).unwrap_err().detail,
            "document schema must be document/v1"
        );
    }

    #[test]
    fn art_c01_v2_projects_to_an_unreadable_v1_sentinel() {
        let doc =
            json!({"schema":"document/v2","blocks":[paragraph("живой текст", json!(["bold"]))]});
        let projected = project_document(&doc, false).unwrap();
        assert_eq!(projected["schema"], "document/v1");
        assert_eq!(projected["blocks"][0]["marks"], json!(["v2"]));
        assert!(validate_document(&projected).is_err());
    }

    #[test]
    fn art_blocks_render_inside_the_column() {
        let doc = json!({
            "schema": "document/v2",
            "blocks": [
                paragraph("Абзац", json!(["bold", "italic"])),
                {"type":"gallery","columns":3,"items":[
                    {"media_id":"a","alt":"один"},
                    {"media_id":"b","alt":"два"}
                ]},
                {"type":"table","rows":[["Объём","40 л"],["Давление","150"]]},
                {"type":"cta","label":"Place an order","href":"/contacts"},
                {"type":"composition","kind":"passport","sku":"09"},
                {"type":"composition","kind":"compare","skus":["09","13"]},
                {"type":"animation","media_id":"gif1","poster_media_id":"poster1","alt":"кадр","width":640,"height":360}
            ]
        });
        let checked = validate_v2(&doc).unwrap();
        assert!(checked.html.starts_with("<article class=\"uad-article\">"));
        assert!(checked.html.contains("class=\"uad-table\""));
        assert!(checked.html.contains("data-sku=\"09\""));
        assert!(checked.html.contains("data-gif=\"/v1/media/gif1\""));
        assert_eq!(
            checked.plain,
            vec![
                ("gif1".into(), "gif".into()),
                ("poster1".into(), "raster".into())
            ]
        );
        assert!(
            checked.html.contains("<strong><em>Абзац</em></strong>")
                || checked.html.contains("<em>")
        );
    }
}
