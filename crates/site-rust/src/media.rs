use super::{
    commit_idempotent, content_sha256, guard, idempotency_key, idempotency_unavailable, json_ok,
    problem, App, Hold,
};
use adapter_protocol::Problem;
use axum::body::Bytes;
use axum::extract::{Path, Request, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::json;
use uuid::Uuid;

const MAX_MEDIA_BYTES: usize = 10 * 1024 * 1024;

pub(super) async fn list_media(State(state): State<App>, request: Request) -> Response {
    if super::protocol_minor(&state.protocol) < 2 {
        return missing();
    }
    if let Some(gate) = &state.media_gate {
        gate.signal_list();
    }
    let (method, path, headers) = super::parts_of(&request);
    if let Err(response) = guard(
        &state,
        &method,
        &path,
        &headers,
        &Bytes::new(),
        "media.read",
    )
    .await
    {
        return response;
    }
    let rows = sqlx::query_as::<_, (String, String, String, i32, i32, i32, String)>(
        "SELECT id, sha256, mime, width, height, octet_length(bytes)::int4, status FROM media WHERE status <> 'archived' ORDER BY id",
    )
    .fetch_all(&state.pool)
    .await
    .expect("media list");
    let media: Vec<_> = rows
        .into_iter()
        .map(|(id, sha256, mime, width, height, byte_length, status)| {
            json!({
                "id": id,
                "sha256": sha256,
                "mime": mime,
                "width": width,
                "height": height,
                "byte_length": byte_length,
                "status": status
            })
        })
        .collect();
    json_ok(StatusCode::OK, json!({"media": media}))
}

pub(super) async fn get_media(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    if super::protocol_minor(&state.protocol) < 2 {
        return missing();
    }
    if let Some(gate) = &state.media_gate {
        gate.signal_get();
    }
    let (method, path, headers) = super::parts_of(&request);
    if let Err(response) = guard(
        &state,
        &method,
        &path,
        &headers,
        &Bytes::new(),
        "media.read",
    )
    .await
    {
        return response;
    }
    if !safe_id(&id) {
        return missing();
    }
    let row = sqlx::query_as::<_, (String, Vec<u8>)>("SELECT mime, bytes FROM media WHERE id = $1")
        .bind(&id)
        .fetch_optional(&state.pool)
        .await
        .expect("media get");
    let Some((mime, bytes)) = row else {
        return missing();
    };
    let ext = extension(&mime);
    let disposition = format!("inline; filename=\"{id}.{ext}\"");
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, mime),
            (
                header::HeaderName::from_static("x-content-type-options"),
                "nosniff".into(),
            ),
            (header::CONTENT_DISPOSITION, disposition),
        ],
        bytes,
    )
        .into_response()
}

