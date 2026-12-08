//! The public storefront of the connected site.
//!
//! `UA_SITE_ORIGIN` names it (for example `https://shop.example.com`). In a
//! debug build without that variable the fixture adapter socket is used, so the
//! local demo works out of the box. In release the adapter URL is the fallback.
//! The admin reads three public things from it: `/api/catalog/products`,
//! `/api/public/overrides.json` and static assets (photos, CSS, fonts) for the
//! catalog and the visual editor preview. See `docs/adapters.md`.

use crate::{load_session, problem, AppState};
use adapter_protocol::Problem;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};

pub fn site_origin() -> Option<String> {
    let explicit = std::env::var("UA_SITE_ORIGIN").ok();
    #[cfg(debug_assertions)]
    let explicit = explicit.or_else(|| {
        std::env::var("UA_FIXTURE_SOCKET")
            .ok()
            .filter(|socket| !socket.trim().is_empty())
            .map(|socket| format!("http://{}", socket.trim()))
    });
    let origin = explicit
        .or_else(|| std::env::var("UA_ADAPTER_URL").ok())?
        .trim()
        .trim_end_matches('/')
        .to_owned();
    let scheme_ok = origin.starts_with("https://") || origin.starts_with("http://");
    (scheme_ok && origin.len() > "https://".len()).then_some(origin)
}

/// True for loopback, private, link-local and `localhost` hosts: a browser on
/// another machine cannot load assets from them directly.
pub fn origin_is_private(origin: &str) -> bool {
    let rest = origin
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(origin);
    let authority = rest.split('/').next().unwrap_or("");
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        stripped.split(']').next().unwrap_or("")
    } else {
        authority
            .rsplit_once(':')
            .map(|(host, _)| host)
            .unwrap_or(authority)
    };
    if host.eq_ignore_ascii_case("localhost") || host.ends_with(".localhost") {
        return true;
    }
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => {
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified()
        }
        Ok(std::net::IpAddr::V6(ip)) => {
            ip.is_loopback() || ip.is_unspecified() || (ip.segments()[0] & 0xfe00) == 0xfc00
        }
        Err(_) => false,
    }
}

async fn fetch(url: String) -> Option<Vec<u8>> {
    fetch_limited(url, 20, 10_485_760).await
}

async fn fetch_limited(url: String, seconds: u32, max_bytes: u64) -> Option<Vec<u8>> {
    let output = tokio::process::Command::new("curl")
        .args([
            "-fsS",
            "--proto",
            "=http,https",
            "--max-time",
            &seconds.to_string(),
            "--max-filesize",
            &max_bytes.to_string(),
            &url,
        ])
        .output()
        .await
        .ok()?;
    output.status.success().then_some(output.stdout)
}

fn unavailable(detail: &str) -> Response {
    problem(Problem::new(
        502,
        "site_unavailable",
        "Site unavailable",
        detail,
    ))
}

fn unauthenticated() -> Response {
    problem(Problem::new(
        401,
        "unauthenticated",
        "Unauthenticated",
        "no staff session",
    ))
}

async fn public_json(state: &AppState, headers: &HeaderMap, path: &str) -> Response {
    if load_session(state, headers).await.is_none() {
        return unauthenticated();
    }
    let Some(origin) = site_origin() else {
        return problem(Problem::new(
            503,
            "site_not_configured",
            "Site not configured",
            "UA_SITE_ORIGIN is not set",
        ));
    };
    let Some(body) = fetch(format!("{origin}{path}")).await else {
        return unavailable("the site catalog did not answer");
    };
    if serde_json::from_slice::<serde_json::Value>(&body).is_err() {
        return unavailable("the site catalog is not JSON");
    }
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        body,
    )
        .into_response()
}

/// How long the site's own store identity is reused before it is fetched again.
const STORE_TTL: std::time::Duration = std::time::Duration::from_secs(300);
/// A failed fetch is remembered for a short time so that a down site is not hammered.
const STORE_RETRY: std::time::Duration = std::time::Duration::from_secs(30);

type StoreCache = tokio::sync::Mutex<Option<(std::time::Instant, Option<serde_json::Value>)>>;

/// The site's `/api/public/store.json`, at most one fetch per TTL for the whole process.
/// The lock is held while fetching, so concurrent requests wait for that one fetch and then
/// read the cached value: an unauthenticated client cannot make the server start processes.
async fn site_store() -> Option<serde_json::Value> {
    static CACHE: std::sync::OnceLock<StoreCache> = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(|| tokio::sync::Mutex::new(None));
    let mut guard = cache.lock().await;
    if let Some((at, value)) = guard.as_ref() {
        let ttl = if value.is_some() {
            STORE_TTL
        } else {
            STORE_RETRY
        };
        if at.elapsed() < ttl {
            return value.clone();
        }
    }
    let value = match site_origin() {
        Some(origin) => fetch_limited(format!("{origin}/api/public/store.json"), 5, 65_536)
            .await
            .and_then(|body| serde_json::from_slice::<serde_json::Value>(&body).ok()),
        None => None,
    };
    *guard = Some((std::time::Instant::now(), value.clone()));
    value
}

