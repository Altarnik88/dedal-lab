//! Uploaded fonts, animations and backgrounds for the visual editor.
//! Files are checked before they are stored. CSS is not accepted as a source
//! of truth: an animation is a sanitized keyframe list.

use crate::fonts::{font_bin, package_font, subset_latin_cyrillic, FontFail};
use crate::{
    deny, load_session, now_millis, now_secs, problem, record, require_origin, AppState, Staff,
};
use admin_media_sanitizer::{transcode_width, ImageKind, SanitizeError};
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

const MAX_ANIMATION: usize = 8 * 1024;
const ALLOWED_PROPS: &[&str] = &[
    "transform",
    "opacity",
    "clip-path",
    "color",
    "background-color",
    "filter",
];

#[derive(Deserialize)]
pub struct FileQuery {
    kind: String,
    name: Option<String>,
    license: Option<String>,
}

#[derive(Deserialize)]
pub struct MotionBody {
    name: Option<String>,
    license: Option<String>,
    css: Option<String>,
    stops: Option<Vec<MotionStop>>,
}

#[derive(Deserialize)]
pub struct MotionStop {
    at: f64,
    opacity: f64,
    x: Option<f64>,
    y: Option<f64>,
}

#[derive(Deserialize)]
pub struct PaletteBody {
    name: String,
    value: String,
}

pub fn sanitize_keyframes(input: &str) -> Result<String, &'static str> {
    let raw = input.trim();
    if raw.is_empty() || raw.len() > MAX_ANIMATION {
        return Err("the animation is empty or longer than 8 KB");
    }
    let lower = raw.to_ascii_lowercase();
    if lower.contains("url(")
        || lower.contains("expression(")
        || lower.contains("javascript")
        || lower.contains("@import")
        || lower.contains("</")
        || lower.contains("behavior")
        || lower.contains("-moz-binding")
    {
        return Err("the animation has a forbidden construct");
    }
    let start = lower
        .find("@keyframes")
        .ok_or("an @keyframes block is required")?;
    let after = raw[start + "@keyframes".len()..].trim_start();
    let brace = after.find('{').ok_or("@keyframes has no body")?;
    let body = matching_brace(&after[brace..]).ok_or("the keyframes are not closed")?;
    let mut rules = Vec::new();
    for chunk in body.split('}') {
        let chunk = chunk.trim().trim_matches('{').trim();
        if chunk.is_empty() {
            continue;
        }
        let (offset, decls) = chunk.split_once('{').unwrap_or((chunk, ""));
        let offset = offset.trim();
        if !valid_offset(offset) {
            return Err("a keyframe must be from, to or a percentage");
        }
        let mut clean = Vec::new();
        for decl in decls.split(';') {
            let decl = decl.trim();
            if decl.is_empty() {
                continue;
            }
            let (prop, value) = decl.split_once(':').ok_or("property without a value")?;
            let prop = prop.trim().to_ascii_lowercase();
            if !ALLOWED_PROPS.contains(&prop.as_str()) {
                return Err("the animation property is not on the allow list");
            }
            let value = value.trim();
            if value.is_empty()
                || value
                    .chars()
                    .any(|ch| matches!(ch, '{' | '}' | ';' | '<' | '>' | '\\'))
            {
                return Err("the animation value was not accepted");
            }
            clean.push(format!("{prop}: {value}"));
        }
        if clean.is_empty() {
            return Err("the keyframe has no properties");
        }
        rules.push(format!("{offset} {{ {} }}", clean.join("; ")));
    }
    if rules.is_empty() {
        return Err("no keyframes");
    }
    Ok(rules.join(" "))
}