pub(super) async fn create_media(State(state): State<App>, request: Request) -> Response {
    if super::protocol_minor(&state.protocol) < 2 {
        return missing();
    }
    let (parts, body) = request.into_parts();
    let bytes = match axum::body::to_bytes(body, MAX_MEDIA_BYTES + 1).await {
        Ok(bytes) if bytes.len() > MAX_MEDIA_BYTES => return too_large(),
        Ok(bytes) => bytes,
        Err(_) => return too_large(),
    };
    let request = Request::from_parts(parts, axum::body::Body::empty());
    let (method, path, headers) = super::parts_of(&request);
    let claims = match guard(&state, &method, &path, &headers, &bytes, "media.upload").await {
        Ok(claims) => claims,
        Err(response) => return response,
    };
    let Some(key) = idempotency_key(&headers) else {
        return problem(Problem::new(
            400,
            "idempotency_required",
            "Idempotency key required",
            "Idempotency-Key is required",
        ));
    };
    let sha = content_sha256(&bytes);
    let query = request.uri().query().unwrap_or("");
    let claimed = query_param(query, "sha").unwrap_or_default();
    if claimed != sha {
        return problem(Problem::new(
            400,
            "sha_mismatch",
            "SHA mismatch",
            "X-Media-Sha256 does not match the body",
        ));
    }
    let width: i32 = match query_param(query, "w").and_then(|v| v.parse().ok()) {
        Some(value) if value > 0 => value,
        _ => {
            return problem(Problem::new(
                400,
                "invalid_payload",
                "Invalid payload",
                "width is required",
            ))
        }
    };
    let height: i32 = match query_param(query, "h").and_then(|v| v.parse().ok()) {
        Some(value) if value > 0 => value,
        _ => {
            return problem(Problem::new(
                400,
                "invalid_payload",
                "Invalid payload",
                "height is required",
            ))
        }
    };
    let mime = match headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
    {
        Some("image/jpeg" | "image/png" | "image/webp" | "image/gif") => headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap()
            .to_owned(),
        _ => {
            return problem(Problem::new(
                415,
                "unsupported_type",
                "Unsupported type",
                "media content type is not a sanitized image",
            ))
        }
    };
    let idem_path = "/v1/media".to_owned();
    let mut tx =
        match super::hold_idempotency(&state, &claims, "POST", &idem_path, &key, &sha).await {
            Hold::Replay(response) => return response,
            Hold::Mismatch => {
                return problem(Problem::new(
                    409,
                    "idempotency_mismatch",
                    "Idempotency mismatch",
                    "key was reused with a different body",
                ));
            }
            Hold::Unavailable => return idempotency_unavailable(),
            Hold::Ready(tx) => tx,
        };
    let id = Uuid::new_v4().to_string();
    let inserted = sqlx::query(
        "INSERT INTO media (id, sha256, mime, width, height, bytes, status, revision) VALUES ($1,$2,$3,$4,$5,$6,'stored',1)",
    )
    .bind(&id)
    .bind(&sha)
    .bind(&mime)
    .bind(width)
    .bind(height)
    .bind(bytes.as_ref())
    .execute(&mut *tx)
    .await;
    if inserted.is_err() {
        drop(tx);
        return problem(Problem::new(
            409,
            "adapter_rejected",
            "Adapter rejected",
            "media was not stored",
        ));
    }
    let body = json!({
        "id": id,
        "sha256": sha,
        "mime": mime,
        "width": width,
        "height": height,
        "byte_length": bytes.len(),
        "status": "stored"
    });
    if commit_idempotent(
        tx,
        &claims,
        "POST",
        &idem_path,
        &key,
        StatusCode::CREATED,
        &body,
        "media.upload",
        &format!("media:{sha}"),
        Some(1),
        "created",
    )
    .await
    .is_err()
    {
        return idempotency_unavailable();
    }
    json_ok(StatusCode::CREATED, body)
}

pub(super) async fn archive_media(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    if super::protocol_minor(&state.protocol) < 2 {
        return missing();
    }
    let (request, bytes) = super::read_body(request).await;
    let (method, path, headers) = super::parts_of(&request);
    let claims = match guard(&state, &method, &path, &headers, &bytes, "media.archive").await {
        Ok(claims) => claims,
        Err(response) => return response,
    };
    let Some(key) = idempotency_key(&headers) else {
        return problem(Problem::new(
            400,
            "idempotency_required",
            "Idempotency key required",
            "Idempotency-Key is required",
        ));
    };
    if !safe_id(&id) {
        return missing();
    }
    if let Some(gate) = &state.media_gate {
        gate.hold_archive().await;
    }
    if let Some(gate) = &state.race_gate {
        gate.wait(false).await;
    }
    let hash = content_sha256(&bytes);
    let idem_path = format!("/v1/media/{id}/archive");
    let mut tx =
        match super::hold_idempotency(&state, &claims, "POST", &idem_path, &key, &hash).await {
            Hold::Replay(response) => return response,
            Hold::Mismatch => {
                return problem(Problem::new(
                    409,
                    "idempotency_mismatch",
                    "Idempotency mismatch",
                    "key was reused with a different body",
                ));
            }
            Hold::Unavailable => return idempotency_unavailable(),
            Hold::Ready(tx) => tx,
        };
    let status =
        sqlx::query_as::<_, (String,)>("SELECT status FROM media WHERE id = $1 FOR UPDATE")
            .bind(&id)
            .fetch_optional(&mut *tx)
            .await;
    let Ok(status) = status else {
        drop(tx);
        return super::idempotency_unavailable();
    };
    let Some((status,)) = status else {
        drop(tx);
        return missing();
    };
    let Ok(refs) = super::page_doc::ref_count(&mut tx, &id).await else {
        drop(tx);
        return super::idempotency_unavailable();
    };
    if refs > 0 {
        let body = super::page_doc::media_in_use();
        if super::commit_idempotent(
            tx,
            &claims,
            "POST",
            &idem_path,
            &key,
            axum::http::StatusCode::CONFLICT,
            &body,
            "media.archive",
            &format!("media:{id}"),
            None,
            "media_in_use",
        )
        .await
        .is_err()
        {
            return super::idempotency_unavailable();
        }
        return super::problem(adapter_protocol::Problem::new(
            409,
            "media_in_use",
            "Media in use",
            "a draft or published document still references this media",
        ));
    }
    if status == "archived" {
        let body = json!({"id": id, "status": "archived"});
        if super::commit_idempotent(
            tx,
            &claims,
            "POST",
            &idem_path,
            &key,
            axum::http::StatusCode::OK,
            &body,
            "media.archive",
            &format!("media:{id}"),
            None,
            "archived",
        )
        .await
        .is_err()
        {
            return super::idempotency_unavailable();
        }
        return super::json_ok(axum::http::StatusCode::OK, body);
    }
    let updated = sqlx::query("UPDATE media SET status = 'archived', revision = revision + 1 WHERE id = $1 AND status <> 'archived'")
        .bind(&id)
        .execute(&mut *tx)
        .await;
    if updated
        .as_ref()
        .map(|done| done.rows_affected())
        .unwrap_or(0)
        == 0
    {
        let exists = sqlx::query_as::<_, (i64,)>("SELECT revision FROM media WHERE id = $1")
            .bind(&id)
            .fetch_optional(&mut *tx)
            .await
            .ok()
            .flatten();
        if exists.is_none() {
            drop(tx);
            return missing();
        }
    }
    let body = json!({"id": id, "status": "archived"});
    if commit_idempotent(
        tx,
        &claims,
        "POST",
        &idem_path,
        &key,
        StatusCode::OK,
        &body,
        "media.archive",
        &format!("media:{id}"),
        None,
        "archived",
    )
    .await
    .is_err()
    {
        return idempotency_unavailable();
    }
    json_ok(StatusCode::OK, body)
}

