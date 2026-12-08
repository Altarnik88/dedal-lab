//! `document/v3`: the Journal. Every block has a stable id, which is also its layout node
//! (`data-ua-node`), so the layout rules of `crates/admin-bff/src/layout` place it (ARCH §8).
//! Editorial blocks: `hero`, `heading`, `run` (paragraphs with wrapped figures), `figure`,
//! `gallery`, `quote` (pull quote), `aside`, `steps`, `row` (two children: side by side or a
//! sticky story). Any other type is a v2 block with an id and keeps the v2 validation and markup.
//! v2 stays readable; `upgrade_v2_to_v3` runs once, on the first save from the journal editor.

use serde_json::{json, Map, Value};

use crate::document::{
    escape, invalid, safe_media_id, CheckedDocument, DocumentError, MAX_TEXT, MAX_TEXT_TOTAL,
};
use crate::document_v2::{validate_v2, SCHEMA_V2};

pub const SCHEMA_V3: &str = "document/v3";
pub const PRESETS: [&str; 5] = ["longread", "guide", "photo", "review", "blank"];
pub const ARRANGEMENTS: [&str; 3] = ["grid", "mosaic", "strip"];
const MAX_BLOCKS_V3: usize = 120;
const MAX_BYTES_V3: usize = 96_000;
const MAX_ALT: usize = 160;
const MAX_ITEMS: usize = 12;
const MAX_GALLERY: usize = 6;
const MIN_GALLERY: usize = 2;
const MAX_LUMA: u64 = 1000;

/// Layout kind of a v3 block, as named by `layout::model::Kind`.
pub fn kind_of(block_type: &str) -> &'static str {
    match block_type {
        "hero" => "hero",
        "heading" => "text",
        "run" => "run",
        "figure" => "media",
        "row" => "row",
        _ => "block",
    }
}

/// `blk_` + 8 base32 characters from 5 random bytes (ARCH §8).
pub fn new_block_id(random: [u8; 5]) -> String {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let bits = random
        .iter()
        .fold(0u64, |acc, byte| (acc << 8) | u64::from(*byte));
    let mut id = String::from("blk_");
    for shift in (0..8).rev() {
        id.push(ALPHABET[((bits >> (shift * 5)) & 31) as usize] as char);
    }
    id
}

pub fn valid_block_id(id: &str) -> bool {
    let mut chars = id.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase())
        && id.len() <= 48
        && chars
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.' | '-'))
}

pub fn valid_scope_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 48
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

struct Walk {
    ids: Vec<String>,
    nodes: Vec<(String, &'static str)>,
    text: Vec<String>,
    total: usize,
    blocks: usize,
    images: Vec<(String, String)>,
    plain: Vec<(String, String)>,
    /// The page has its h1: the hero title, else the first heading (R5 WF-3).
    h1: bool,
}

impl Walk {
    fn id(
        &mut self,
        item: &Map<String, Value>,
        kind: &'static str,
    ) -> Result<String, DocumentError> {
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("every v3 block needs an id"))?;
        if !valid_block_id(id) {
            return Err(invalid("block id is not a node id"));
        }
        if self.ids.iter().any(|seen| seen == id) {
            return Err(invalid("block ids must be unique"));
        }
        self.ids.push(id.to_owned());
        self.nodes.push((id.to_owned(), kind));
        self.blocks += 1;
        if self.blocks > MAX_BLOCKS_V3 {
            return Err(invalid("too many blocks"));
        }
        Ok(id.to_owned())
    }
    fn text(
        &mut self,
        item: &Map<String, Value>,
        key: &str,
        required: bool,
        max: usize,
    ) -> Result<Option<String>, DocumentError> {
        match item.get(key) {
            None if required => Err(invalid("a required text is missing")),
            None => Ok(None),
            Some(Value::String(text)) => {
                if text.chars().count() > max || (required && text.trim().is_empty()) {
                    return Err(invalid("text is empty or too long"));
                }
                self.total += text.chars().count();
                if self.total > MAX_TEXT_TOTAL {
                    return Err(invalid("document text is too long"));
                }
                self.text.push(text.clone());
                Ok(Some(text.clone()))
            }
            Some(_) => Err(invalid("text must be a string")),
        }
    }
    fn media(&mut self, item: &Map<String, Value>) -> Result<String, DocumentError> {
        let id = item.get("media_id").and_then(Value::as_str).unwrap_or("");
        if !safe_media_id(id) {
            return Err(invalid("media_id is not a media id"));
        }
        self.images.push((id.to_owned(), "content".into()));
        Ok(id.to_owned())
    }
}

fn keys(
    item: &Map<String, Value>,
    required: &[&str],
    optional: &[&str],
) -> Result<(), DocumentError> {
    for key in required {
        if !item.contains_key(*key) {
            return Err(invalid("a required field is missing"));
        }
    }
    if item
        .keys()
        .any(|key| !required.contains(&key.as_str()) && !optional.contains(&key.as_str()))
    {
        return Err(invalid("unknown field in a v3 block"));
    }
    Ok(())
}

fn object(value: &Value) -> Result<&Map<String, Value>, DocumentError> {
    value
        .as_object()
        .ok_or_else(|| invalid("block must be an object"))
}

