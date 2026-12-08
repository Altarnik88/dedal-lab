//! The Journal on the demo storefront: `/journal`, `/journal/{slug}` render the published article
//! document (v3 on the editorial grid, v2 in one column as before), `/media/{id}` serves the
//! pictures an article references, and the signed `/v1/pages/{id}/preview` renders the draft for
//! the admin's journal editor. Layout comes from the published `journal` layout release: the base
//! CSS here only reads `--ua-l-*` with its own defaults (docs/journal.md).

use super::App;
use axum::body::Bytes;
use axum::extract::{Path, Request, State};
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use serde_json::Value;
use std::sync::OnceLock;

pub(super) async fn index(State(state): State<App>) -> Response {
    let rows = sqlx::query_as::<_, (String, String, Option<String>)>(
        "SELECT slug, title, summary FROM pages WHERE status = 'published' AND published_document IS NOT NULL AND body_format IN ('document_v2', 'document_v3') ORDER BY slug",
    )
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    let mut list = String::new();
    for (slug, title, summary) in rows {
        list.push_str(&format!(
            "<li><a href=\"/journal/{}\">{}</a><span>{}</span></li>",
            esc(&slug),
            esc(&title),
            esc(summary.as_deref().unwrap_or(""))
        ));
    }
    let head = format!("{}{}", font_style(&state), layout_link(&state).await);
    shell(
        "Journal",
        &head,
        &format!("<main class=\"uj-main\" id=\"view-journal\"><div class=\"uj-index\"><h1>Journal</h1><ol>{list}</ol></div></main>"),
    )
}

pub(super) async fn article(State(state): State<App>, Path(slug): Path<String>) -> Response {
    let row = sqlx::query_as::<_, (String, String, Value)>(
        "SELECT id, title, published_document FROM pages WHERE slug = $1 AND status = 'published' AND published_document IS NOT NULL",
    )
    .bind(&slug)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let Some((id, title, document)) = row else {
        return not_found();
    };
    let head = format!("{}{}", font_style(&state), layout_link(&state).await);
    match main_html(&id, &document) {
        Some(main) => shell(&title, &head, &main),
        None => not_found(),
    }
}

/// Signed: the draft document of a page, rendered exactly as the storefront would, for the
/// journal editor's preview frame (the admin injects the draft layout CSS).
pub(super) async fn preview(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let (method, path, headers) = super::parts_of(&request);
    if let Err(response) =
        super::guard(&state, &method, &path, &headers, &Bytes::new(), "page.read").await
    {
        return response;
    }
    let row = sqlx::query_as::<_, (String, Option<Value>)>(
        "SELECT title, body_document FROM pages WHERE id = $1",
    )
    .bind(&id)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let Some((title, Some(document))) = row else {
        return not_found();
    };
    match main_html(&id, &document) {
        Some(main) => shell(&title, &font_style(&state), &main),
        None => not_found(),
    }
}

/// `<main>` of an article: v3 on the grid with its layout scopes, v2 in the legacy column.
pub fn main_html(page_id: &str, document: &Value) -> Option<String> {
    match document.get("schema").and_then(Value::as_str) {
        Some("document/v3") => {
            let checked = adapter_protocol::validate_v3(document).ok()?;
            let preset = document
                .get("preset")
                .and_then(Value::as_str)
                .unwrap_or("blank");
            let rubric = document.get("rubric").and_then(Value::as_str).unwrap_or("");
            Some(format!(
                "<main class=\"uj-main\" id=\"view-article\" data-ua-item=\"{}\" data-ua-template=\"{}\" data-ua-category=\"{}\"><article class=\"uj\" data-preset=\"{}\">{}</article></main>",
                esc(page_id), esc(preset), esc(rubric), esc(preset), checked.html
            ))
        }
        Some("document/v2") | Some("document/v1") => {
            let checked = adapter_protocol::validate_for_write(document, true).ok()?;
            Some(format!(
                "<main class=\"uj-main\" id=\"view-article\" data-ua-item=\"{}\" data-ua-template=\"blank\" data-ua-category=\"\"><div class=\"uj-legacy\">{}</div></main>",
                esc(page_id), public_media(&checked.html)
            ))
        }
        _ => None,
    }
}