pub fn keyframes_from_stops(stops: &[MotionStop]) -> Result<String, &'static str> {
    if stops.len() < 2 || stops.len() > 8 {
        return Err("2 to 8 keyframes are required");
    }
    let mut parts = Vec::new();
    for stop in stops {
        if !(0.0..=100.0).contains(&stop.at) || !(0.0..=1.0).contains(&stop.opacity) {
            return Err("keyframe outside the scale");
        }
        let x = stop.x.unwrap_or(0.0);
        let y = stop.y.unwrap_or(0.0);
        if !(-80.0..=80.0).contains(&x) || !(-80.0..=80.0).contains(&y) {
            return Err("the keyframe offset is too large");
        }
        parts.push(format!(
            "{at}% {{ opacity: {opacity:.2}; transform: translate({x:.0}px, {y:.0}px) }}",
            at = stop.at.round() as u32,
            opacity = stop.opacity,
        ));
    }
    Ok(parts.join(" "))
}

#[cfg(test)]
pub fn sanitize_svg(input: &str) -> Result<String, &'static str> {
    let raw = input.trim();
    if raw.len() < 20 || raw.len() > 200_000 || !raw.to_ascii_lowercase().contains("<svg") {
        return Err("this is not an svg");
    }
    let lower = raw.to_ascii_lowercase();
    for banned in [
        "<script",
        "</script",
        "foreignobject",
        "<iframe",
        "<embed",
        "<object",
        "javascript:",
        "expression(",
        "@import",
        "data:text",
        "href=\"http",
        "href='http",
        "xlink:href=\"http",
        "src=\"http",
    ] {
        if lower.contains(banned) {
            return Err("the svg has a script or an external link");
        }
    }
    if lower.contains(" on") && lower.contains('=') {
        return Err("the svg has an event handler");
    }
    Ok(raw.to_owned())
}

pub async fn list_resources(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let staff = match ready(&state, &headers, false).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    let _ = staff;
    match load_list(&state).await {
        Ok(items) => Json(json!({"resources": items})).into_response(),
        Err(response) => response,
    }
}

pub async fn upload_file(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<FileQuery>,
    body: Bytes,
) -> Response {
    let staff = match ready(&state, &headers, true).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    if let Some(response) = replay(&state, &headers).await {
        return response;
    }
    let name = clean_name(query.name.as_deref().unwrap_or("File"));
    let license = clean_note(query.license.as_deref().unwrap_or(""));
    let result = match query.kind.as_str() {
        "font" => store_font(&state, &staff, &name, &license, &body).await,
        "background" => store_background(&state, &staff, &name, &license, &body).await,
        _ => Err(bad("kind must be font or background")),
    };
    finish(&state, &staff, &headers, result).await
}

pub async fn upload_motion(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<MotionBody>,
) -> Response {
    let staff = match ready(&state, &headers, true).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    if let Some(response) = replay(&state, &headers).await {
        return response;
    }
    let name = clean_name(body.name.as_deref().unwrap_or("Custom animation"));
    let license = clean_note(body.license.as_deref().unwrap_or(""));
    let css = if let Some(stops) = &body.stops {
        match keyframes_from_stops(stops) {
            Ok(css) => css,
            Err(detail) => return finish(&state, &staff, &headers, Err(bad(detail))).await,
        }
    } else {
        match sanitize_keyframes(body.css.as_deref().unwrap_or("")) {
            Ok(css) => css,
            Err(detail) => return finish(&state, &staff, &headers, Err(bad(detail))).await,
        }
    };
    let meta =
        json!({"source": if body.stops.is_some() { "builder" } else { "keyframes" }, "css": css});
    let result = insert_resource(
        &state,
        &staff,
        "animation",
        &name,
        &license,
        "ready",
        css.len(),
        &meta,
        &[],
    )
    .await;
    finish(&state, &staff, &headers, result).await
}