fn list<'a>(item: &'a Map<String, Value>, key: &str) -> Result<&'a [Value], DocumentError> {
    item.get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| invalid("a list is missing"))
}

fn img(media: &str, alt: &str) -> String {
    format!(
        "<img src=\"/media/{media}\" alt=\"{}\" loading=\"lazy\" decoding=\"async\">",
        escape(alt)
    )
}

fn caption(text: Option<&str>) -> String {
    text.filter(|c| !c.is_empty())
        .map(|c| format!("<figcaption>{}</figcaption>", escape(c)))
        .unwrap_or_default()
}

/// Validates a v3 document and renders its blocks. The storefront wraps the html in
/// `<article class="uj" data-ua-item=.. data-ua-template=.. data-ua-category=..>`.
pub fn validate_v3(value: &Value) -> Result<CheckedDocument, DocumentError> {
    let bytes = serde_json::to_vec(value)
        .map(|b| b.len())
        .unwrap_or(MAX_BYTES_V3 + 1);
    if bytes > MAX_BYTES_V3 {
        return Err(invalid("document is too large"));
    }
    let root = object(value)?;
    keys(root, &["schema", "blocks"], &["preset", "rubric"])?;
    if root.get("schema").and_then(Value::as_str) != Some(SCHEMA_V3) {
        return Err(invalid("document schema must be document/v3"));
    }
    if let Some(preset) = root.get("preset") {
        if !preset.as_str().is_some_and(|p| PRESETS.contains(&p)) {
            return Err(invalid("unknown article preset"));
        }
    }
    if let Some(rubric) = root.get("rubric") {
        if !rubric.as_str().is_some_and(valid_scope_key) {
            return Err(invalid("rubric is not a scope key"));
        }
    }
    let mut walk = Walk {
        ids: Vec::new(),
        nodes: Vec::new(),
        text: Vec::new(),
        total: 0,
        blocks: 0,
        images: Vec::new(),
        plain: Vec::new(),
        h1: false,
    };
    let mut html = String::new();
    for block in list(root, "blocks")? {
        html.push_str(&block_html(object(block)?, &mut walk, true)?);
    }
    Ok(CheckedDocument {
        value: value.clone(),
        html,
        text: walk.text.join("\n"),
        images: walk.images,
        plain: walk.plain,
    })
}

/// Layout nodes of a v3 document: `(block id, layout kind)` in document order.
pub fn v3_nodes(value: &Value) -> Result<Vec<(String, &'static str)>, DocumentError> {
    validate_v3(value)?;
    let mut walk = Walk {
        ids: Vec::new(),
        nodes: Vec::new(),
        text: Vec::new(),
        total: 0,
        blocks: 0,
        images: Vec::new(),
        plain: Vec::new(),
        h1: false,
    };
    let root = object(value)?;
    for block in list(root, "blocks")? {
        block_html(object(block)?, &mut walk, true)?;
    }
    Ok(walk.nodes)
}

fn wrap(kind: &str, id: &str, extra: &str, inner: &str) -> String {
    format!("<div class=\"uj-b uj-{kind}\" data-ua-node=\"{id}\"{extra}>{inner}</div>")
}

