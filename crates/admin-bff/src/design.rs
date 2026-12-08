//! Protocol 1.7 proxy. The adapter writes the design system. This module checks
//! the role, asks for step-up on publication, records the audit, and mirrors.

use crate::staff_auth::signed_step_up_at;
use crate::{
    call, deny, guard_mutation, load_session, problem, record, refresh_manifest, AppState,
};
use adapter_client::AdapterResponse;
use adapter_protocol::Problem;
use axum::body::Bytes;
use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use serde_json::{json, Value};

use crate::fonts::{font_bin, package_font, FontFail};

const MAX_FONT: usize = 5 * 1024 * 1024;

pub async fn draft(State(state): State<AppState>, headers: HeaderMap) -> Response {
    forward(
        &state,
        &headers,
        "GET",
        "/v1/design/draft".into(),
        Vec::new(),
    )
    .await
}

pub async fn fonts(State(state): State<AppState>, headers: HeaderMap) -> Response {
    forward(&state, &headers, "GET", "/v1/fonts".into(), Vec::new()).await
}

/// Deletes an uploaded font (R6 n-6); the site refuses built-ins and fonts the design still uses.
pub async fn delete_font(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !id.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-') {
        return problem(Problem::new(404, "not_found", "Not found", "no such font"));
    }
    forward(
        &state,
        &headers,
        "DELETE",
        format!("/v1/fonts/{id}"),
        b"{}".to_vec(),
    )
    .await
}

pub async fn templates(State(state): State<AppState>, headers: HeaderMap) -> Response {
    forward(&state, &headers, "GET", "/v1/templates".into(), Vec::new()).await
}

pub async fn template(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    forward(
        &state,
        &headers,
        "GET",
        format!("/v1/templates/{id}"),
        Vec::new(),
    )
    .await
}

pub async fn budget(State(state): State<AppState>, headers: HeaderMap) -> Response {
    forward(
        &state,
        &headers,
        "GET",
        "/v1/speed/budget".into(),
        Vec::new(),
    )
    .await
}

pub async fn put_token(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    forward(
        &state,
        &headers,
        "PUT",
        "/v1/design/draft/tokens".into(),
        body.to_vec(),
    )
    .await
}

pub async fn post_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    forward(
        &state,
        &headers,
        "POST",
        "/v1/design/draft/tokens".into(),
        body.to_vec(),
    )
    .await
}

pub async fn delete_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    forward(
        &state,
        &headers,
        "DELETE",
        "/v1/design/draft/tokens".into(),
        body.to_vec(),
    )
    .await
}

pub async fn publish_design(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    forward(
        &state,
        &headers,
        "POST",
        "/v1/design/publications".into(),
        body.to_vec(),
    )
    .await
}

pub async fn publish_template(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    forward(
        &state,
        &headers,
        "POST",
        format!("/v1/templates/{id}/publications"),
        body.to_vec(),
    )
    .await
}

pub async fn copy_template(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    forward(
        &state,
        &headers,
        "POST",
        format!("/v1/templates/{id}/copies"),
        body.to_vec(),
    )
    .await
}

pub async fn put_budget(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    forward(
        &state,
        &headers,
        "PUT",
        "/v1/speed/budget".into(),
        body.to_vec(),
    )
    .await
}