/// Store identity for the shell header, money formatting and the admin accent colour.
/// `UA_STORE_NAME` and `UA_CURRENCY` win and need no call to the site; otherwise the site's
/// `/api/public/store.json` (cached, see `site_store`). `UA_ACCENT` or the site's `accent`
/// (`#RRGGBB`) is passed through when valid and left out otherwise. Public on purpose: it is the
/// storefront's own name, currency and brand colour, shown on the sign-in page, and nothing else.
pub async fn store() -> Response {
    let env_set = |name: &str| {
        std::env::var(name)
            .ok()
            .is_some_and(|value| !value.trim().is_empty())
    };
    let from_site = if env_set("UA_STORE_NAME") && env_set("UA_CURRENCY") {
        None
    } else {
        site_store().await
    };
    let pick = |env: &str, key: &str, default: &str| -> String {
        std::env::var(env)
            .ok()
            .filter(|value| !value.trim().is_empty())
            .or_else(|| {
                from_site
                    .as_ref()
                    .and_then(|value| value.get(key))
                    .and_then(|value| value.as_str())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| default.to_owned())
    };
    let name = pick("UA_STORE_NAME", "name", "Site");
    let currency = pick("UA_CURRENCY", "currency", "USD").to_ascii_uppercase();
    let valid = currency.len() == 3 && currency.chars().all(|ch| ch.is_ascii_uppercase());
    let currency = if valid { currency } else { "USD".to_owned() };
    let name: String = name
        .chars()
        .filter(|ch| !ch.is_control())
        .take(80)
        .collect();
    let mut body = serde_json::json!({"name": name, "currency": currency});
    if let Some(accent) = valid_accent(&pick("UA_ACCENT", "accent", "")) {
        body["accent"] = serde_json::Value::String(accent);
    }
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        body.to_string(),
    )
        .into_response()
}

/// `#RRGGBB` (surrounding spaces ignored) as upper case; anything else is `None`, so the shell
/// keeps its default accent.
pub(crate) fn valid_accent(raw: &str) -> Option<String> {
    let value = raw.trim();
    let hex = value.strip_prefix('#')?;
    (hex.len() == 6 && hex.chars().all(|ch| ch.is_ascii_hexdigit()))
        .then(|| value.to_ascii_uppercase())
}

#[cfg(test)]
mod accent_tests {
    use super::valid_accent;

    #[test]
    fn a_hex_accent_is_normalised_to_upper_case() {
        assert_eq!(valid_accent("#c89b3c").as_deref(), Some("#C89B3C"));
        assert_eq!(valid_accent("  #2A9D8F ").as_deref(), Some("#2A9D8F"));
    }

    #[test]
    fn anything_but_six_hex_digits_is_rejected() {
        for raw in [
            "",
            "red",
            "C89B3C",
            "#C89B3",
            "#C89B3C0",
            "#GGGGGG",
            "#abc",
            "url(x)",
            "#C89B3C;color:red",
            "#\u{e9}9B3C",
        ] {
            assert_eq!(valid_accent(raw), None, "{raw:?}");
        }
    }
}

pub async fn catalog_products(State(state): State<AppState>, headers: HeaderMap) -> Response {
    public_json(&state, &headers, "/api/catalog/products").await
}

pub async fn catalog_overrides(State(state): State<AppState>, headers: HeaderMap) -> Response {
    public_json(&state, &headers, "/api/public/overrides.json").await
}

/// Content type for a proxied asset, or `None` when the extension is not a
/// static asset type. Scripts and HTML are never proxied.
pub fn asset_type(path: &str) -> Option<&'static str> {
    let ext = path.rsplit('.').next()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "css" => "text/css; charset=utf-8",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        _ => return None,
    })
}

/// `media/{id}` of the storefront journal (site-rust `journal::media`): ids are uuid-like.
fn journal_media_path(path: &str) -> bool {
    path.strip_prefix("media/").is_some_and(|id| {
        (8..=64).contains(&id.len()) && id.chars().all(|ch| ch.is_ascii_hexdigit() || ch == '-')
    })
}