fn block_html(
    item: &Map<String, Value>,
    walk: &mut Walk,
    top: bool,
) -> Result<String, DocumentError> {
    let kind = item.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "hero" if top => {
            keys(
                item,
                &["id", "type", "media_id", "alt", "title"],
                &["kicker", "dek", "luma", "luma_w", "luma_h"],
            )?;
            let id = walk.id(item, "hero")?;
            let media = walk.media(item)?;
            let alt = walk.text(item, "alt", true, MAX_ALT)?.unwrap_or_default();
            let title = walk.text(item, "title", true, 200)?.unwrap_or_default();
            let kicker = walk.text(item, "kicker", false, 80)?;
            let dek = walk.text(item, "dek", false, 400)?;
            // Upload-time brightness of the picture (8×8 luma grid, written by the admin from the
            // sanitizer, never by the client): the scrim the title needs per breakpoint and align.
            let need = match hero_luma(item)? {
                None => String::from(" data-need=\"unknown\""),
                Some((grid, w, h)) => {
                    let needs = hero_needs(&grid, w, h);
                    let mut attrs = String::from(" data-need=\"known\"");
                    for (bp, row) in ["d", "p"].iter().zip(needs) {
                        for (align, step) in ["s", "c", "e"].iter().zip(row) {
                            attrs.push_str(&format!(" data-n{bp}{align}=\"{step}\""));
                        }
                    }
                    attrs
                }
            };
            let kicker = kicker
                .map(|k| format!("<p class=\"uj-kicker\">{}</p>", escape(&k)))
                .unwrap_or_default();
            let dek = dek
                .map(|d| format!("<p class=\"uj-dek\">{}</p>", escape(&d)))
                .unwrap_or_default();
            let level = if walk.h1 { "h2" } else { "h1" };
            walk.h1 = true;
            Ok(wrap("hero", &id, &need, &format!(
                "<div class=\"uj-pic\">{}<div class=\"uj-scrim\" aria-hidden=\"true\"></div><div class=\"uj-box\">{kicker}<{level}>{}</{level}>{dek}</div></div>",
                img(&media, &alt), escape(&title)
            )))
        }
        "heading" if item.contains_key("title") => {
            keys(item, &["id", "type", "title"], &["dek"])?;
            let id = walk.id(item, "text")?;
            let title = walk.text(item, "title", true, 200)?.unwrap_or_default();
            let dek = walk
                .text(item, "dek", false, 400)?
                .map(|d| format!("<p class=\"uj-dek\">{}</p>", escape(&d)))
                .unwrap_or_default();
            // Without a hero the first heading is the article title: h1, later ones h2.
            let level = if walk.h1 { "h2" } else { "h1" };
            walk.h1 = true;
            Ok(wrap(
                "heading",
                &id,
                "",
                &format!("<{level}>{}</{level}>{dek}", escape(&title)),
            ))
        }
        "run" => {
            keys(item, &["id", "type", "paragraphs"], &["figures"])?;
            let id = walk.id(item, "run")?;
            let mut figures = String::new();
            if let Some(list) = item.get("figures") {
                let list = list
                    .as_array()
                    .ok_or_else(|| invalid("figures must be a list"))?;
                if list.len() > 2 {
                    return Err(invalid("a run holds at most two wrapped figures"));
                }
                for figure in list {
                    let figure = object(figure)?;
                    if figure.get("type").and_then(Value::as_str) != Some("figure") {
                        return Err(invalid("only figures wrap inside a run"));
                    }
                    // `<run>.<figure>`: the guard finds the run of a wrapped figure by its id.
                    let prefix = format!("{id}.");
                    if !figure
                        .get("id")
                        .and_then(Value::as_str)
                        .is_some_and(|f| f.starts_with(&prefix))
                    {
                        return Err(invalid(
                            "a wrapped figure id starts with its run id and a dot",
                        ));
                    }
                    figures.push_str(&figure_html(figure, walk, "uj-wrapfig")?);
                }
            }
            let mut body = String::new();
            let paragraphs = list(item, "paragraphs")?;
            if paragraphs.is_empty() || paragraphs.len() > 40 {
                return Err(invalid("a run has 1 to 40 paragraphs"));
            }
            for paragraph in paragraphs {
                match paragraph {
                    Value::String(text) => {
                        if text.chars().count() > MAX_TEXT {
                            return Err(invalid("paragraph is too long"));
                        }
                        walk.total += text.chars().count();
                        walk.text.push(text.clone());
                        body.push_str(&format!("<p>{}</p>", escape(text)));
                    }
                    Value::Object(inner)
                        if inner.get("type").and_then(Value::as_str) == Some("paragraph") =>
                    {
                        body.push_str(&v2_html(inner, walk)?);
                    }
                    _ => return Err(invalid("a paragraph is text or a v2 paragraph")),
                }
            }
            if walk.total > MAX_TEXT_TOTAL {
                return Err(invalid("document text is too long"));
            }
            Ok(wrap(
                "run",
                &id,
                "",
                &format!("<div class=\"uj-flow\">{figures}{body}</div>"),
            ))
        }
        "figure" => figure_html(item, walk, "uj-b uj-figure"),
        "gallery" if item.contains_key("arrangement") => {
            keys(item, &["id", "type", "arrangement", "items"], &["caption"])?;
            let id = walk.id(item, "block")?;
            let arrangement = item
                .get("arrangement")
                .and_then(Value::as_str)
                .filter(|a| ARRANGEMENTS.contains(a))
                .ok_or_else(|| invalid("unknown gallery arrangement"))?;
            let items = list(item, "items")?;
            if !(MIN_GALLERY..=MAX_GALLERY).contains(&items.len()) {
                return Err(invalid("a gallery has 2 to 6 pictures"));
            }
            let mut pics = String::new();
            for entry in items {
                let entry = object(entry)?;
                keys(entry, &["media_id", "alt"], &[])?;
                let media = walk.media(entry)?;
                let alt = walk.text(entry, "alt", true, MAX_ALT)?.unwrap_or_default();
                pics.push_str(&format!(
                    "<div class=\"uj-pic\">{}</div>",
                    img(&media, &alt)
                ));
            }
            let cap = walk.text(item, "caption", false, 400)?;
            Ok(wrap(
                "gallery",
                &id,
                &format!(" data-arrangement=\"{arrangement}\""),
                &format!(
                    "<figure><div class=\"uj-strip\">{pics}</div>{}</figure>",
                    caption(cap.as_deref())
                ),
            ))
        }
        "quote" if item.contains_key("text") => {
            keys(item, &["id", "type", "text"], &["cite"])?;
            let id = walk.id(item, "block")?;
            let text = walk.text(item, "text", true, 400)?.unwrap_or_default();
            let cite = walk
                .text(item, "cite", false, 120)?
                .map(|c| format!("<cite>{}</cite>", escape(&c)))
                .unwrap_or_default();
            Ok(wrap(
                "quote",
                &id,
                "",
                &format!("<blockquote><p>{}</p>{cite}</blockquote>", escape(&text)),
            ))
        }
        "aside" => {
            keys(item, &["id", "type", "title", "items"], &[])?;
            let id = walk.id(item, "block")?;
            let title = walk.text(item, "title", true, 120)?.unwrap_or_default();
            let mut rows = String::new();
            let items = list(item, "items")?;
            if items.is_empty() || items.len() > MAX_ITEMS {
                return Err(invalid("an aside has 1 to 12 items"));
            }
            for entry in items {
                let entry = object(entry)?;
                keys(entry, &["title"], &["when", "text"])?;
                let when = walk
                    .text(entry, "when", false, 40)?
                    .map(|w| format!("<time>{}</time>", escape(&w)))
                    .unwrap_or_default();
                let head = walk.text(entry, "title", true, 120)?.unwrap_or_default();
                let text = walk
                    .text(entry, "text", false, 400)?
                    .map(|t| format!("<span>{}</span>", escape(&t)))
                    .unwrap_or_default();
                rows.push_str(&format!("<li>{when}<b>{}</b>{text}</li>", escape(&head)));
            }
            Ok(wrap(
                "aside",
                &id,
                "",
                &format!("<aside><h3>{}</h3><ol>{rows}</ol></aside>", escape(&title)),
            ))
        }
        "steps" => {
            keys(item, &["id", "type", "items"], &[])?;
            let id = walk.id(item, "block")?;
            let items = list(item, "items")?;
            if items.is_empty() || items.len() > MAX_ITEMS {
                return Err(invalid("steps have 1 to 12 items"));
            }
            let mut out = String::new();
            for (index, entry) in items.iter().enumerate() {
                let entry = object(entry)?;
                keys(entry, &["title", "text"], &[])?;
                let head = walk.text(entry, "title", true, 120)?.unwrap_or_default();
                let text = walk.text(entry, "text", true, 800)?.unwrap_or_default();
                out.push_str(&format!(
                    "<section data-step=\"{index}\"><h3>{}</h3><p>{}</p></section>",
                    escape(&head),
                    escape(&text)
                ));
            }
            Ok(wrap("steps", &id, "", &out))
        }
        "row" if top => {
            keys(item, &["id", "type", "children"], &[])?;
            let id = walk.id(item, "row")?;
            let children = list(item, "children")?;
            if children.len() != 2 {
                return Err(invalid("a row has two children"));
            }
            let mut inner = String::new();
            for child in children {
                let child = object(child)?;
                let child_type = child.get("type").and_then(Value::as_str).unwrap_or("");
                if !matches!(child_type, "figure" | "run" | "aside" | "steps" | "quote") {
                    return Err(invalid(
                        "a row child is a figure, run, aside, steps or quote",
                    ));
                }
                inner.push_str(&block_html(child, walk, false)?);
            }
            Ok(wrap("row", &id, "", &inner))
        }
        "hero" | "row" => Err(invalid("hero and row live at the top level")),
        _ => {
            // A v2 block with an id: v2 validation and v2 markup, inside a v3 node.
            let id = walk.id(item, "block")?;
            let mut inner = item.clone();
            inner.remove("id");
            Ok(wrap("v2", &id, "", &v2_html(&inner, walk)?))
        }
    }
}