pub async fn upload_font(State(state): State<AppState>, request: Request) -> Response {
    let headers = request.headers().clone();
    let Some(staff) = load_session(&state, &headers).await else {
        return problem(Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "no staff session",
        ));
    };
    if !staff.role.allows("design.write") {
        return deny(
            &state,
            &staff,
            "design.write",
            "font:upload",
            None,
            403,
            "forbidden",
            "Forbidden",
            "the role cannot do that",
        )
        .await;
    }
    let idem = headers
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if idem.is_empty() {
        return problem(Problem::new(
            400,
            "idempotency_required",
            "Idempotency key required",
            "Idempotency-Key is required",
        ));
    }
    if let Err(response) = refresh_manifest(&state, &staff).await {
        return response;
    }
    if let Err(response) = guard_mutation(&state, &headers, &staff).await {
        return response;
    }
    let bytes = match axum::body::to_bytes(request.into_body(), MAX_FONT + 1).await {
        Ok(bytes) if bytes.len() > MAX_FONT => {
            return font_problem(&state, &staff, 413, "too_large", "file is larger than 5 MB")
                .await;
        }
        Ok(bytes) => bytes,
        Err(_) => {
            return font_problem(&state, &staff, 413, "too_large", "file is larger than 5 MB").await
        }
    };
    let permit = match state.slots.clone().try_acquire_owned() {
        Ok(permit) => permit,
        Err(_) => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                [(header::RETRY_AFTER, "1")],
                problem(Problem::new(
                    503,
                    "sanitizer_busy",
                    "Sanitizer busy",
                    "try the upload again",
                ))
                .into_response(),
            )
                .into_response();
        }
    };
    let packaged = match package_font(&font_bin(), &bytes).await {
        Ok(packaged) => packaged,
        Err(FontFail::Timeout) => {
            drop(permit);
            return font_problem(
                &state,
                &staff,
                504,
                "sanitizer_timeout",
                "the font took too long to check",
            )
            .await;
        }
        Err(FontFail::Crashed) => {
            drop(permit);
            return font_problem(
                &state,
                &staff,
                502,
                "sanitizer_crashed",
                "the font check was interrupted",
            )
            .await;
        }
        Err(FontFail::Rejected(code)) => {
            drop(permit);
            let detail = match code {
                "too_large" => "file is larger than 5 MB",
                "empty" => "the file is empty",
                "unreadable" => "could not read the font",
                _ => "the file is not a font",
            };
            let status = if code == "too_large" { 413 } else { 415 };
            return font_problem(&state, &staff, status, code, detail).await;
        }
    };
    drop(permit);
    let mut meta = packaged.meta;
    if let Some(map) = meta.as_object_mut() {
        map.insert(
            "woff2_base64".into(),
            json!(base64::engine::general_purpose::STANDARD.encode(&packaged.woff2)),
        );
    }
    let body = serde_json::to_vec(&meta).unwrap_or_default();
    forward(&state, &headers, "POST", "/v1/fonts".into(), body).await
}

async fn font_problem(
    state: &AppState,
    staff: &crate::Staff,
    status: u16,
    code: &'static str,
    detail: &str,
) -> Response {
    if record(
        state,
        &staff.actor,
        "design.write",
        "font:upload",
        None,
        code,
    )
    .await
    .is_err()
    {
        return problem(Problem::new(
            503,
            "audit_unavailable",
            "Audit unavailable",
            "the denial was not recorded",
        ));
    }
    problem(Problem::new(status, code, "Rejected", detail))
}

async fn forward(
    state: &AppState,
    headers: &HeaderMap,
    method: &str,
    path: String,
    body: Vec<u8>,
) -> Response {
    let Some(staff) = load_session(state, headers).await else {
        return problem(Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "no staff session",
        ));
    };
    let capability = capability_for(method, &path);
    if !staff.role.allows(capability) {
        return deny(
            state,
            &staff,
            capability,
            &resource_of(&path),
            None,
            403,
            "forbidden",
            "Forbidden",
            "the role cannot do that",
        )
        .await;
    }
    let mut outbound = body;
    if method != "GET" {
        let mut value = match object_body(&outbound) {
            Ok(value) => value,
            Err(response) => return response,
        };
        if let Some(map) = value.as_object_mut() {
            map.remove("role");
            map.remove("step_up_at");
        }
        if capability == "design.publish" || capability == "template.publish" {
            if staff.step_up_until < crate::now_secs() {
                return problem(Problem::new(
                    401,
                    "reauth_required",
                    "Reauthentication required",
                    "confirm a second factor",
                ));
            }
            if let Some(map) = value.as_object_mut() {
                map.insert(
                    "step_up_at".into(),
                    json!(signed_step_up_at(state, staff.step_up_until)),
                );
            }
        }
        outbound = serde_json::to_vec(&value).unwrap_or_default();
        if let Err(response) = refresh_manifest(state, &staff).await {
            return response;
        }
        if let Err(response) = guard_mutation(state, headers, &staff).await {
            return response;
        }
    }
    let idem = headers
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let response = match call(
        state,
        &staff,
        method,
        &path,
        outbound,
        capability,
        if method == "GET" { None } else { idem },
        Vec::new(),
    )
    .await
    {
        Ok(response) => response,
        Err(response) => return response,
    };
    let result = audit_result(&response);
    if method != "GET"
        && record(
            state,
            &staff.actor,
            capability,
            &resource_of(&path),
            None,
            &result,
        )
        .await
        .is_err()
    {
        return problem(Problem::new(
            503,
            "audit_unavailable",
            "Audit unavailable",
            "the result was withheld because the audit insert failed",
        ));
    }
    if (200..300).contains(&response.status) {
        mirror(state, &path, &response.body).await;
    }
    proxy(response)
}

fn capability_for(method: &str, path: &str) -> &'static str {
    if path.contains("/design/publications") {
        return "design.publish";
    }
    if path.contains("/templates/") && path.ends_with("/publications") {
        return "template.publish";
    }
    if path.contains("/copies") {
        return "template.write";
    }
    if method != "GET"
        && (path.contains("/design/") || path.contains("/fonts") || path.contains("/speed/"))
    {
        return "design.write";
    }
    if path.contains("/templates") {
        return "template.read";
    }
    "design.read"
}