pub async fn resource_file(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> Response {
    if !safe_id(&id) {
        return bad("no such resource");
    }
    // The sandboxed editor preview has no cookie; it presents a short-lived preview token instead.
    let preview_ok = match query.get("pt") {
        Some(token) => crate::preview_token::accepts(&state.pool, token).await,
        None => false,
    };
    if !preview_ok && ready(&state, &headers, false).await.is_err() {
        return problem(adapter_protocol::Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "no staff session",
        ));
    }
    let role = query.get("role").map(String::as_str).unwrap_or("");
    let row = sqlx::query_as::<_, (String, Vec<u8>)>(
        "SELECT mime, body FROM ed_resource_files WHERE resource_id = $1 AND ($2 = '' OR role = $2) ORDER BY bytes DESC LIMIT 1",
    )
    .bind(&id)
    .bind(role)
    .fetch_optional(&state.pool)
    .await;
    let Ok(Some((mime, bytes))) = row else {
        return bad("no such file");
    };
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "private, max-age=60".into()),
            (
                header::HeaderName::from_static("x-content-type-options"),
                "nosniff".into(),
            ),
        ],
        bytes,
    )
        .into_response()
}

pub async fn delete_resource(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let staff = match ready(&state, &headers, true).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    if !safe_id(&id) {
        return bad("no such resource");
    }
    let uses = sqlx::query_as::<_, (String, String, String)>(
        "SELECT element, scope, scope_key FROM ed_resource_uses WHERE resource_id = $1",
    )
    .bind(&id)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    if !uses.is_empty() {
        let places = uses
            .iter()
            .map(|(element, scope, key)| format!("{element} {scope} {key}"))
            .collect::<Vec<_>>()
            .join(", ");
        let detail = format!("resource in use: {places}");
        let _ = record(
            &state,
            &staff.actor,
            "design.write",
            &format!("resource:{id}"),
            None,
            "in_use",
        )
        .await;
        return problem(adapter_protocol::Problem::new(
            409, "in_use", "In use", &detail,
        ));
    }
    let deleted = sqlx::query("DELETE FROM ed_resources WHERE id = $1")
        .bind(&id)
        .execute(&state.pool)
        .await;
    if deleted
        .map(|done| done.rows_affected() == 0)
        .unwrap_or(true)
    {
        return bad("no such resource");
    }
    let _ = sqlx::query("DELETE FROM ed_resource_files WHERE resource_id = $1")
        .bind(&id)
        .execute(&state.pool)
        .await;
    if record(
        &state,
        &staff.actor,
        "design.write",
        &format!("resource:{id}"),
        None,
        "deleted",
    )
    .await
    .is_err()
    {
        return audit_down();
    }
    StatusCode::NO_CONTENT.into_response()
}