fn figure_html(
    item: &Map<String, Value>,
    walk: &mut Walk,
    class: &str,
) -> Result<String, DocumentError> {
    keys(item, &["id", "type", "media_id", "alt"], &["caption"])?;
    let id = walk.id(item, "media")?;
    let media = walk.media(item)?;
    let alt = walk.text(item, "alt", true, MAX_ALT)?.unwrap_or_default();
    let cap = walk.text(item, "caption", false, 400)?;
    Ok(format!(
        "<figure class=\"{class}\" data-ua-node=\"{id}\"><div class=\"uj-pic\">{}</div>{}</figure>",
        img(&media, &alt),
        caption(cap.as_deref())
    ))
}

fn v2_html(block: &Map<String, Value>, walk: &mut Walk) -> Result<String, DocumentError> {
    let checked =
        validate_v2(&json!({"schema": SCHEMA_V2, "blocks": [Value::Object(block.clone())]}))?;
    walk.total += checked.text.chars().count();
    if walk.total > MAX_TEXT_TOTAL {
        return Err(invalid("document text is too long"));
    }
    walk.text.push(checked.text);
    walk.images.extend(checked.images);
    walk.plain.extend(checked.plain);
    let html = checked.html;
    let inner = html
        .strip_prefix("<article class=\"uad-article\">")
        .and_then(|h| h.strip_suffix("</article>"))
        .unwrap_or(&html);
    Ok(inner.to_owned())
}

/// `luma` (128 hex digits), `luma_w`, `luma_h` of a hero, all three or none.
pub fn hero_luma(item: &Map<String, Value>) -> Result<Option<([u8; 64], u32, u32)>, DocumentError> {
    let (Some(raw), Some(w), Some(h)) = (item.get("luma"), item.get("luma_w"), item.get("luma_h"))
    else {
        if item.contains_key("luma") || item.contains_key("luma_w") || item.contains_key("luma_h") {
            return Err(invalid("luma, luma_w and luma_h come together"));
        }
        return Ok(None);
    };
    let grid = raw
        .as_str()
        .and_then(parse_luma)
        .ok_or_else(|| invalid("luma is 128 hex digits"))?;
    let side = |v: &Value| {
        v.as_u64()
            .filter(|n| (1..=20_000).contains(n))
            .map(|n| n as u32)
    };
    match (side(w), side(h)) {
        (Some(w), Some(h)) => Ok(Some((grid, w, h))),
        _ => Err(invalid("luma_w and luma_h are 1 to 20000")),
    }
}