fn resource_of(path: &str) -> String {
    if let Some(id) = path.split("/templates/").nth(1) {
        let id = id.split('/').next().unwrap_or(id);
        return format!("template:{id}");
    }
    if path.contains("/fonts") {
        return "font".into();
    }
    if path.contains("/speed/") {
        return "speed:budget".into();
    }
    "design".into()
}

fn audit_result(response: &AdapterResponse) -> String {
    if !(200..300).contains(&response.status) {
        return problem_code(&response.body).unwrap_or_else(|| response.status.to_string());
    }
    let Ok(value) = serde_json::from_slice::<Value>(&response.body) else {
        return "ok".into();
    };
    if value.get("published_over_budget").and_then(Value::as_bool) == Some(true) {
        return "published_over_budget".into();
    }
    if value.get("published").and_then(Value::as_bool) == Some(false) {
        return "over_budget_notice".into();
    }
    "ok".into()
}

fn problem_code(body: &[u8]) -> Option<String> {
    serde_json::from_slice::<Value>(body)
        .ok()?
        .get("code")?
        .as_str()
        .map(str::to_owned)
}

fn object_body(bytes: &[u8]) -> Result<Value, Response> {
    if bytes.is_empty() {
        return Ok(json!({}));
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| {
        problem(Problem::new(
            400,
            "invalid_json",
            "Invalid JSON",
            "body is not json",
        ))
    })?;
    if value.is_object() {
        Ok(value)
    } else {
        Err(problem(Problem::new(
            422,
            "invalid_payload",
            "Invalid payload",
            "body must be an object",
        )))
    }
}

fn proxy(response: AdapterResponse) -> Response {
    let content_type = if (200..300).contains(&response.status) {
        "application/json"
    } else {
        "application/problem+json"
    };
    (
        StatusCode::from_u16(response.status).unwrap_or(StatusCode::BAD_GATEWAY),
        [(header::CONTENT_TYPE, content_type)],
        response.body,
    )
        .into_response()
}

async fn mirror(state: &AppState, path: &str, body: &[u8]) {
    let Ok(value) = serde_json::from_slice::<Value>(body) else {
        return;
    };
    if path.contains("/speed/budget") || value.get("scope").is_some() && path.ends_with("/budget") {
        let _ = sqlx::query(
            "INSERT INTO speed_budgets (id, scope, template_id, page_kb, font_kb, css_kb, lcp_ms) VALUES ('global', 'global', NULL, $1, $2, $3, $4) ON CONFLICT (id) DO UPDATE SET page_kb = EXCLUDED.page_kb, font_kb = EXCLUDED.font_kb, css_kb = EXCLUDED.css_kb, lcp_ms = EXCLUDED.lcp_ms",
        )
        .bind(value.get("page_kb").and_then(Value::as_i64).unwrap_or(500))
        .bind(value.get("font_kb").and_then(Value::as_i64).unwrap_or(200))
        .bind(value.get("css_kb").and_then(Value::as_i64).unwrap_or(60))
        .bind(value.get("lcp_ms").and_then(Value::as_i64).unwrap_or(2500))
        .execute(&state.pool)
        .await;
    }
    if let Some(version) = value.get("version") {
        mirror_version(state, version, value.get("tokens")).await;
    }
    if let Some(fonts) = value.get("fonts").and_then(Value::as_array) {
        for font in fonts {
            mirror_font(state, font).await;
        }
        // The list is the whole library: an uploaded font the site no longer has was deleted.
        let ids: Vec<String> = fonts
            .iter()
            .filter_map(|font| font.get("id").and_then(Value::as_str).map(str::to_owned))
            .collect();
        let _ = sqlx::query("DELETE FROM fonts WHERE source = 'upload' AND NOT (id = ANY($1))")
            .bind(&ids)
            .execute(&state.pool)
            .await;
    }
    if let Some(templates) = value.get("templates").and_then(Value::as_array) {
        for template in templates {
            mirror_template(state, template).await;
        }
    } else if value.get("kind").is_some() && value.get("origin").is_some() {
        mirror_template(state, &value).await;
    }
}