/// PNG, JPEG, WebP or AVIF by magic bytes; anything else (SVG, HTML) is refused.
fn sniff_raster(body: &[u8]) -> Option<&'static str> {
    if body.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if body.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if body.len() > 12 && &body[..4] == b"RIFF" && &body[8..12] == b"WEBP" {
        Some("image/webp")
    } else if body.len() > 12
        && &body[4..8] == b"ftyp"
        && (&body[8..12] == b"avif" || &body[8..12] == b"avis")
    {
        Some("image/avif")
    } else {
        None
    }
}

fn safe_asset_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 512
        && !path.starts_with('/')
        && !path.contains("..")
        && !path.contains("//")
        && path
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "-_./~%".contains(ch))
}

/// `GET /api/site/assets/{path}`: same-origin proxy for storefront assets of a
/// site the browser cannot reach directly (the local demo).
///
/// The editor preview runs in a sandboxed frame with an opaque origin, which sends no cookie,
/// so the frame presents a short-lived preview token (`?pt=`) bound to the staff session
/// that opened the preview. A signed-in staff request (cookie) is also accepted. Anonymous
/// calls receive 401. What it serves is what the storefront publishes anyway (images, CSS,
/// fonts by extension, one configured origin, no scripts or HTML), at most 8 fetches at a time.
pub async fn asset(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(path): Path<String>,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> Response {
    let preview_ok = match query.get("pt") {
        Some(token) => crate::preview_token::accepts(&state.pool, token).await,
        None => false,
    };
    if !preview_ok && load_session(&state, &headers).await.is_none() {
        return problem(Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "no staff session",
        ));
    }
    let clean = path.split('?').next().unwrap_or("");
    let journal_media = journal_media_path(clean);
    let named = asset_type(clean);
    if !safe_asset_path(clean) || (named.is_none() && !journal_media) {
        return StatusCode::NOT_FOUND.into_response();
    }
    static SLOTS: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    let slots = SLOTS.get_or_init(|| tokio::sync::Semaphore::new(8));
    // A page asks for its font faces all at once; a refused face is a missing font, not a retry,
    // so fonts wait a moment for a slot while other assets are refused at once.
    let _permit = if named.is_some_and(|kind| kind.starts_with("font/")) {
        match tokio::time::timeout(std::time::Duration::from_secs(10), slots.acquire()).await {
            Ok(Ok(permit)) => permit,
            _ => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
        }
    } else {
        match slots.try_acquire() {
            Ok(permit) => permit,
            Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
        }
    };
    let Some(origin) = site_origin() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(body) = fetch(format!("{origin}/{clean}")).await else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    // Journal pictures are `/media/{id}` without an extension: the type comes from the bytes, rasters only.
    let Some(kind) = named.or_else(|| sniff_raster(&body)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut response = (StatusCode::OK, body).into_response();
    let out = response.headers_mut();
    out.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    out.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    out.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; style-src 'unsafe-inline'; img-src data:; sandbox",
        ),
    );
    out.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=300"),
    );
    // The preview frame has an opaque origin and fonts load in CORS mode: without this header the
    // site's own fonts (public OFL files, the URL carries the preview token) never reach the preview.
    if kind.starts_with("font/") {
        out.insert(
            header::ACCESS_CONTROL_ALLOW_ORIGIN,
            HeaderValue::from_static("*"),
        );
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_media_is_proxied_as_raster_only() {
        assert!(journal_media_path(
            "media/0fb0ffd7-5611-4665-b0db-639827db9ee1"
        ));
        assert!(!journal_media_path("media/../secrets"));
        assert!(!journal_media_path("media/x.svg"));
        assert_eq!(sniff_raster(b"\x89PNG\r\n\x1a\nrest"), Some("image/png"));
        assert_eq!(sniff_raster(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(sniff_raster(b"<svg xmlns=..."), None);
    }

    #[test]
    fn private_origins_and_asset_rules() {
        assert!(origin_is_private("http://127.0.0.1:4100"));
        assert!(origin_is_private("http://localhost:8080"));
        assert!(origin_is_private("http://10.1.2.3"));
        assert!(origin_is_private("http://[::1]:9000"));
        assert!(!origin_is_private("https://shop.example.com"));
        assert!(!origin_is_private("https://203.0.113.10:8443"));
        assert!(safe_asset_path("assets/catalog/01.svg"));
        assert!(!safe_asset_path("../etc/passwd"));
        assert!(!safe_asset_path("/etc/passwd"));
        assert!(!safe_asset_path("a//b.png"));
        assert_eq!(asset_type("assets/catalog/01.svg"), Some("image/svg+xml"));
        assert_eq!(asset_type("app.js"), None);
        assert_eq!(asset_type("index.html"), None);
    }
}