pub async fn save_palette(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<PaletteBody>,
) -> Response {
    let staff = match ready(&state, &headers, true).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    let name = clean_name(&body.name);
    let value = body.value.trim();
    if value.len() != 7
        || !value.starts_with('#')
        || !value.chars().skip(1).all(|ch| ch.is_ascii_hexdigit())
    {
        return bad("colour must be #RRGGBB");
    }
    let id = Uuid::new_v4().to_string();
    let saved = sqlx::query(
        "INSERT INTO ed_palette (id, name, value, created_by, created_at) VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(&id)
    .bind(&name)
    .bind(value)
    .bind(&staff.actor)
    .bind(now_millis())
    .execute(&state.pool)
    .await;
    if saved.is_err() {
        return store_problem();
    }
    if record(
        &state,
        &staff.actor,
        "design.write",
        &format!("palette:{id}"),
        None,
        "saved",
    )
    .await
    .is_err()
    {
        return audit_down();
    }
    Json(json!({"id": id, "name": name, "value": value})).into_response()
}

pub async fn palette(state: &AppState) -> Result<Vec<Value>, Response> {
    let rows = sqlx::query_as::<_, (String, String, String)>(
        "SELECT id, name, value FROM ed_palette ORDER BY created_at",
    )
    .fetch_all(&state.pool)
    .await
    .map_err(|_| store_problem())?;
    Ok(rows
        .into_iter()
        .map(|(id, name, value)| json!({"id": id, "name": name, "value": value}))
        .collect())
}

pub async fn resource_status(
    state: &AppState,
    id: &str,
) -> Result<(String, i64, String, Vec<String>), Response> {
    let row = sqlx::query_as::<_, (String, i32, String, String)>(
        "SELECT status, bytes, kind, meta FROM ed_resources WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await
    .map_err(|_| store_problem())?;
    let Some((status, bytes, kind, meta)) = row else {
        return Err(bad("no such resource"));
    };
    Ok((status, i64::from(bytes), kind, variant_roles(&meta)))
}

fn variant_roles(meta: &str) -> Vec<String> {
    let Ok(parsed) = serde_json::from_str::<Value>(meta) else {
        return Vec::new();
    };
    parsed
        .get("variants")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .filter(|role| {
                    matches!(
                        *role,
                        "webp-1440"
                            | "webp-390"
                            | "png-1440"
                            | "png-390"
                            | "avif-1440"
                            | "avif-390"
                    )
                })
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

async fn store_font(
    state: &AppState,
    staff: &Staff,
    name: &str,
    license: &str,
    bytes: &[u8],
) -> Result<Value, Response> {
    let packaged = match package_font(&font_bin(), bytes).await {
        Ok(packaged) => packaged,
        Err(fail) => return Err(font_fail(fail)),
    };
    let subset = match subset_latin_cyrillic(bytes).await {
        Ok(subset) => subset,
        Err(_) => {
            return Err(problem(adapter_protocol::Problem::new(
                503,
                "subset_unavailable",
                "Subset unavailable",
                "could not build the Latin and Cyrillic subset",
            )))
        }
    };
    let final_font = match package_font(&font_bin(), &subset).await {
        Ok(font) => font,
        Err(fail) => return Err(font_fail(fail)),
    };
    let has_cyrillic = final_font
        .meta
        .get("has_cyrillic")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let status = if has_cyrillic { "ready" } else { "blocked" };
    let mut meta = final_font.meta.clone();
    if let Some(map) = meta.as_object_mut() {
        map.insert("subset".into(), json!("latin+cyrillic"));
        map.insert("bytes".into(), json!(final_font.woff2.len()));
        if let Some(source) = packaged.meta.get("has_ruble") {
            map.insert("has_ruble".into(), source.clone());
        }
        if let Some(axes) = packaged.meta.get("axes") {
            map.insert("axes".into(), axes.clone());
        }
        if let Some(weights) = packaged.meta.get("weights") {
            map.insert("weights".into(), weights.clone());
        }
    }
    let file = StoredFile {
        role: "woff2",
        mime: "font/woff2",
        width: None,
        height: None,
        body: final_font.woff2,
    };
    insert_resource(
        state,
        staff,
        "font",
        name,
        license,
        status,
        file.body.len(),
        &meta,
        &[file],
    )
    .await
}

async fn store_background(
    state: &AppState,
    staff: &Staff,
    name: &str,
    license: &str,
    bytes: &[u8],
) -> Result<Value, Response> {
    if looks_like_svg(bytes) {
        return Err(svg_rejected());
    }
    let wide = transcode_width(bytes, 1440, ImageKind::Webp).map_err(image_problem)?;
    let narrow = transcode_width(bytes, 390, ImageKind::Webp).map_err(image_problem)?;
    let wide_png = transcode_width(bytes, 1440, ImageKind::Png).map_err(image_problem)?;
    let narrow_png = transcode_width(bytes, 390, ImageKind::Png).map_err(image_problem)?;
    let width = wide.width;
    let height = wide.height;
    let files = [
        StoredFile {
            role: "webp-1440",
            mime: "image/webp",
            width: Some(width),
            height: Some(height),
            body: wide.bytes,
        },
        StoredFile {
            role: "webp-390",
            mime: "image/webp",
            width: Some(narrow.width),
            height: Some(narrow.height),
            body: narrow.bytes,
        },
        StoredFile {
            role: "png-1440",
            mime: "image/png",
            width: Some(wide_png.width),
            height: Some(wide_png.height),
            body: wide_png.bytes,
        },
        StoredFile {
            role: "png-390",
            mime: "image/png",
            width: Some(narrow_png.width),
            height: Some(narrow_png.height),
            body: narrow_png.bytes,
        },
    ];
    let meta = json!({
        "width": width,
        "height": height,
        "variants": ["webp-1440", "webp-390", "png-1440", "png-390"],
    });
    let total = files.iter().map(|file| file.body.len()).sum();
    insert_resource(
        state,
        staff,
        "background",
        name,
        license,
        "ready",
        total,
        &meta,
        &files,
    )
    .await
}

struct StoredFile {
    role: &'static str,
    mime: &'static str,
    width: Option<u32>,
    height: Option<u32>,
    body: Vec<u8>,
}

async fn insert_resource(
    state: &AppState,
    staff: &Staff,
    kind: &str,
    name: &str,
    license: &str,
    status: &str,
    bytes: usize,
    meta: &Value,
    files: &[StoredFile],
) -> Result<Value, Response> {
    let id = Uuid::new_v4().to_string();
    let saved = sqlx::query(
        "INSERT INTO ed_resources (id, kind, name, status, license, bytes, meta, created_by, created_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
    )
    .bind(&id)
    .bind(kind)
    .bind(name)
    .bind(status)
    .bind(license)
    .bind(i32::try_from(bytes).unwrap_or(i32::MAX))
    .bind(meta.to_string())
    .bind(&staff.actor)
    .bind(now_millis())
    .execute(&state.pool)
    .await;
    if saved.is_err() {
        return Err(store_problem());
    }
    for file in files {
        let wrote = sqlx::query(
            "INSERT INTO ed_resource_files (id, resource_id, role, mime, width, height, bytes, body) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&id)
        .bind(file.role)
        .bind(file.mime)
        .bind(file.width.map(|value| i32::try_from(value).unwrap_or(0)))
        .bind(file.height.map(|value| i32::try_from(value).unwrap_or(0)))
        .bind(i32::try_from(file.body.len()).unwrap_or(i32::MAX))
        .bind(&file.body)
        .execute(&state.pool)
        .await;
        if wrote.is_err() {
            return Err(store_problem());
        }
    }
    Ok(json!({
        "id": id,
        "kind": kind,
        "name": name,
        "status": status,
        "license": license,
        "bytes": bytes,
        "meta": meta,
    }))
}

async fn load_list(state: &AppState) -> Result<Vec<Value>, Response> {
    let rows = sqlx::query_as::<_, (String, String, String, String, String, i32, String)>(
        "SELECT id, kind, name, status, license, bytes, meta FROM ed_resources ORDER BY created_at DESC",
    )
    .fetch_all(&state.pool)
    .await
    .map_err(|_| store_problem())?;
    let mut items = Vec::new();
    for (id, kind, name, status, license, bytes, meta) in rows {
        let parsed: Value = serde_json::from_str(&meta).unwrap_or(json!({}));
        items.push(json!({
            "id": id,
            "kind": kind,
            "name": name,
            "status": status,
            "license": license,
            "bytes": bytes,
            "meta": parsed,
        }));
    }
    Ok(items)
}

async fn ready(state: &AppState, headers: &HeaderMap, mutation: bool) -> Result<Staff, Response> {
    let Some(staff) = load_session(state, headers).await else {
        return Err(problem(adapter_protocol::Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "no staff session",
        )));
    };
    if !mutation {
        if staff.role.allows("template.read") || staff.role.is_administrator() {
            return Ok(staff);
        }
        return Err(deny(
            state,
            &staff,
            "template.read",
            "editor-resource",
            None,
            403,
            "forbidden",
            "Forbidden",
            "a manager cannot see the editor",
        )
        .await);
    }
    require_origin(state, headers)?;
    let token = headers
        .get("x-csrf-token")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if !crate::csrf_matches(token, &staff.csrf) {
        return Err(problem(adapter_protocol::Problem::new(
            403,
            "csrf",
            "CSRF rejected",
            "missing or foreign CSRF token or Origin",
        )));
    }
    if !staff.role.is_administrator() {
        return Err(deny(
            state,
            &staff,
            "design.write",
            "editor-resource",
            None,
            403,
            "forbidden",
            "Forbidden",
            "only an owner or admin can upload",
        )
        .await);
    }
    if staff.step_up_until < now_secs() {
        let _ = record(
            state,
            &staff.actor,
            "design.write",
            "editor-resource",
            None,
            "reauth_required",
        )
        .await;
        return Err(problem(adapter_protocol::Problem::new(
            401,
            "reauth_required",
            "Reauthentication required",
            "confirm your sign-in again",
        )));
    }
    Ok(staff)
}

async fn replay(state: &AppState, headers: &HeaderMap) -> Option<Response> {
    let key = headers
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if key.is_empty() {
        return Some(problem(adapter_protocol::Problem::new(
            400,
            "idempotency_required",
            "Idempotency key required",
            "an idempotency key is required",
        )));
    }
    let existing =
        sqlx::query_scalar::<_, String>("SELECT resource_id FROM ed_resource_idem WHERE key = $1")
            .bind(key)
            .fetch_optional(&state.pool)
            .await
            .ok()??;
    let items = load_list(state).await.ok()?;
    items
        .into_iter()
        .find(|item| item["id"] == existing)
        .map(|item| Json(item).into_response())
}

async fn finish(
    state: &AppState,
    staff: &Staff,
    headers: &HeaderMap,
    result: Result<Value, Response>,
) -> Response {
    let value = match result {
        Ok(value) => value,
        Err(response) => return response,
    };
    let id = value["id"].as_str().unwrap_or("");
    let key = headers
        .get("idempotency-key")
        .and_then(|header| header.to_str().ok())
        .unwrap_or("");
    if !key.is_empty() {
        let _ = sqlx::query("INSERT INTO ed_resource_idem (key, resource_id, created_at) VALUES ($1,$2,$3) ON CONFLICT (key) DO NOTHING")
            .bind(key)
            .bind(id)
            .bind(now_millis())
            .execute(&state.pool)
            .await;
    }
    let outcome = if value["status"] == "blocked" {
        "blocked"
    } else {
        "stored"
    };
    if record(
        state,
        &staff.actor,
        "design.write",
        &format!("resource:{id}"),
        None,
        outcome,
    )
    .await
    .is_err()
    {
        return audit_down();
    }
    (StatusCode::CREATED, Json(value)).into_response()
}

fn matching_brace(input: &str) -> Option<&str> {
    let mut depth = 0usize;
    for (index, ch) in input.char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return input.get(1..index);
                }
            }
            _ => {}
        }
    }
    None
}