async fn mirror_version(state: &AppState, version: &Value, tokens: Option<&Value>) {
    let Some(id) = version.get("id").and_then(Value::as_str) else {
        return;
    };
    let _ = sqlx::query(
        "INSERT INTO ds_versions (id, number, status, parent_id, published_at, published_by) VALUES ($1, $2, $3, $4, NULL, $5) ON CONFLICT (id) DO UPDATE SET number = EXCLUDED.number, status = EXCLUDED.status, published_by = EXCLUDED.published_by",
    )
    .bind(id)
    .bind(version.get("number").and_then(Value::as_i64).unwrap_or(1))
    .bind(version.get("status").and_then(Value::as_str).unwrap_or("draft"))
    .bind(version.get("parent_id").and_then(Value::as_str))
    .bind(version.get("published_by").and_then(Value::as_str))
    .execute(&state.pool)
    .await;
    let Some(tokens) = tokens.and_then(Value::as_array) else {
        return;
    };
    let _ = sqlx::query("DELETE FROM ds_tokens WHERE ds_version_id = $1")
        .bind(id)
        .execute(&state.pool)
        .await;
    for token in tokens {
        let _ = sqlx::query(
            "INSERT INTO ds_tokens (ds_version_id, name, token_group, value, note) VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(id)
        .bind(token.get("name").and_then(Value::as_str).unwrap_or(""))
        .bind(token.get("group").and_then(Value::as_str).unwrap_or("other"))
        .bind(token.get("value").and_then(Value::as_str).unwrap_or(""))
        .bind(token.get("role").and_then(Value::as_str))
        .execute(&state.pool)
        .await;
    }
}

async fn mirror_font(state: &AppState, font: &Value) {
    let Some(id) = font.get("id").and_then(Value::as_str) else {
        return;
    };
    let source = font
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or("upload");
    let license = if source == "builtin" {
        font.get("license").and_then(Value::as_str)
    } else {
        None
    };
    let _ = sqlx::query(
        "INSERT INTO fonts (id, family, source, license) VALUES ($1, $2, $3, $4) ON CONFLICT (id) DO UPDATE SET family = EXCLUDED.family, source = EXCLUDED.source, license = EXCLUDED.license",
    )
    .bind(id)
    .bind(font.get("family").and_then(Value::as_str).unwrap_or(""))
    .bind(source)
    .bind(license)
    .execute(&state.pool)
    .await;
    let Some(files) = font.get("files").and_then(Value::as_array) else {
        return;
    };
    for file in files {
        let Some(file_id) = file.get("id").and_then(Value::as_str) else {
            continue;
        };
        let _ = sqlx::query(
            "INSERT INTO font_files (id, font_id, weight, style, unicode_range, media_id, bytes, sha256, original_format) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) ON CONFLICT (id) DO UPDATE SET bytes = EXCLUDED.bytes, sha256 = EXCLUDED.sha256",
        )
        .bind(file_id)
        .bind(id)
        .bind(file.get("weight").and_then(Value::as_i64).unwrap_or(400))
        .bind(file.get("style").and_then(Value::as_str).unwrap_or("normal"))
        .bind(file.get("unicode_range").and_then(Value::as_str).unwrap_or(""))
        .bind(file.get("media_id").and_then(Value::as_str))
        .bind(file.get("bytes").and_then(Value::as_i64).unwrap_or(0))
        .bind(file.get("sha256").and_then(Value::as_str).unwrap_or(""))
        .bind(file.get("original_format").and_then(Value::as_str).unwrap_or("woff2"))
        .execute(&state.pool)
        .await;
    }
}

async fn mirror_template(state: &AppState, template: &Value) {
    let Some(id) = template.get("id").and_then(Value::as_str) else {
        return;
    };
    let _ = sqlx::query(
        "INSERT INTO templates (id, kind, name, parent_id, origin) VALUES ($1, $2, $3, $4, $5) ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name, origin = EXCLUDED.origin",
    )
    .bind(id)
    .bind(template.get("kind").and_then(Value::as_str).unwrap_or("page"))
    .bind(template.get("name").and_then(Value::as_str).unwrap_or(""))
    .bind(template.get("parent_id").and_then(Value::as_str))
    .bind(template.get("origin").and_then(Value::as_str).unwrap_or("live"))
    .execute(&state.pool)
    .await;
    if template.get("speed").is_some() {
        let version_id = format!("{id}-mirrored");
        let _ = sqlx::query(
            "INSERT INTO template_versions (id, template_id, number, status, layout, schema, speed, published_over_budget) VALUES ($1, $2, 1, 'published', '{}', '{}', $3, $4) ON CONFLICT (id) DO UPDATE SET speed = EXCLUDED.speed, published_over_budget = EXCLUDED.published_over_budget",
        )
        .bind(version_id)
        .bind(id)
        .bind(template.get("speed").cloned())
        .bind(template.get("published_over_budget").and_then(Value::as_bool).unwrap_or(false))
        .execute(&state.pool)
        .await;
    }
}