/// v1/v2 HTML points pictures at the adapter API (`/v1/media/{id}/derivatives/{preset}`), which needs
/// a staff token; on the public journal they come from `/media/{id}` (the stored full-frame picture).
fn public_media(html: &str) -> String {
    const HEAD: &str = "src=\"/v1/media/";
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find(HEAD) {
        out.push_str(&rest[..at]);
        let tail = &rest[at + HEAD.len()..];
        let id_len = tail
            .find(|ch: char| !(ch.is_ascii_hexdigit() || ch == '-'))
            .unwrap_or(tail.len());
        let after = &tail[id_len..];
        match after
            .strip_prefix("/derivatives/")
            .and_then(|p| p.find('"').map(|end| &p[end..]))
        {
            Some(close) if id_len > 0 => {
                out.push_str("src=\"/media/");
                out.push_str(&tail[..id_len]);
                rest = close;
            }
            _ => {
                out.push_str(HEAD);
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

/// `/media/{id}`: a stored picture that some article references. The full-frame `content`
/// derivative when there is one (publishing requires it), the sanitized original otherwise.
pub(super) async fn media(State(state): State<App>, Path(id): Path<String>) -> Response {
    if id.is_empty() || id.len() > 80 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return not_found();
    }
    let referenced = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM media_refs r JOIN media m ON m.id = r.media_id WHERE r.media_id = $1 AND m.status = 'stored'",
    )
    .bind(&id)
    .fetch_one(&state.pool)
    .await
    .unwrap_or(0);
    if referenced == 0 {
        return not_found();
    }
    let derived = sqlx::query_as::<_, (String, Vec<u8>)>(
        "SELECT mime, bytes FROM media_derivatives WHERE media_id = $1 AND preset = 'content' AND cx = 0 AND cy = 0 AND cw = 1000000 AND ch = 1000000",
    )
    .bind(&id)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let row = match derived {
        Some(row) => Some(row),
        None => {
            sqlx::query_as::<_, (String, Vec<u8>)>("SELECT mime, bytes FROM media WHERE id = $1")
                .bind(&id)
                .fetch_optional(&state.pool)
                .await
                .ok()
                .flatten()
        }
    };
    let Some((mime, bytes)) = row else {
        return not_found();
    };
    if !mime.starts_with("image/") || mime.contains("svg") {
        return not_found();
    }
    (
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "public, max-age=300".to_owned()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        ],
        bytes,
    )
        .into_response()
}

/// The site's published fonts (R4-W7): built-in OFL faces and the `--uj-font` / `--uj-mono` stacks.
fn font_style(state: &App) -> String {
    let css = state
        .design
        .lock()
        .map(|store| store.journal_font_css())
        .unwrap_or_default();
    if css.is_empty() {
        String::new()
    } else {
        format!("<style data-uj-fonts>{css}</style>")
    }
}

/// `GET /fonts/{file}`: a built-in font file of the design system. Fonts are fetched in CORS mode
/// (the editor preview has an opaque origin), so the public OFL files carry `Access-Control-Allow-Origin: *`.
pub(super) async fn font(State(state): State<App>, Path(name): Path<String>) -> Response {
    let bytes = state
        .design
        .lock()
        .ok()
        .and_then(|store| store.builtin_font(&name));
    match bytes {
        Some(bytes) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "font/woff2"),
                (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
                (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            bytes,
        )
            .into_response(),
        None => not_found(),
    }
}

async fn layout_link(state: &App) -> String {
    match super::storefront::current_layout(state, "journal").await {
        Some(sha) => format!(r#"<link rel="stylesheet" href="/layout/{sha}.css" data-ua-layout>"#),
        None => String::new(),
    }
}

fn not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Html("<!doctype html><title>Not found</title><h1>Not found</h1>"),
    )
        .into_response()
}