fn valid_offset(value: &str) -> bool {
    if value.eq_ignore_ascii_case("from") || value.eq_ignore_ascii_case("to") {
        return true;
    }
    let number = value.trim_end_matches('%');
    number
        .parse::<f64>()
        .is_ok_and(|parsed| (0.0..=100.0).contains(&parsed) && value.ends_with('%'))
}

fn clean_name(value: &str) -> String {
    let trimmed = value.trim();
    let cleaned: String = trimmed
        .chars()
        .filter(|ch| !ch.is_control())
        .take(80)
        .collect();
    if cleaned.is_empty() {
        "Unnamed".into()
    } else {
        cleaned
    }
}

fn clean_note(value: &str) -> String {
    value
        .chars()
        .filter(|ch| !ch.is_control())
        .take(240)
        .collect()
}

fn safe_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 80
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]).to_ascii_lowercase();
    head.contains("<svg")
}

fn font_fail(fail: FontFail) -> Response {
    let (status, code, detail) = match fail {
        FontFail::Timeout => (504, "sanitizer_timeout", "the font took too long to check"),
        FontFail::Crashed => (502, "sanitizer_crashed", "the font check was interrupted"),
        FontFail::Rejected("too_large") => (413, "too_large", "file is larger than 5 MB"),
        FontFail::Rejected("empty") => (415, "empty", "the file is empty"),
        FontFail::Rejected("unreadable") => (415, "unreadable", "could not read the font"),
        FontFail::Rejected(_) => (415, "not_font", "the file is not a font"),
    };
    problem(adapter_protocol::Problem::new(
        status, code, "Rejected", detail,
    ))
}