pub(super) async fn list_derivatives(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    if super::protocol_minor(&state.protocol) < 3 {
        return missing();
    }
    let (method, path, headers) = super::parts_of(&request);
    if let Err(response) = guard(
        &state,
        &method,
        &path,
        &headers,
        &Bytes::new(),
        "media.read",
    )
    .await
    {
        return response;
    }
    if !safe_id(&id) {
        return missing();
    }
    let rows = sqlx::query_as::<_, (String, String, i32, i32, i32, i32, String, String, i32, i32)>(
        "SELECT id, preset, cx, cy, cw, ch, sha256, mime, width, height FROM media_derivatives WHERE media_id = $1 ORDER BY preset, cx, cy, cw, ch",
    )
    .bind(&id)
    .fetch_all(&state.pool)
    .await
    .expect("derivative list");
    let derivatives: Vec<_> = rows
        .into_iter()
        .map(
            |(id, preset, cx, cy, cw, ch, sha256, mime, width, height)| {
                json!({
                    "id": id, "preset": preset, "cx": cx, "cy": cy, "cw": cw, "ch": ch,
                    "sha256": sha256, "mime": mime, "width": width, "height": height
                })
            },
        )
        .collect();
    json_ok(StatusCode::OK, json!({"derivatives": derivatives}))
}

pub(super) async fn get_derivative(
    State(state): State<App>,
    Path((id, preset)): Path<(String, String)>,
    request: Request,
) -> Response {
    if super::protocol_minor(&state.protocol) < 3 {
        return missing();
    }
    let (method, path, headers) = super::parts_of(&request);
    if let Err(response) = guard(
        &state,
        &method,
        &path,
        &headers,
        &Bytes::new(),
        "media.read",
    )
    .await
    {
        return response;
    }
    if !safe_id(&id) || !allowed_preset(&preset) {
        return missing();
    }
    let (cx, cy, cw, ch) = crop_from_query(request.uri().query());
    let row = sqlx::query_as::<_, (String, Vec<u8>)>(
        "SELECT mime, bytes FROM media_derivatives WHERE media_id = $1 AND preset = $2 AND cx = $3 AND cy = $4 AND cw = $5 AND ch = $6",
    )
    .bind(&id)
    .bind(&preset)
    .bind(cx)
    .bind(cy)
    .bind(cw)
    .bind(ch)
    .fetch_optional(&state.pool)
    .await
    .expect("derivative get");
    let Some((mime, bytes)) = row else {
        return missing();
    };
    let ext = extension(&mime);
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, mime),
            (
                header::HeaderName::from_static("x-content-type-options"),
                "nosniff".into(),
            ),
            (
                header::CONTENT_DISPOSITION,
                format!("inline; filename=\"{preset}.{ext}\""),
            ),
        ],
        bytes,
    )
        .into_response()
}