fn shell(title: &str, head: &str, body: &str) -> Response {
    Html(format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta name="color-scheme" content="light dark"><title>{title}</title><style>{css}</style>{head}</head><body class="uj-body"><header id="siteHeader"><a class="brand" href="/">Acme Store</a><nav><a href="/">Catalog</a><a href="/journal">Journal</a></nav></header>{body}<footer>Acme Store is a synthetic demo site.</footer></body></html>"#,
        title = esc(title),
        css = journal_css(),
    ))
    .into_response()
}

fn esc(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Base CSS of the Journal: the storefront look, the editorial grid with named lines
/// (`full-start c1 … c13 full-end`, phone `c1 … c5`) and defaults per block type. It only reads
/// `--ua-l-*` (never sets them: unlayered rules would beat the layout layers).
pub fn journal_css() -> &'static str {
    static CSS: OnceLock<String> = OnceLock::new();
    CSS.get_or_init(|| {
        let mut needs = String::new();
        for bp in ["d", "p"] {
            for align in ["s", "c", "e"] {
                for step in 0..=9 {
                    needs.push_str(&format!(
                        "[data-n{bp}{align}=\"{step}\"]{{--uj-n{bp}{align}:0.{step}}}"
                    ));
                }
            }
        }
        format!("{BASE}{needs}")
    })
}