fn svg_rejected() -> Response {
    problem(adapter_protocol::Problem::new(
        415,
        "unsupported",
        "Rejected",
        "SVG is not accepted: upload a PNG, JPG or WebP",
    ))
}

fn image_problem(error: SanitizeError) -> Response {
    let (status, code, detail) = match error {
        SanitizeError::TooLargeBytes => (413, "too_large", "file is larger than 10 MB"),
        SanitizeError::UnsupportedType => (415, "unsupported", "a jpg, png or webp is required"),
        SanitizeError::TooLargePixels | SanitizeError::TooLargeSide => {
            (413, "too_large", "the image is too large")
        }
        _ => (415, "unreadable", "could not read the image"),
    };
    problem(adapter_protocol::Problem::new(
        status, code, "Rejected", detail,
    ))
}

fn bad(detail: &str) -> Response {
    problem(adapter_protocol::Problem::new(
        400, "invalid", "Invalid", detail,
    ))
}

fn store_problem() -> Response {
    problem(adapter_protocol::Problem::new(
        503,
        "store_unavailable",
        "Store unavailable",
        "the storage did not answer",
    ))
}

fn audit_down() -> Response {
    problem(adapter_protocol::Problem::new(
        503,
        "audit_unavailable",
        "Audit unavailable",
        "the journal entry was not saved",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyframes_keep_only_the_allowlist() {
        let css = "@keyframes rise { from { opacity: 0.2; transform: translateY(8px); } to { opacity: 1; transform: none; } }";
        let clean = sanitize_keyframes(css).unwrap();
        assert!(clean.contains("opacity: 0.2"));
        assert!(clean.contains("transform: none"));
        assert!(!clean.contains("@keyframes"));
    }

    #[test]
    fn keyframes_reject_urls_and_foreign_properties() {
        assert!(
            sanitize_keyframes("@keyframes x { to { background: url(https://evil); } }").is_err()
        );
        assert!(sanitize_keyframes("@keyframes x { to { position: absolute; } }").is_err());
    }

    #[test]
    fn svg_rejects_script_and_keeps_a_rect() {
        let ok = r##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="#141413"/></svg>"##;
        assert!(sanitize_svg(ok).is_ok());
        let linked =
            r#"<svg width="8" height="8"><image href="https://evil.example/a.png"/></svg>"#;
        assert!(sanitize_svg(linked).is_err());
        let script = r#"<svg width="8" height="8"><script>alert(1)</script></svg>"#;
        assert!(sanitize_svg(script).is_err());
    }

    #[test]
    fn stops_become_keyframes() {
        let stops = vec![
            MotionStop {
                at: 0.0,
                opacity: 0.2,
                x: None,
                y: Some(8.0),
            },
            MotionStop {
                at: 100.0,
                opacity: 1.0,
                x: Some(0.0),
                y: Some(0.0),
            },
        ];
        let css = keyframes_from_stops(&stops).unwrap();
        assert!(css.contains("0%"));
        assert!(css.contains("100%"));
    }
}
