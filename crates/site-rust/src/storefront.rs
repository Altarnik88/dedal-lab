//! Public demo storefront for the reference adapter ("Acme Store").
//!
//! These routes are unsigned and read-only. They are what a browser sees on
//! the site: the product page used by the visual editor preview, the public
//! catalog JSON used for photos and article product cards, and local
//! placeholder photos. A real site keeps its own storefront; see
//! `docs/adapters.md` for the contract.

use super::App;
use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

pub(super) async fn products(State(state): State<App>) -> Response {
    let items = state.catalog.lock().expect("catalog").public_products();
    Json(json!({ "items": items })).into_response()
}

pub(super) async fn store() -> Response {
    Json(json!({ "name": crate::store::name(), "currency": crate::store::currency() }))
        .into_response()
}

pub(super) async fn overrides() -> Response {
    Json(json!({ "sku_overrides": {} })).into_response()
}

pub(super) async fn home(State(state): State<App>) -> Response {
    let items = state.catalog.lock().expect("catalog").public_products();
    let mut cards = String::new();
    for item in &items {
        cards.push_str(&format!(
            r#"<a class="tile" href="/product/{slug}"><img src="/{photo}" alt="" loading="lazy" width="240" height="240"><span>{name}</span><b>{price}</b></a>"#,
            slug = esc(text(item, "slug")),
            photo = esc(first_photo(item)),
            name = esc(text(item, "name")),
            price = crate::store::format_money(item["price"].as_i64().unwrap_or(0)),
        ));
    }
    page(
        "Acme Store",
        &format!(
            r#"<main id="view-home"><h1>Acme Store</h1><p class="lead">Demo storefront for the reference adapter. All goods are synthetic.</p><div class="grid">{cards}</div></main>"#
        ),
    )
}