pub fn parse_luma(raw: &str) -> Option<[u8; 64]> {
    if raw.len() != 128 || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut grid = [0u8; 64];
    for (index, cell) in grid.iter_mut().enumerate() {
        *cell = u8::from_str_radix(&raw[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(grid)
}

/// Text box of the hero in display fractions (x0, x1, y0, y1), as in the designer proto:
/// 70 % wide from 6 % on desktop, 92 % from 4 % on phone, 40 % high at start / center / end.
pub const HERO_BOX_X: [(f64, f64); 2] = [(0.06, 0.76), (0.04, 0.96)];
pub const HERO_BOX_Y: [(f64, f64); 3] = [(0.06, 0.46), (0.30, 0.70), (0.54, 0.94)];
/// Display aspects a hero may take per breakpoint; the need is the worst of them, so an aspect
/// change in the editor never needs a new measurement.
const HERO_ASPECTS: [&[f64]; 2] = [
    &[21.0 / 9.0, 16.0 / 9.0, 3.0 / 2.0],
    &[4.0 / 5.0, 1.0, 3.0 / 4.0],
];

/// Scrim steps (tenths) white hero text needs: `[desktop, phone][start, center, end]`.
pub fn hero_needs(grid: &[u8; 64], width: u32, height: u32) -> [[u8; 3]; 2] {
    let source = f64::from(width) / f64::from(height.max(1));
    let mut out = [[0u8; 3]; 2];
    for bp in 0..2 {
        for (align, (y0, y1)) in HERO_BOX_Y.iter().enumerate() {
            let (x0, x1) = HERO_BOX_X[bp];
            let mut brightest = 0u8;
            for display in HERO_ASPECTS[bp] {
                // object-fit: cover, centred.
                let (vx, vy) = if source > *display {
                    (display / source, 1.0)
                } else {
                    (1.0, source / display)
                };
                let (ox, oy) = ((1.0 - vx) / 2.0, (1.0 - vy) / 2.0);
                let cells = |a: f64, b: f64, o: f64, v: f64| {
                    let lo = ((o + a * v) * 8.0).floor().clamp(0.0, 7.0) as usize;
                    let hi = ((o + b * v) * 8.0).ceil().clamp(1.0, 8.0) as usize;
                    lo..hi.max(lo + 1)
                };
                for row in cells(*y0, *y1, oy, vy) {
                    for col in cells(x0, x1, ox, vx) {
                        brightest = brightest.max(grid[row * 8 + col]);
                    }
                }
            }
            out[bp][align] = scrim_step(u64::from(brightest) * 1000 / 255);
        }
    }
    out
}

/// Black scrim alpha white text needs over a picture whose brightest cell has relative luminance
/// `luma_max / 1000`: contrast 1.05 / (L (1 - a) + 0.05) >= 4.5, so a >= 1 - 0.18333 / L.
pub fn scrim_needed(luma_max: u64) -> f64 {
    let luma = (luma_max.min(MAX_LUMA) as f64) / 1000.0;
    let limit = 1.05 / 4.5 - 0.05;
    if luma <= limit {
        0.0
    } else {
        1.0 - limit / luma
    }
}

/// `scrim_needed` rounded up to tenths (0..9), the step the storefront CSS maps to an alpha.
pub fn scrim_step(luma_max: u64) -> u8 {
    let need = scrim_needed(luma_max);
    ((need * 10.0 - 1e-9).ceil().clamp(0.0, 9.0)) as u8
}

/// A layout rule the upgrade suggests for a block: `(node, prop, value)` at item scope.
pub type UpgradeRule = (String, &'static str, &'static str);

/// v2 → v3, once: ids assigned, paragraphs grouped into runs, images become figures with the
/// matching `place` (ARCH §8: full → wide, center → text, left/right → inset without wrap).
/// Every other v2 block keeps its exact v2 content and markup inside a v3 node.
pub fn upgrade_v2_to_v3(
    v2: &Value,
    preset: &str,
    mut next_id: impl FnMut() -> String,
) -> Result<(Value, Vec<UpgradeRule>), DocumentError> {
    validate_v2(v2)?;
    let blocks = v2
        .get("blocks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out: Vec<Value> = Vec::new();
    let mut rules: Vec<UpgradeRule> = Vec::new();
    let mut run: Vec<Value> = Vec::new();
    let flush = |run: &mut Vec<Value>,
                 out: &mut Vec<Value>,
                 next_id: &mut dyn FnMut() -> String| {
        if !run.is_empty() {
            out.push(json!({"id": next_id(), "type": "run", "paragraphs": std::mem::take(run)}));
        }
    };
    for block in blocks {
        let kind = block
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if kind == "paragraph" {
            run.push(block);
            continue;
        }
        flush(&mut run, &mut out, &mut next_id);
        let id = next_id();
        if kind == "image" {
            let layout = block
                .get("layout")
                .and_then(Value::as_str)
                .unwrap_or("center");
            let place = match layout {
                "full" => "wide",
                "left" | "right" => "inset",
                _ => "text",
            };
            let mut figure = json!({"id": id, "type": "figure", "media_id": block["media_id"], "alt": block.get("alt").cloned().unwrap_or(json!("Picture"))});
            if figure["alt"].as_str().is_some_and(|a| a.trim().is_empty()) {
                figure["alt"] = json!("Picture");
            }
            // "Text stays as it is": the caption moves with its picture.
            if let Some(caption) = block
                .get("caption")
                .and_then(Value::as_str)
                .filter(|c| !c.trim().is_empty())
            {
                figure["caption"] = json!(caption);
            }
            rules.push((id.clone(), "place", place));
            out.push(figure);
            continue;
        }
        // A v2 quote becomes the v3 pull quote (R4-m-10) when nothing would be lost: plain or
        // bold/italic runs (the pull quote sets its own weight), 1 to 400 characters.
        if kind == "quote" {
            if let Some(text) = quote_text(&block) {
                out.push(json!({"id": id, "type": "quote", "text": text}));
                continue;
            }
        }
        // A v2 heading becomes the v3 heading (R5 n-4), so it outranks the pull quote under it;
        // only when its text fits the v3 title (plain or bold/italic, 1 to 200 characters).
        if kind == "heading" {
            if let Some(text) = quote_text(&block).filter(|text| text.chars().count() <= 200) {
                out.push(json!({"id": id, "type": "heading", "title": text}));
                continue;
            }
        }
        let mut kept = block.as_object().cloned().unwrap_or_default();
        kept.insert("id".into(), json!(id));
        out.push(Value::Object(kept));
    }
    flush(&mut run, &mut out, &mut next_id);
    let preset = if PRESETS.contains(&preset) {
        preset
    } else {
        "blank"
    };
    let doc = json!({"schema": SCHEMA_V3, "preset": preset, "blocks": out});
    validate_v3(&doc)?;
    Ok((doc, rules))
}

/// Plain text of a v2 quote, when its runs carry no mark beyond bold and italic.
fn quote_text(block: &Value) -> Option<String> {
    let runs = block.get("runs")?.as_array()?;
    let mut text = String::new();
    for item in runs {
        let marks = item
            .get("marks")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if marks
            .iter()
            .any(|mark| !matches!(mark.as_str(), Some("bold" | "italic")))
        {
            return None;
        }
        text.push_str(item.get("text")?.as_str()?);
    }
    let text = text.trim().to_owned();
    (!text.is_empty() && text.chars().count() <= 400).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_layout_has_exactly_one_h1() {
        let hero = json!({"schema":"document/v3","preset":"longread","blocks":[
            {"id":"h","type":"hero","media_id":"m","alt":"a","title":"Winter light"},
            {"id":"t","type":"heading","title":"Second"}
        ]});
        let guide = json!({"schema":"document/v3","preset":"guide","blocks":[
            {"id":"a","type":"heading","title":"How the kettle is tested"},
            {"id":"b","type":"heading","title":"The drop"}
        ]});
        for doc in [hero, guide] {
            let html = validate_v3(&doc).unwrap().html;
            assert_eq!(html.matches("<h1>").count(), 1, "{html}");
        }
        let html = validate_v3(&json!({"schema":"document/v3","blocks":[{"id":"a","type":"heading","title":"T"},{"id":"b","type":"heading","title":"U"}]})).unwrap().html;
        assert!(
            html.contains("<h1>T</h1>") && html.contains("<h2>U</h2>"),
            "{html}"
        );
    }

    #[test]
    fn upgrade_turns_a_plain_v2_heading_into_the_v3_heading() {
        let v2 = json!({"schema":"document/v2","blocks":[
            {"type":"heading","runs":[{"text":"The drop","marks":[]}],"level":2,"style":"section","align":"start"},
            {"type":"quote","runs":[{"text":"Light is the material","marks":[]}],"style":"body","align":"start"}
        ]});
        let mut n = 0;
        let (doc, _) = upgrade_v2_to_v3(&v2, "blank", || {
            n += 1;
            format!("blk_{n}")
        })
        .unwrap();
        assert_eq!(doc["blocks"][0]["type"], "heading");
        assert_eq!(doc["blocks"][0]["title"], "The drop");
        assert!(doc["blocks"][0].get("runs").is_none());
        let html = validate_v3(&doc).unwrap().html;
        assert!(html.contains("<h1>The drop</h1>"), "{html}");
    }

    #[test]
    fn upgrade_turns_a_plain_v2_quote_into_the_pull_quote() {
        let v2 = json!({"schema":"document/v2","blocks":[
            {"type":"quote","runs":[{"text":"Light is ","marks":[]},{"text":"the material","marks":["italic"]}],"style":"body","align":"start"},
            {"type":"quote","runs":[{"text":"See the ","marks":[]},{"text":"note","marks":["mark"]}],"style":"body","align":"start"}
        ]});
        let (doc, _) = upgrade_v2_to_v3(&v2, "longread", counter()).unwrap();
        assert_eq!(doc["blocks"][0]["type"], "quote");
        assert_eq!(doc["blocks"][0]["text"], "Light is the material");
        assert!(doc["blocks"][0].get("runs").is_none());
        assert!(validate_v3(&doc)
            .unwrap()
            .html
            .contains("<blockquote><p>Light is the material</p></blockquote>"));
        // A highlight the pull quote cannot carry: the quote keeps its v2 content.
        assert!(doc["blocks"][1].get("runs").is_some());
    }

    fn counter() -> impl FnMut() -> String {
        let mut n = 0u8;
        move || {
            n += 1;
            new_block_id([n, 0, 0, 0, n])
        }
    }

    fn v2() -> Value {
        json!({"schema":"document/v2","blocks":[
            {"type":"heading","level":2,"runs":[{"text":"Winter light","marks":[]}],"style":"section","align":"start"},
            {"type":"paragraph","runs":[{"text":"First","marks":["bold"]}],"style":"body","align":"start"},
            {"type":"paragraph","runs":[{"text":"Second","marks":[]}],"style":"body","align":"start"},
            {"type":"image","media_id":"m-1","preset":"content","layout":"full","width_pct":100,"alt":"A room"},
            {"type":"image","media_id":"m-2","preset":"content","layout":"left","width_pct":50,"alt":"A lamp","caption":"Two lamps at two heights"},
            {"type":"paragraph","runs":[{"text":"Third","marks":[]}],"style":"body","align":"start"}
        ]})
    }

    #[test]
    fn upgrade_v2_assigns_ids_once() {
        let (doc, _) = upgrade_v2_to_v3(&v2(), "longread", counter()).unwrap();
        let ids: Vec<&str> = doc["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids.len(), 5, "heading, run, figure, figure, run");
        assert!(ids
            .iter()
            .all(|id| id.starts_with("blk_") && id.len() == 12));
        // A v3 document is not upgraded again: it is validated as it is, ids unchanged.
        let again = validate_v3(&doc).unwrap();
        assert_eq!(again.value, doc);
        assert!(upgrade_v2_to_v3(&doc, "longread", counter()).is_err());
    }

    #[test]
    fn upgrade_maps_image_layouts() {
        let (doc, rules) = upgrade_v2_to_v3(&v2(), "longread", counter()).unwrap();
        let blocks = doc["blocks"].as_array().unwrap();
        assert_eq!(blocks[1]["type"], "run");
        assert_eq!(blocks[1]["paragraphs"].as_array().unwrap().len(), 2);
        assert_eq!(blocks[2]["type"], "figure");
        let places: Vec<&str> = rules.iter().map(|r| r.2).collect();
        assert_eq!(places, ["wide", "inset"]);
        assert!(rules.iter().all(|r| r.1 == "place"));
        assert_eq!(blocks[3]["caption"], "Two lamps at two heights");
        assert!(blocks[2].get("caption").is_none());
        // Marks of v2 paragraphs survive inside the run.
        assert!(validate_v3(&doc)
            .unwrap()
            .html
            .contains("<strong>First</strong>"));
    }

    #[test]
    fn rejects_wrap_outside_run() {
        let doc = json!({"schema":"document/v3","blocks":[{"id":"a","type":"run","paragraphs":["x"],"figures":[{"id":"b","type":"quote","text":"no"}]}]});
        assert!(validate_v3(&doc).is_err());
        let ok = json!({"schema":"document/v3","blocks":[{"id":"a","type":"run","paragraphs":["x"],"figures":[{"id":"a.b","type":"figure","media_id":"m-1","alt":"Lamp"}]}]});
        assert!(validate_v3(&ok)
            .unwrap()
            .html
            .contains("class=\"uj-wrapfig\" data-ua-node=\"a.b\""));
        let loose = json!({"schema":"document/v3","blocks":[{"id":"a","type":"run","paragraphs":["x"],"figures":[{"id":"b","type":"figure","media_id":"m-1","alt":"Lamp"}]}]});
        assert!(validate_v3(&loose).is_err());
    }

    #[test]
    fn rejects_hero_without_alt() {
        let doc = json!({"schema":"document/v3","blocks":[{"id":"h","type":"hero","media_id":"m-1","title":"T"}]});
        assert!(validate_v3(&doc).is_err());
        let empty = json!({"schema":"document/v3","blocks":[{"id":"h","type":"hero","media_id":"m-1","alt":" ","title":"T"}]});
        assert!(validate_v3(&empty).is_err());
    }

    #[test]
    fn limits_same_as_v2() {
        let many: Vec<Value> = (0..121)
            .map(|i| json!({"id": format!("q{i}"), "type":"quote","text":"x"}))
            .collect();
        assert!(validate_v3(&json!({"schema":"document/v3","blocks":many})).is_err());
        let dup = json!({"schema":"document/v3","blocks":[{"id":"a","type":"quote","text":"x"},{"id":"a","type":"quote","text":"y"}]});
        assert!(validate_v3(&dup).is_err());
        let long = "x".repeat(MAX_TEXT + 1);
        assert!(validate_v3(
            &json!({"schema":"document/v3","blocks":[{"id":"a","type":"run","paragraphs":[long]}]})
        )
        .is_err());
        let bad_id =
            json!({"schema":"document/v3","blocks":[{"id":"A\"><x","type":"quote","text":"x"}]});
        assert!(validate_v3(&bad_id).is_err());
    }

    #[test]
    fn render_escapes_all_text() {
        let doc = json!({"schema":"document/v3","blocks":[
            {"id":"h","type":"hero","media_id":"m-1","alt":"<a>","title":"<script>x</script>","dek":"a & b"},
            {"id":"q","type":"quote","text":"<b>","cite":"\"me\""},
            {"id":"s","type":"aside","title":"<i>","items":[{"when":"<1>","title":"<2>","text":"<3>"}]}
        ]});
        let html = validate_v3(&doc).unwrap().html;
        assert!(
            !html.contains("<script>")
                && !html.contains("<i>")
                && !html.contains("<1>")
                && !html.contains("<a>")
        );
        assert!(
            html.contains("<p>&lt;b&gt;</p>") && html.contains("&quot;me&quot;")
                || html.contains("\"me\"")
        );
        assert!(html.contains("&lt;script&gt;") && html.contains("a &amp; b"));
    }

    #[test]
    fn v2_documents_still_render() {
        let checked = validate_v2(&v2()).unwrap();
        assert!(checked.html.starts_with("<article class=\"uad-article\">"));
        let (doc, _) = upgrade_v2_to_v3(&v2(), "blank", counter()).unwrap();
        let html = validate_v3(&doc).unwrap().html;
        assert!(
            html.contains("<h1>Winter light</h1>"),
            "a plain v2 heading becomes the v3 heading (R5 n-4)"
        );
        let marked = json!({"schema":"document/v2","blocks":[
            {"type":"heading","level":2,"runs":[{"text":"See the ","marks":[]},{"text":"note","marks":["mark"]}],"style":"section","align":"start"}
        ]});
        let (doc, _) = upgrade_v2_to_v3(&marked, "blank", counter()).unwrap();
        let html = validate_v3(&doc).unwrap().html;
        assert!(
            html.contains("uj-v2"),
            "a heading v3 cannot hold keeps its v2 markup inside a node"
        );
    }

    #[test]
    fn auto_scrim_reaches_aa_for_luma_0_to_1() {
        for luma in (0..=1000).step_by(25) {
            let alpha = f64::from(scrim_step(luma)) / 10.0;
            let effective = (luma as f64 / 1000.0) * (1.0 - alpha);
            let contrast = 1.05 / (effective + 0.05);
            assert!(
                contrast >= 4.5 - 1e-9,
                "luma {luma}: alpha {alpha} gives {contrast}"
            );
        }
        assert_eq!(scrim_step(100), 0);
        assert_eq!(scrim_step(1000), 9);
    }

    fn dawn() -> String {
        // Bright sky in the top half, dark ground below (the art "dawn").
        (0..64).map(|i| if i < 32 { "f0" } else { "08" }).collect()
    }

    #[test]
    fn hero_needs_follow_the_text_box() {
        let grid = parse_luma(&dawn()).unwrap();
        let needs = hero_needs(&grid, 1600, 1000);
        assert!(
            needs[0][0] >= 8,
            "title over the sky needs a strong scrim: {needs:?}"
        );
        assert!(
            needs[0][2] <= 2,
            "title over the ground needs little: {needs:?}"
        );
        let doc = json!({"schema":"document/v3","blocks":[{"id":"h","type":"hero","media_id":"m-1","alt":"Dawn","title":"T","luma":dawn(),"luma_w":1600,"luma_h":1000}]});
        let html = validate_v3(&doc).unwrap().html;
        assert!(html.contains("data-need=\"known\"") && html.contains("data-nds=\""));
        let unknown = json!({"schema":"document/v3","blocks":[{"id":"h","type":"hero","media_id":"m-1","alt":"Dawn","title":"T"}]});
        assert!(validate_v3(&unknown)
            .unwrap()
            .html
            .contains("data-need=\"unknown\""));
        let half = json!({"schema":"document/v3","blocks":[{"id":"h","type":"hero","media_id":"m-1","alt":"Dawn","title":"T","luma":dawn()}]});
        assert!(validate_v3(&half).is_err());
    }

    #[test]
    fn block_ids_are_node_ids() {
        let id = new_block_id([255, 1, 2, 3, 4]);
        assert!(valid_block_id(&id) && id.starts_with("blk_") && id.len() == 12);
        let doc = json!({"schema":"document/v3","preset":"guide","blocks":[{"id":"gd_row","type":"row","children":[{"id":"gd_row.media","type":"figure","media_id":"m","alt":"Kettle"},{"id":"gd_steps","type":"steps","items":[{"title":"One","text":"First"}]}]}]});
        let nodes = v3_nodes(&doc).unwrap();
        assert_eq!(
            nodes,
            vec![
                ("gd_row".to_owned(), "row"),
                ("gd_row.media".to_owned(), "media"),
                ("gd_steps".to_owned(), "block")
            ]
        );
    }
}