pub(super) async fn create_derivative(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    if super::protocol_minor(&state.protocol) < 3 {
        return missing();
    }
    let (parts, body) = request.into_parts();
    let bytes = match axum::body::to_bytes(body, MAX_MEDIA_BYTES + 1).await {
        Ok(bytes) if bytes.len() > MAX_MEDIA_BYTES => return too_large(),
        Ok(bytes) => bytes,
        Err(_) => return too_large(),
    };
    let request = Request::from_parts(parts, axum::body::Body::empty());
    let (method, path, headers) = super::parts_of(&request);
    let claims = match guard(&state, &method, &path, &headers, &bytes, "media.derive").await {
        Ok(claims) => claims,
        Err(response) => return response,
    };
    let Some(key) = idempotency_key(&headers) else {
        return problem(Problem::new(
            400,
            "idempotency_required",
            "Idempotency key required",
            "Idempotency-Key is required",
        ));
    };
    if !safe_id(&id) {
        return missing();
    }
    let query = request.uri().query().unwrap_or("");
    let Some(preset) = query_param(query, "preset") else {
        return invalid_crop_or_preset("unknown_preset", "preset is not in the allowlist");
    };
    if !allowed_preset(preset) {
        return invalid_crop_or_preset("unknown_preset", "preset is not in the allowlist");
    }
    let (cx, cy, cw, ch) = match required_crop(query) {
        Ok(crop) => crop,
        Err(response) => return response,
    };
    let mime = match headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
    {
        Some(value @ ("image/jpeg" | "image/png" | "image/webp")) => value.to_owned(),
        _ => {
            return invalid_crop_or_preset(
                "unsupported_type",
                "derivative content type is not an image",
            )
        }
    };
    if let Some(gate) = &state.race_gate {
        gate.wait(true).await;
    }
    let hash = content_sha256(&bytes);
    let idem_path = format!("/v1/media/{id}/derivatives");
    let mut tx =
        match super::hold_idempotency(&state, &claims, "POST", &idem_path, &key, &hash).await {
            Hold::Replay(response) => return response,
            Hold::Mismatch => {
                return problem(Problem::new(
                    409,
                    "idempotency_mismatch",
                    "Idempotency mismatch",
                    "key was reused with a different body",
                ));
            }
            Hold::Unavailable => return idempotency_unavailable(),
            Hold::Ready(tx) => tx,
        };
    let status =
        sqlx::query_as::<_, (String,)>("SELECT status FROM media WHERE id = $1 FOR UPDATE")
            .bind(&id)
            .fetch_optional(&mut *tx)
            .await;
    let Ok(status) = status else {
        drop(tx);
        return problem(Problem::new(
            409,
            "adapter_rejected",
            "Adapter rejected",
            "derivative was not stored",
        ));
    };
    let Some((status,)) = status else {
        drop(tx);
        return missing();
    };
    if status == "archived" {
        drop(tx);
        return problem(Problem::new(
            409,
            "media_archived",
            "Media archived",
            "an archived master is not derived",
        ));
    }
    let derivative_id = Uuid::new_v4().to_string();
    let width = query_param(query, "w")
        .and_then(|value| value.parse::<i32>().ok())
        .unwrap_or(0);
    let height = query_param(query, "h")
        .and_then(|value| value.parse::<i32>().ok())
        .unwrap_or(0);
    let inserted = sqlx::query(
        "INSERT INTO media_derivatives (id, media_id, preset, cx, cy, cw, ch, sha256, mime, width, height, bytes) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)",
    )
    .bind(&derivative_id)
    .bind(&id)
    .bind(preset)
    .bind(cx)
    .bind(cy)
    .bind(cw)
    .bind(ch)
    .bind(&hash)
    .bind(&mime)
    .bind(width)
    .bind(height)
    .bind(bytes.as_ref())
    .execute(&mut *tx)
    .await;
    if inserted.is_err() {
        drop(tx);
        return problem(Problem::new(
            409,
            "derivative_exists",
            "Derivative exists",
            "this preset and crop already exist",
        ));
    }
    let body = json!({
        "id": derivative_id,
        "media_id": id,
        "preset": preset,
        "cx": cx,
        "cy": cy,
        "cw": cw,
        "ch": ch,
        "sha256": hash,
        "mime": mime,
        "width": width,
        "height": height
    });
    if commit_idempotent(
        tx,
        &claims,
        "POST",
        &idem_path,
        &key,
        StatusCode::CREATED,
        &body,
        "media.derive",
        &format!("derivative:{derivative_id}"),
        Some(1),
        "created",
    )
    .await
    .is_err()
    {
        return idempotency_unavailable();
    }
    json_ok(StatusCode::CREATED, body)
}