const BASE: &str = concat!(
    ":root{--uj-bg:#FFFFFF;--uj-text:#1F2933;--uj-fg:#111417;--uj-text-2:#52606D;--uj-line:#E4E7EB;--uj-plate:#F5F7FA;--uj-paper:#F5F7FA;--uj-accent:#1F2933}",
    "@media (prefers-color-scheme:dark){:root{--uj-bg:#121417;--uj-text:#D9DEE3;--uj-fg:#F5F7FA;--uj-text-2:#9AA5B1;--uj-line:#323F4B;--uj-plate:#1F2933;--uj-paper:#1A1F24;--uj-accent:#D9DEE3}}",
    "*{box-sizing:border-box}body{margin:0;font:16px/1.5 var(--uj-font,system-ui,sans-serif);color:var(--uj-text);background:var(--uj-bg)}a{color:inherit}",
    "#siteHeader{display:flex;justify-content:space-between;align-items:center;padding:16px 24px;border-bottom:1px solid var(--uj-line)}#siteHeader nav a{margin-left:16px;text-decoration:none;color:var(--uj-text-2)}.brand{font-weight:700;text-decoration:none}",
    "footer{padding:24px;color:var(--uj-text-2);font-size:14px;border-top:1px solid var(--uj-line);margin-top:48px}",
    ".uj-main{container:ua-page/inline-size;max-width:1200px;margin:0 auto}",
    ".uj-index{padding:32px 24px}.uj-index ol{list-style:none;padding:0;margin:0}.uj-index li{display:grid;gap:4px;padding:16px 0;border-top:1px solid var(--uj-line)}.uj-index li a{font-weight:800;font-size:20px;text-decoration:none}.uj-index li span{color:var(--uj-text-2)}",
    ".uj-legacy{max-width:720px;margin:0 auto;padding:32px 16px}.uj-legacy img{max-width:100%;height:auto}",
    // grid
    ".uj{--uj-gap:24px;--uj-pad:56px;display:grid;column-gap:var(--uj-gap);row-gap:48px;padding-bottom:72px;align-items:start;",
    "grid-template-columns:[full-start] minmax(0,32px) [c1] minmax(0,1fr) [c2] minmax(0,1fr) [c3] minmax(0,1fr) [c4] minmax(0,1fr) [c5] minmax(0,1fr) [c6] minmax(0,1fr) [c7] minmax(0,1fr) [c8] minmax(0,1fr) [c9] minmax(0,1fr) [c10] minmax(0,1fr) [c11] minmax(0,1fr) [c12] minmax(0,1fr) [c13] minmax(0,32px) [full-end]}",
    "@container ua-page (max-width:767px){.uj{--uj-gap:16px;--uj-pad:16px;row-gap:32px;padding-bottom:40px;grid-template-columns:[full-start] 0 [c1] minmax(0,1fr) [c2] minmax(0,1fr) [c3] minmax(0,1fr) [c4] minmax(0,1fr) [c5] 0 [full-end]}}",
    ".uj>.uj-b{min-width:0;grid-column:var(--ua-l-col-s,var(--uj-s,c3))/var(--ua-l-col-e,var(--uj-e,c11));order:var(--ua-l-order,0)}",
    ".uj:not(:has(>.uj-hero)){padding-top:clamp(24px,4vw,48px)}.uj>.uj-hero{--uj-s:full-start;--uj-e:full-end}.uj>.uj-figure,.uj>.uj-row,.uj>.uj-gallery{--uj-s:c2;--uj-e:c12}.uj>.uj-quote,.uj>.uj-aside{--uj-s:c4;--uj-e:c10}",
    "@container ua-page (max-width:767px){.uj>.uj-b{--uj-s:c1;--uj-e:c5}.uj>.uj-hero{--uj-s:full-start;--uj-e:full-end}}",
    ".uj figure{margin:0}.uj .uj-pic{position:relative;overflow:hidden;background:var(--uj-plate)}.uj .uj-pic img{display:block;width:100%;height:100%;object-fit:cover}",
    ".uj figcaption{margin-top:8px;font:500 12px/18px var(--uj-mono,ui-monospace,Menlo,monospace);color:var(--uj-text-2)}",
    // A figure placed full width on the phone reaches the screen edge; its caption keeps the page padding (R4-m-3).
    "@container ua-page (max-width:767px){@container style(--ua-l-col-s:full-start){.uj figcaption{padding-inline:var(--uj-pad)}}}",
    // hero: text over a picture, scrim = max(chosen, needed)
    ".uj-hero{--uj-ns:var(--uj-nds,0.9);--uj-nc:var(--uj-ndc,0.9);--uj-ne:var(--uj-nde,0.9);--ua-scrim-auto:var(--ua-l-need,var(--uj-ne));position:relative;aspect-ratio:var(--ua-l-ratio,21 / 9);font-size:var(--ua-l-fs,clamp(32px,calc(16px + 3.4cqi),56px));line-height:var(--ua-l-lh,1.04)}",
    "@container ua-page (max-width:767px){.uj-hero{--uj-ns:var(--uj-nps,0.9);--uj-nc:var(--uj-npc,0.9);--uj-ne:var(--uj-npe,0.9);aspect-ratio:var(--ua-l-ratio,4 / 5);font-size:var(--ua-l-fs,clamp(26px,calc(14px + 4cqi),34px))}}",
    ".uj-hero .uj-pic{position:absolute;inset:0}",
    ".uj-hero .uj-scrim{position:absolute;left:0;right:0;top:var(--ua-l-y,54%);height:40%;background:#0B0D10;opacity:max(0.2,var(--ua-l-scrim,var(--ua-scrim-auto)),var(--ua-l-need,var(--uj-ne)))}",
    ".uj-hero .uj-box{position:absolute;left:6%;width:70%;top:var(--ua-l-y,54%);height:40%;display:flex;flex-direction:column;justify-content:center;gap:12px;color:#FFFFFF}",
    "@container ua-page (max-width:767px){.uj-hero .uj-box{left:4%;width:92%}}",
    ".uj-hero :is(h1,h2){margin:0;font-size:1em;font-weight:800;line-height:inherit;letter-spacing:-0.02em;text-wrap:balance;overflow-wrap:normal}",
    ".uj-hero p{margin:0;font-size:17px;line-height:26px;max-width:46ch}.uj-hero .uj-kicker{font:600 12px/1.4 var(--uj-mono,ui-monospace,Menlo,monospace);text-transform:uppercase;letter-spacing:0.08em}",
    "@container ua-page (max-width:767px){.uj-hero p{font-size:15px;line-height:22px}}",
    // heading
    ".uj-heading{font-size:var(--ua-l-fs,clamp(30px,calc(18px + 2.4cqi),44px));line-height:var(--ua-l-lh,1.05)}.uj-heading :is(h1,h2){margin:0;font-size:1em;line-height:inherit;font-weight:800;letter-spacing:-0.02em;color:var(--uj-fg);text-wrap:balance}",
    ".uj-heading .uj-dek{margin:12px 0 0;font-size:19px;line-height:29px;color:var(--uj-text-2);max-width:52ch}@container ua-page (max-width:767px){.uj-heading{font-size:var(--ua-l-fs,28px)}.uj-heading .uj-dek{font-size:17px;line-height:26px}}",
    // run: columns, drop cap, wrapped figures
    ".uj-run{font-size:var(--ua-l-fs,17px);line-height:var(--ua-l-lh,1.65)}.uj-run .uj-flow{columns:var(--ua-l-cols,1);column-gap:40px}.uj-run .uj-flow p{margin:0}.uj-run .uj-flow p+p{margin-top:14px}",
    // Drop cap as a floated first letter. Chrome loses initial-letter on ::first-letter on any relayout
    // of a float in the same flow (a picture loading, a resize, a phone rotation): the cap fell back
    // to a plain letter. The float keeps it; sizes are literal per line count from a style query on
    // --uj-cap, which the size query switches to the phone value.
    ".uj-run .uj-flow{--uj-cap:var(--ua-l-cap,normal)}",
    ".uj-run .uj-flow>p:first-of-type::first-letter{font-weight:var(--ua-l-cap-w,inherit);color:var(--uj-fg)}",
    "@container style(--uj-cap: 2){.uj-run .uj-flow>p:first-of-type::first-letter{float:left;font-size:3.4em;line-height:0.8;margin:0.12em var(--ua-l-cap-gap,10px) 0 0}}",
    "@container style(--uj-cap: 3){.uj-run .uj-flow>p:first-of-type::first-letter{float:left;font-size:5.1em;line-height:0.8;margin:0.1em var(--ua-l-cap-gap,12px) 0 0}}",
    "@container ua-page (max-width:767px){.uj-run .uj-flow{columns:1;--uj-cap:var(--ua-l-cap-p,normal)}}",
    ".uj-wrapfig{float:var(--ua-l-float,none);width:var(--ua-l-fw,100%);margin:4px 0 14px;break-inside:avoid}",
    ".uj-wrapfig .uj-pic{aspect-ratio:var(--ua-l-ratio,4 / 5)}.uj-flow::after{content:\"\";display:block;clear:both}",
    "@container ua-page (min-width:768px){.uj-wrapfig{margin-inline:28px 0}}",
    "@container ua-page (max-width:767px){.uj-wrapfig{float:none;width:100%}}",
    // figure, gallery
    ".uj-figure .uj-pic{aspect-ratio:var(--ua-l-ratio,16 / 9)}",
    ".uj-gallery .uj-strip{display:grid;grid-template-columns:2fr 1fr 1fr;gap:12px;aspect-ratio:16 / 6}.uj-gallery .uj-strip .uj-pic{height:100%}",
    ".uj-gallery[data-arrangement=\"grid\"] .uj-strip{grid-template-columns:repeat(3,minmax(0,1fr));aspect-ratio:auto}.uj-gallery[data-arrangement=\"grid\"] .uj-pic{aspect-ratio:1 / 1}",
    ".uj-gallery[data-arrangement=\"mosaic\"] .uj-strip{grid-template-columns:2fr 1fr;grid-auto-rows:1fr;aspect-ratio:16 / 9}.uj-gallery[data-arrangement=\"mosaic\"] .uj-pic:first-child{grid-row:span 2}",
    "@container ua-page (max-width:767px){.uj-gallery .uj-strip,.uj-gallery[data-arrangement] .uj-strip{grid-template-columns:1fr 1fr;aspect-ratio:auto}.uj-gallery .uj-strip .uj-pic{aspect-ratio:3 / 4;height:auto;grid-row:auto}.uj-gallery .uj-strip .uj-pic:first-child{grid-column:1 / -1;aspect-ratio:4 / 3}}",
    // pull quote
    ".uj-quote{font-size:var(--ua-l-fs,clamp(24px,calc(16px + 1.6cqi),32px));line-height:var(--ua-l-lh,1.15)}.uj-quote blockquote{margin:0;padding-top:18px;border-top:2px solid var(--uj-accent)}",
    ".uj-quote blockquote p{margin:0;font-size:1em;line-height:inherit;font-weight:800;letter-spacing:-0.015em;color:var(--uj-fg);text-wrap:balance}.uj-quote cite{display:block;margin-top:14px;font:500 13px/1.4 var(--uj-mono,ui-monospace,Menlo,monospace);font-style:normal;color:var(--uj-text-2)}",
    // row: split on its own grid, sticky child
    ".uj-row{display:grid;grid-template-columns:repeat(12,minmax(0,1fr));column-gap:var(--ua-l-gap,24px);row-gap:24px;align-items:start}",
    ".uj-row>*{min-width:0;grid-column:span var(--ua-l-b,6);order:var(--ua-l-order,0)}.uj-row>:first-child{grid-column:span var(--ua-l-a,6)}",
    ".uj-row>[data-ua-node]{position:var(--ua-l-pos,static);top:16px}",
    "@container ua-page (max-width:767px){.uj-row{grid-template-columns:repeat(4,minmax(0,1fr))}.uj-row>*{grid-column:span var(--ua-l-b,4)}.uj-row>:first-child{grid-column:span var(--ua-l-a,4)}.uj-row>[data-ua-node]{position:static}}",
    ".uj-row .uj-figure .uj-pic{aspect-ratio:var(--ua-l-ratio,4 / 5)}",
    ".uj-steps section{min-height:380px;padding:22px 0;border-top:1px solid var(--uj-line);font-size:17px;line-height:1.65}.uj-steps h3{font:800 22px/1.2 var(--uj-font,system-ui,sans-serif);color:var(--uj-fg);margin:0 0 10px}.uj-steps p{margin:0}",
    "@container ua-page (max-width:767px){.uj-steps section{min-height:0}}",
    ".uj-aside aside{background:var(--uj-paper);padding:20px}.uj-aside h3{font:800 15px/1.3 var(--uj-font,system-ui,sans-serif);color:var(--uj-fg);margin:0 0 12px}.uj-aside ol{list-style:none;margin:0;padding:0}",
    ".uj-aside li{display:grid;gap:2px;padding:12px 0;border-top:1px solid var(--uj-line);font-size:14px;line-height:20px}.uj-aside time{font:600 12px/1.4 var(--uj-mono,ui-monospace,Menlo,monospace);color:var(--uj-fg)}.uj-aside b{font-weight:800;color:var(--uj-fg)}",
    ".uj-v2 img{max-width:100%;height:auto}",
);

#[cfg(test)]
mod tests {
    use super::public_media;

    #[test]
    fn legacy_pictures_use_the_public_media_route() {
        let html = "<figure><img src=\"/v1/media/0fb0-11aa/derivatives/content\" alt=\"x\"></figure><img src=\"/v1/media/ab/derivatives/full\">";
        assert_eq!(
            public_media(html),
            "<figure><img src=\"/media/0fb0-11aa\" alt=\"x\"></figure><img src=\"/media/ab\">"
        );
        assert_eq!(
            public_media("<p>/v1/media/ text</p>"),
            "<p>/v1/media/ text</p>"
        );
    }
}