pub(super) async fn product(State(state): State<App>, Path(slug): Path<String>) -> Response {
    let found = state
        .catalog
        .lock()
        .expect("catalog")
        .public_products()
        .into_iter()
        .find(|item| item["slug"] == slug.as_str());
    let Some(item) = found else {
        return (
            StatusCode::NOT_FOUND,
            Html("<!doctype html><title>Not found</title><h1>Not found</h1>"),
        )
            .into_response();
    };
    let mut rows = String::new();
    for (label, key) in [
        ("Category", "category"),
        ("Condition", "condition"),
        ("Specs", "subtext"),
        ("Dimensions", "dimensions"),
        ("Weight", "weight_label"),
        ("Colour", "color"),
        ("Warranty", "warranty"),
        ("Maker", "maker"),
    ] {
        let value = text(&item, key);
        if !value.is_empty() {
            rows.push_str(&format!("<tr><th>{label}</th><td>{}</td></tr>", esc(value)));
        }
    }
    let description = match text(&item, "description") {
        "" => format!("{} in the Acme Store demo catalog.", text(&item, "name")),
        value => value.to_owned(),
    };
    let head = match current_layout(&state, "product").await {
        Some(sha) => format!(r#"<link rel="stylesheet" href="/layout/{sha}.css" data-ua-layout>"#),
        None => String::new(),
    };
    page_with(
        text(&item, "name"),
        &head,
        &format!(
            r#"<main id="view-product" data-sku="{sku}" data-ua-item="{sku}" data-ua-template="{template}" data-ua-category="{scope_category}">
<nav class="crumbs"><a href="/">Acme Store</a> / <a href="/">{category}</a></nav>
<div class="pdp" data-ua-node="pdp.hero">
<figure id="pdpGallery" data-ua-node="pdp.gallery"><img src="/{photo}" alt="{name}" width="560" height="560"></figure>
<section class="pdp-info" data-ua-node="pdp.info">
<h1 id="pdpTitle" data-ua-node="pdp.title">{name}</h1>
<p id="pdpShortDesc" data-ua-node="pdp.desc">{description}</p>
<p class="price" data-ua-node="pdp.price">{price}</p>
<button id="pdpAddToCartBtn" type="button" data-ua-node="pdp.buy">Add to cart</button>
<table class="specs" data-ua-node="pdp.specs">{rows}</table>
</section>
</div>
</main>"#,
            sku = esc(text(&item, "sku")),
            category = esc(text(&item, "category")),
            template = template_of(&item),
            scope_category = scope_key(text(&item, "category")),
            photo = esc(first_photo(&item)),
            name = esc(text(&item, "name")),
            description = esc(&description),
            price = crate::store::format_money(item["price"].as_i64().unwrap_or(0)),
        ),
    )
}

pub(super) async fn photo(State(state): State<App>, Path(file): Path<String>) -> Response {
    let Some(sku) = file.strip_suffix(".svg") else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let found = state
        .catalog
        .lock()
        .expect("catalog")
        .public_products()
        .into_iter()
        .find(|item| item["sku"] == sku);
    let Some(item) = found else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let body = image_override(
        std::env::var_os("FIXTURE_IMAGES_DIR")
            .as_deref()
            .map(std::path::Path::new),
        sku,
    )
    .unwrap_or_else(|| placeholder_svg(&item));
    (
        [
            (header::CONTENT_TYPE, "image/svg+xml"),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        body,
    )
        .into_response()
}

/// The product's own picture: `<FIXTURE_IMAGES_DIR>/<sku>.svg` when that file exists.
/// Only plain SKUs are looked up, so a request cannot leave the directory.
fn image_override(dir: Option<&std::path::Path>, sku: &str) -> Option<String> {
    let dir = dir?;
    let plain = !sku.is_empty()
        && sku
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !plain {
        return None;
    }
    std::fs::read_to_string(dir.join(format!("{sku}.svg"))).ok()
}

/// A flat local picture: tinted card and an original drawing of the product (see `glyphs`).
/// No caption is drawn into the image; the name is its accessible label.
pub fn placeholder_svg(item: &Value) -> String {
    let bg = match text(item, "bg_hex") {
        "" => "#ECEEF1",
        value => value,
    };
    let drawing = crate::glyphs::for_sku(text(item, "sku")).unwrap_or_else(|| {
        r##"<rect class="a" x="150" y="150" width="180" height="180" rx="16"/>"##.into()
    });
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="480" height="480" viewBox="0 0 480 480" role="img" aria-label="{name}"><style>{style}</style><rect width="480" height="480" fill="{bg}"/>{drawing}</svg>"##,
        name = esc(text(item, "name")),
        style = crate::glyphs::STYLE,
    )
}

fn page(title: &str, body: &str) -> Response {
    page_with(title, "", body)
}

/// Product template of a demo item: the Audio category uses `accessory`, every other one `goods`
/// (admin migration 0011: "Accessory, Audio 6"). An item may name its own `template`.
pub(super) fn template_of(item: &Value) -> String {
    let own = scope_key(text(item, "template"));
    if !own.is_empty() {
        return own;
    }
    if text(item, "category") == "Audio" {
        "accessory"
    } else {
        "goods"
    }
    .to_owned()
}

/// Layout scope key: `[A-Za-z0-9_-]`, at most 48 characters (same rule as the admin).
pub(super) fn scope_key(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .take(48)
        .collect()
}

pub(super) async fn current_layout(state: &App, page: &str) -> Option<String> {
    sqlx::query_scalar::<_, String>(
        "SELECT sha256 FROM layout_releases WHERE page = $1 ORDER BY number DESC LIMIT 1",
    )
    .bind(page)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten()
}

/// `/layout/<sha256>.css`: a published layout stylesheet. The name is its hash, so it never changes.
pub(super) async fn layout_css(State(state): State<App>, Path(file): Path<String>) -> Response {
    let Some(sha) = file
        .strip_suffix(".css")
        .filter(|sha| sha.len() == 64 && sha.chars().all(|c| c.is_ascii_hexdigit()))
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let css = sqlx::query_scalar::<_, String>(
        "SELECT css FROM layout_releases WHERE sha256 = $1 ORDER BY number DESC LIMIT 1",
    )
    .bind(sha)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    match css {
        Some(css) => (
            [
                (header::CONTENT_TYPE, "text/css; charset=utf-8"),
                (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            css,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

fn page_with(title: &str, head: &str, body: &str) -> Response {
    Html(format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>{title}</title><style>{CSS}</style>{head}</head><body><header id="siteHeader"><a class="brand" href="/">Acme Store</a><nav><a href="/">Catalog</a><a href="/">Contacts</a></nav></header>{body}<footer>Acme Store is a synthetic demo site.</footer></body></html>"#,
        title = esc(title),
    ))
    .into_response()
}

const CSS: &str = "*{box-sizing:border-box}body{margin:0;font:16px/1.5 system-ui,sans-serif;color:#1F2933;background:#fff}a{color:inherit}#siteHeader{display:flex;justify-content:space-between;align-items:center;padding:16px 24px;border-bottom:1px solid #E4E7EB}#siteHeader nav a{margin-left:16px;text-decoration:none;color:#52606D}.brand{font-weight:700;text-decoration:none}main{max-width:1120px;margin:0 auto;padding:24px;container:ua-page/inline-size}.lead{color:#52606D}.grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(200px,1fr));gap:16px}.tile{display:flex;flex-direction:column;gap:6px;text-decoration:none;border:1px solid #E4E7EB;padding:12px}.tile img{width:100%;height:auto;background:#F5F7FA}.crumbs{font-size:14px;color:#616E7C;margin-bottom:16px}.pdp{display:grid;grid-template-columns:minmax(0,1fr);gap:var(--ua-l-gap,24px);align-items:var(--ua-l-align,start)}.pdp>*{min-width:0}@container ua-page (min-width:768px){.pdp{grid-template-columns:repeat(12,minmax(0,1fr))}.pdp>*{grid-column:span var(--ua-l-b,6);order:var(--ua-l-order,0)}.pdp>:first-child{grid-column:span var(--ua-l-a,6)}}@container ua-page (max-width:767px){.pdp{grid-template-columns:repeat(4,minmax(0,1fr))}.pdp>*{grid-column:span var(--ua-l-b,4);order:var(--ua-l-order,0)}.pdp>:first-child{grid-column:span var(--ua-l-a,4)}}#pdpGallery{margin:0;background:#F5F7FA;display:var(--ua-l-display,block);aspect-ratio:var(--ua-l-ratio,auto);overflow:hidden}#pdpGallery img{width:100%;height:100%;object-fit:cover;display:block}.pdp-info{display:var(--ua-l-display,block)}#pdpTitle{font-size:var(--ua-l-fs,28px);line-height:var(--ua-l-lh,1.2);margin:0 0 12px;display:var(--ua-l-display,block)}#pdpShortDesc{color:#3E4C59;font-size:var(--ua-l-fs,16px);line-height:var(--ua-l-lh,1.5);display:var(--ua-l-display,block)}.price{font-size:var(--ua-l-fs,24px);line-height:var(--ua-l-lh,1.5);font-weight:700;display:var(--ua-l-display,block)}#pdpAddToCartBtn{display:var(--ua-l-display,inline-block);min-height:48px;padding:0 28px;border:0;background:#1F2933;color:#fff;font:600 var(--ua-l-fs,15px) system-ui,sans-serif;cursor:pointer}.specs{display:var(--ua-l-display,table);margin-top:24px;border-collapse:collapse;width:100%}.specs th,.specs td{text-align:left;padding:8px 0;border-bottom:1px solid #E4E7EB;font-weight:400}.specs th{color:#616E7C;width:40%}footer{padding:24px;color:#616E7C;font-size:14px;border-top:1px solid #E4E7EB;margin-top:48px}";

fn first_photo(item: &Value) -> &str {
    item["photos"]
        .as_array()
        .and_then(|photos| photos.first())
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim_start_matches('/')
}

fn text<'a>(item: &'a Value, key: &str) -> &'a str {
    item.get(key).and_then(Value::as_str).unwrap_or("")
}

fn esc(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_is_local_svg_without_external_urls() {
        let item = json!({"sku": "01", "name": "Acme Electric Kettle 1.7 L", "category": "Kitchen", "bg_hex": "#E8EEF6"});
        let svg = placeholder_svg(&item);
        assert!(svg.starts_with("<svg"));
        assert!(svg.contains("Electric Kettle"));
        assert!(!svg.contains("placeholder"), "{svg}");
        assert!(!svg.contains("https://"), "{svg}");
    }

    #[test]
    fn product_image_file_wins_and_cannot_escape_the_directory() {
        let dir = std::env::temp_dir().join(format!("ua-images-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("07.svg"), "<svg id=\"own\"/>").unwrap();
        std::fs::write(
            dir.parent().unwrap().join("secret.svg"),
            "<svg id=\"secret\"/>",
        )
        .unwrap();
        assert_eq!(
            image_override(Some(&dir), "07").as_deref(),
            Some("<svg id=\"own\"/>")
        );
        assert_eq!(image_override(Some(&dir), "08"), None);
        assert_eq!(image_override(Some(&dir), "../secret"), None);
        assert_eq!(image_override(None, "07"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