fn allowed_preset(preset: &str) -> bool {
    matches!(preset, "thumb" | "content" | "full")
}

fn crop_from_query(query: Option<&str>) -> (i32, i32, i32, i32) {
    let query = query.unwrap_or("");
    (
        query_param(query, "cx")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0),
        query_param(query, "cy")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0),
        query_param(query, "cw")
            .and_then(|value| value.parse().ok())
            .unwrap_or(1_000_000),
        query_param(query, "ch")
            .and_then(|value| value.parse().ok())
            .unwrap_or(1_000_000),
    )
}

fn required_crop(query: &str) -> Result<(i32, i32, i32, i32), Response> {
    let parse = |name: &str| -> Result<i32, Response> {
        query_param(query, name)
            .and_then(|value| value.parse().ok())
            .ok_or_else(|| invalid_crop_or_preset("invalid_crop", "crop millionths are required"))
    };
    let cx = parse("cx")?;
    let cy = parse("cy")?;
    let cw = parse("cw")?;
    let ch = parse("ch")?;
    if !crop_axis_in_square(cx, cw) || !crop_axis_in_square(cy, ch) {
        return Err(invalid_crop_or_preset(
            "invalid_crop",
            "crop is outside the unit square",
        ));
    }
    Ok((cx, cy, cw, ch))
}

fn crop_axis_in_square(origin: i32, span: i32) -> bool {
    (0..=1_000_000).contains(&origin)
        && (1..=1_000_000).contains(&span)
        && origin.checked_add(span).is_some_and(|sum| sum <= 1_000_000)
}

fn invalid_crop_or_preset(code: &'static str, detail: &'static str) -> Response {
    let status = if code == "unsupported_type" { 415 } else { 422 };
    problem(Problem::new(status, code, "Rejected derivative", detail))
}

fn missing() -> Response {
    problem(Problem::new(
        404,
        "not_found",
        "Not found",
        "media route is not available",
    ))
}

fn too_large() -> Response {
    problem(Problem::new(
        413,
        "too_large",
        "Too large",
        "media body exceeds 10MiB",
    ))
}

fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
}

fn extension(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "bin",
    }
}

fn query_param<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then_some(value)
    })
}

#[cfg(test)]
mod crop_bounds {
    use super::required_crop;

    #[test]
    fn ua2b_overflow_and_boundary_crops_are_rejected() {
        for query in [
            "cx=1000000&cy=0&cw=2147483647&ch=1",
            "cx=0&cy=1000000&cw=1&ch=2147483647",
            "cx=1&cy=0&cw=2147483647&ch=1000000",
            "cx=0&cy=1&cw=1000000&ch=2147483647",
            "cx=1000000&cy=0&cw=1&ch=1000000",
            "cx=0&cy=1000000&cw=1000000&ch=1",
            "cx=0&cy=0&cw=0&ch=1000000",
            "cx=0&cy=0&cw=1000000&ch=0",
            "cx=-1&cy=0&cw=1&ch=1",
            "cx=0&cy=0&cw=2147483648&ch=1",
            "cx=0&cy=0&cw=1000001&ch=1",
            "cx=500000&cy=0&cw=500001&ch=1",
            "cx=0&cy=500000&cw=1&ch=500001",
        ] {
            assert!(required_crop(query).is_err(), "{query}");
        }
        assert!(required_crop("cx=0&cy=0&cw=1000000&ch=1000000").is_ok());
        assert!(required_crop("cx=0&cy=0&cw=500000&ch=1000000").is_ok());
        assert!(required_crop("cx=999999&cy=999999&cw=1&ch=1").is_ok());
    }
}
