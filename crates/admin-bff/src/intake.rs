use super::{
    call, deny, guard_mutation, load_session, problem, proxy_response, record, refresh_manifest,
    AppState, Staff,
};
use crate::sanitize::{run_sanitizer, sanitizer_bin, SanitizeFail};
use adapter_protocol::{content_sha256, Problem};
use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};

const MAX_MEDIA_BYTES: usize = 10 * 1024 * 1024;

pub(super) async fn list_media(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(staff) = load_session(&state, &headers).await else {
        return unauthenticated();
    };
    if let Err(response) = refresh_manifest(&state, &staff).await {
        return response;
    }
    if !media_ready(&state) {
        return incompatible();
    }
    if !staff.role.allows("media.read") {
        return deny(
            &state,
            &staff,
            "media.read",
            "media",
            None,
            403,
            "forbidden",
            "Forbidden",
            "missing capability",
        )
        .await;
    }
    match call(
        &state,
        &staff,
        "GET",
        "/v1/media",
        Vec::new(),
        "media.read",
        None,
        Vec::new(),
    )
    .await
    {
        Ok(response) => proxy_response(response),
        Err(response) => response,
    }
}

pub(super) async fn get_media(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(staff) = load_session(&state, &headers).await else {
        return unauthenticated();
    };
    if !safe_id(&id) {
        return problem(Problem::new(
            404,
            "not_found",
            "Not found",
            "media does not exist",
        ));
    }
    if let Err(response) = refresh_manifest(&state, &staff).await {
        return response;
    }
    if !media_ready(&state) {
        return incompatible();
    }
    if !staff.role.allows("media.read") {
        return deny(
            &state,
            &staff,
            "media.read",
            &format!("media:{id}"),
            None,
            403,
            "forbidden",
            "Forbidden",
            "missing capability",
        )
        .await;
    }
    match call(
        &state,
        &staff,
        "GET",
        &format!("/v1/media/{id}"),
        Vec::new(),
        "media.read",
        None,
        Vec::new(),
    )
    .await
    {
        Ok(response) => {
            let mime = sniff_mime(&response.body);
            let ext = extension(mime);
            (
                StatusCode::from_u16(response.status).unwrap_or(StatusCode::BAD_GATEWAY),
                [
                    (header::CONTENT_TYPE, mime.to_owned()),
                    (
                        header::HeaderName::from_static("x-content-type-options"),
                        "nosniff".to_owned(),
                    ),
                    (
                        header::CONTENT_DISPOSITION,
                        format!("inline; filename=\"{id}.{ext}\""),
                    ),
                ],
                response.body,
            )
                .into_response()
        }
        Err(response) => response,
    }
}

pub(super) async fn create_media(State(state): State<AppState>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let headers = parts.headers.clone();
    let Some(staff) = load_session(&state, &headers).await else {
        return unauthenticated();
    };
    if let Err(response) = refresh_manifest(&state, &staff).await {
        return response;
    }
    if let Err(response) = guard_mutation(&state, &headers, &staff).await {
        return response;
    }
    if !media_ready(&state) {
        return incompatible();
    }
    if !staff.role.allows("media.upload") {
        return deny(
            &state,
            &staff,
            "media.upload",
            "media",
            None,
            403,
            "forbidden",
            "Forbidden",
            "missing capability",
        )
        .await;
    }
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if content_type.starts_with("multipart/") {
        return problem(Problem::new(
            415,
            "unsupported_type",
            "Unsupported type",
            "multipart uploads are rejected",
        ));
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
    let bytes = match axum::body::to_bytes(body, MAX_MEDIA_BYTES + 1).await {
        Ok(bytes) if bytes.len() > MAX_MEDIA_BYTES => {
            let _ = note(&state, &staff, idem, None, "rejected").await;
            return too_large(&state, &staff).await;
        }
        Ok(bytes) => bytes,
        Err(_) => return too_large(&state, &staff).await,
    };
    let _ = note(&state, &staff, idem, None, "received").await;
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
                    "retry the same idempotency key",
                ))
                .into_response(),
            )
                .into_response();
        }
    };
    let cleaned = run_sanitizer(&sanitizer_bin(), &bytes).await;
    drop(permit);
    let cleaned = match cleaned {
        Ok(value) => value,
        Err(SanitizeFail::Timeout) => {
            let _ = note(&state, &staff, idem, None, "rejected").await;
            let _ = record(
                &state,
                &staff.actor,
                "media.upload",
                "media",
                None,
                "sanitizer_timeout",
            )
            .await;
            return problem(Problem::new(
                504,
                "sanitizer_timeout",
                "Sanitizer timeout",
                "the sanitizer did not finish",
            ));
        }
        Err(SanitizeFail::Crashed) => {
            let _ = note(&state, &staff, idem, None, "rejected").await;
            let _ = record(
                &state,
                &staff.actor,
                "media.upload",
                "media",
                None,
                "sanitizer_crashed",
            )
            .await;
            return problem(Problem::new(
                502,
                "sanitizer_crashed",
                "Sanitizer crashed",
                "the sanitizer did not produce an image",
            ));
        }
        Err(SanitizeFail::Rejected(code)) => {
            let _ = note(&state, &staff, idem, None, "rejected").await;
            let _ = record(&state, &staff.actor, "media.upload", "media", None, code).await;
            let status = if code == "too_large" { 413 } else { 415 };
            return problem(Problem::new(
                status,
                code,
                "Rejected image",
                "the image was rejected before it was stored",
            ));
        }
    };
    let sha = content_sha256(&cleaned.bytes);
    let _ = note(&state, &staff, idem, Some(&sha), "sanitized").await;
    let path = format!(
        "/v1/media?sha={sha}&w={}&h={}",
        cleaned.width, cleaned.height
    );
    let response = match post_bytes(
        &state,
        &staff,
        &path,
        cleaned.bytes.clone(),
        &cleaned.mime,
        "media.upload",
        idem,
    )
    .await
    {
        Ok(response) => response,
        Err(response) => return response,
    };
    if !(200..300).contains(&response.status) {
        let _ = note(&state, &staff, idem, Some(&sha), "rejected").await;
        let _ = record(
            &state,
            &staff.actor,
            "media.upload",
            &format!("media:{sha}"),
            None,
            "adapter_rejected",
        )
        .await;
        return proxy_response(response);
    }
    let _ = note(&state, &staff, idem, Some(&sha), "stored").await;
    if let (Some(grid), Some(media_id)) = (
        cleaned.luma.as_deref(),
        serde_json::from_slice::<serde_json::Value>(&response.body)
            .ok()
            .and_then(|body| {
                body.get("id")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
            }),
    ) {
        let _ = note_luma(&state, &media_id, grid, cleaned.width, cleaned.height).await;
    }
    if record(
        &state,
        &staff.actor,
        "media.upload",
        &format!("media:{sha}"),
        None,
        "created",
    )
    .await
    .is_err()
    {
        return problem(Problem::new(
            503,
            "audit_unavailable",
            "Audit unavailable",
            "retry the same idempotency key",
        ));
    }
    proxy_response(response)
}

async fn post_bytes(
    state: &AppState,
    staff: &Staff,
    path: &str,
    body: Vec<u8>,
    mime: &str,
    capability: &str,
    idem: &str,
) -> Result<adapter_client::AdapterResponse, Response> {
    let actor = crate::adapter_actor(state, staff).await?;
    state
        .outbound
        .execute(adapter_client::Operation {
            method: "POST".into(),
            path_and_query: path.into(),
            body,
            actor,
            capability: capability.into(),
            idempotency_key: Some(idem.to_owned()),
            extra_headers: vec![("content-type".into(), mime.to_owned())],
        })
        .await
        .map_err(|_| {
            problem(Problem::new(
                502,
                "adapter",
                "Adapter unavailable",
                "the adapter call failed",
            ))
        })
}

pub(super) async fn archive_media(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(staff) = load_session(&state, &headers).await else {
        return unauthenticated();
    };
    if let Err(response) = refresh_manifest(&state, &staff).await {
        return response;
    }
    if let Err(response) = guard_mutation(&state, &headers, &staff).await {
        return response;
    }
    if !media_ready(&state) {
        return incompatible();
    }
    if !staff.role.allows("media.archive") {
        return deny(
            &state,
            &staff,
            "media.archive",
            &format!("media:{id}"),
            None,
            403,
            "forbidden",
            "Forbidden",
            "missing capability",
        )
        .await;
    }
    let idem = headers
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if idem.is_empty() || !safe_id(&id) {
        return problem(Problem::new(
            400,
            "invalid_payload",
            "Invalid payload",
            "archive requires an id and idempotency key",
        ));
    }
    match call(
        &state,
        &staff,
        "POST",
        &format!("/v1/media/{id}/archive"),
        Vec::new(),
        "media.archive",
        Some(idem.to_owned()),
        Vec::new(),
    )
    .await
    {
        Ok(response) => {
            let result = if (200..300).contains(&response.status) {
                "archived"
            } else {
                "adapter_error"
            };
            if record(
                &state,
                &staff.actor,
                "media.archive",
                &format!("media:{id}"),
                None,
                result,
            )
            .await
            .is_err()
            {
                return problem(Problem::new(
                    503,
                    "audit_unavailable",
                    "Audit unavailable",
                    "retry the same idempotency key",
                ));
            }
            proxy_response(response)
        }
        Err(response) => response,
    }
}

pub(super) async fn derive_media(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let Some(staff) = load_session(&state, &headers).await else {
        return unauthenticated();
    };
    if let Err(response) = refresh_manifest(&state, &staff).await {
        return response;
    }
    if let Err(response) = guard_mutation(&state, &headers, &staff).await {
        return response;
    }
    if state.manifest.lock().expect("manifest").minor < 3 {
        return incompatible();
    }
    if !staff.role.allows("media.derive") {
        return deny(
            &state,
            &staff,
            "media.derive",
            &format!("media:{id}"),
            None,
            403,
            "forbidden",
            "Forbidden",
            "missing capability",
        )
        .await;
    }
    let idem = headers
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if idem.is_empty() || !safe_id(&id) {
        return problem(Problem::new(
            400,
            "invalid_payload",
            "Invalid payload",
            "derive requires an id and idempotency key",
        ));
    }
    let parsed: serde_json::Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(_) => {
            return problem(Problem::new(
                422,
                "invalid_crop",
                "Invalid crop",
                "derivative body is not the allowlisted JSON",
            ))
        }
    };
    let Some(object) = parsed.as_object() else {
        return problem(Problem::new(
            422,
            "invalid_crop",
            "Invalid crop",
            "derivative body must be an object",
        ));
    };
    if object.keys().any(|key| key != "preset" && key != "crop") {
        return problem(Problem::new(
            422,
            "invalid_payload",
            "Invalid payload",
            "width_px and other fields are not allowlisted",
        ));
    }
    let Some(preset) = object.get("preset").and_then(|value| value.as_str()) else {
        return problem(Problem::new(
            422,
            "unknown_preset",
            "Unknown preset",
            "preset is required",
        ));
    };
    if !matches!(preset, "thumb" | "content" | "full") {
        return problem(Problem::new(
            422,
            "unknown_preset",
            "Unknown preset",
            "preset is not in the allowlist",
        ));
    }
    let crop = match object.get("crop") {
        None => (0, 0, 1_000_000, 1_000_000),
        Some(value) => match crop_ppm(value) {
            Ok(crop) => crop,
            Err(response) => return response,
        },
    };
    let master = match call(
        &state,
        &staff,
        "GET",
        &format!("/v1/media/{id}"),
        Vec::new(),
        "media.read",
        None,
        Vec::new(),
    )
    .await
    {
        Ok(response) => response,
        Err(response) => return response,
    };
    if master.status == 404 {
        let _ = record(
            &state,
            &staff.actor,
            "media.derive",
            &format!("media:{id}"),
            None,
            "adapter_error",
        )
        .await;
        return proxy_response(master);
    }
    if !(200..300).contains(&master.status) {
        let _ = record(
            &state,
            &staff.actor,
            "media.derive",
            &format!("media:{id}"),
            None,
            "adapter_error",
        )
        .await;
        return proxy_response(master);
    }
    let cleaned =
        match crate::sanitize::run_derivative(&sanitizer_bin(), &master.body, preset, crop).await {
            Ok(value) => value,
            Err(SanitizeFail::Timeout) => {
                let _ = record(
                    &state,
                    &staff.actor,
                    "media.derive",
                    &format!("media:{id}"),
                    None,
                    "sanitizer_timeout",
                )
                .await;
                return problem(Problem::new(
                    504,
                    "sanitizer_timeout",
                    "Sanitizer timeout",
                    "the transformer did not finish",
                ));
            }
            Err(SanitizeFail::Crashed) => {
                let _ = record(
                    &state,
                    &staff.actor,
                    "media.derive",
                    &format!("media:{id}"),
                    None,
                    "sanitizer_crashed",
                )
                .await;
                return problem(Problem::new(
                    502,
                    "sanitizer_crashed",
                    "Sanitizer crashed",
                    "the transformer did not produce an image",
                ));
            }
            Err(SanitizeFail::Rejected(code)) => {
                let _ = record(
                    &state,
                    &staff.actor,
                    "media.derive",
                    &format!("media:{id}"),
                    None,
                    code,
                )
                .await;
                return problem(Problem::new(
                    422,
                    code,
                    "Rejected derivative",
                    "the derivative was rejected before it was stored",
                ));
            }
        };
    let path = format!(
        "/v1/media/{id}/derivatives?preset={preset}&cx={}&cy={}&cw={}&ch={}&w={}&h={}",
        crop.0, crop.1, crop.2, crop.3, cleaned.width, cleaned.height
    );
    let full_frame = crop == (0, 0, 1_000_000, 1_000_000);
    let measured = cleaned.luma.clone().filter(|_| full_frame);
    let (luma_w, luma_h) = (cleaned.width, cleaned.height);
    let response = match post_bytes(
        &state,
        &staff,
        &path,
        cleaned.bytes,
        &cleaned.mime,
        "media.derive",
        idem,
    )
    .await
    {
        Ok(response) => response,
        Err(response) => return response,
    };
    let result = if (200..300).contains(&response.status) {
        "created"
    } else {
        "adapter_error"
    };
    // A picture stored before brightness was measured (pre-0015) already has its full-frame derivative:
    // the adapter answers 409, the grid measured from the same original is still the right one.
    let exists = response.status == 409;
    // The journal asks to measure a picture whose full-frame derivative may exist already
    // (`x-ua-measure: 1`): that is an idempotent success, not a refusal in the console (R4 m-2).
    let measure_only = headers
        .get("x-ua-measure")
        .and_then(|value| value.to_str().ok())
        == Some("1");
    if let (Some(grid), true) = (measured.as_deref(), result == "created" || exists) {
        let _ = note_luma(&state, &id, grid, luma_w, luma_h).await;
    }
    let _ = note_derive(
        &state,
        &staff,
        idem,
        &id,
        preset,
        &format!("{},{},{},{}", crop.0, crop.1, crop.2, crop.3),
        result,
    )
    .await;
    if record(
        &state,
        &staff.actor,
        "media.derive",
        &format!("media:{id}"),
        None,
        result,
    )
    .await
    .is_err()
    {
        return problem(Problem::new(
            503,
            "audit_unavailable",
            "Audit unavailable",
            "retry the same idempotency key",
        ));
    }
    if exists && measure_only && full_frame && measured.is_some() {
        return (
            StatusCode::OK,
            axum::Json(serde_json::json!({"id": id, "preset": preset, "width": luma_w, "height": luma_h, "existing": true, "measured": true})),
        )
            .into_response();
    }
    proxy_response(response)
}

fn crop_ppm(value: &serde_json::Value) -> Result<(u32, u32, u32, u32), Response> {
    let Some(object) = value.as_object() else {
        return Err(problem(Problem::new(
            422,
            "invalid_crop",
            "Invalid crop",
            "crop must be an object",
        )));
    };
    if object
        .keys()
        .any(|key| !matches!(key.as_str(), "x" | "y" | "w" | "h"))
    {
        return Err(problem(Problem::new(
            422,
            "invalid_crop",
            "Invalid crop",
            "crop has an unknown field",
        )));
    }
    let mut ppm = [0u32; 4];
    for (index, name) in ["x", "y", "w", "h"].into_iter().enumerate() {
        let Some(number) = object.get(name).and_then(|item| item.as_f64()) else {
            return Err(problem(Problem::new(
                422,
                "invalid_crop",
                "Invalid crop",
                "crop fields must be finite numbers",
            )));
        };
        if !number.is_finite() || !(0.0..=1.0).contains(&number) {
            return Err(problem(Problem::new(
                422,
                "invalid_crop",
                "Invalid crop",
                "crop is outside 0..1",
            )));
        }
        ppm[index] = (number * 1_000_000.0).round() as u32;
    }
    if ppm[2] == 0 || ppm[3] == 0 || ppm[0] + ppm[2] > 1_000_000 || ppm[1] + ppm[3] > 1_000_000 {
        return Err(problem(Problem::new(
            422,
            "invalid_crop",
            "Invalid crop",
            "crop is empty or outside the unit square",
        )));
    }
    Ok((ppm[0], ppm[1], ppm[2], ppm[3]))
}

/// Brightness grid of a stored picture (journal legibility guard). The newest measurement wins.
pub(crate) async fn note_luma(
    state: &AppState,
    media_id: &str,
    grid: &str,
    width: u32,
    height: u32,
) -> Result<(), ()> {
    sqlx::query(
        "INSERT INTO media_luma (media_id, grid, width, height, measured_at) VALUES ($1,$2,$3,$4,$5)
         ON CONFLICT (media_id) DO UPDATE SET grid = EXCLUDED.grid, width = EXCLUDED.width, height = EXCLUDED.height, measured_at = EXCLUDED.measured_at",
    )
    .bind(media_id)
    .bind(grid)
    .bind(width as i32)
    .bind(height as i32)
    .bind(super::now_millis())
    .execute(&state.pool)
    .await
    .map(|_| ())
    .map_err(|_| ())
}

async fn note_derive(
    state: &AppState,
    staff: &Staff,
    idem: &str,
    media_id: &str,
    preset: &str,
    crop: &str,
    step: &str,
) -> Result<(), ()> {
    sqlx::query(
        "INSERT INTO media_derives (id, idem_key, media_id, preset, crop, sha256, state, actor, created_at) VALUES ($1,$2,$3,$4,$5,NULL,$6,$7,$8)
         ON CONFLICT (idem_key) DO UPDATE SET state = EXCLUDED.state",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(idem)
    .bind(media_id)
    .bind(preset)
    .bind(crop)
    .bind(step)
    .bind(&staff.actor)
    .bind(super::now_millis())
    .execute(&state.pool)
    .await
    .map(|_| ())
    .map_err(|_| ())
}

fn media_ready(state: &AppState) -> bool {
    state.manifest.lock().expect("manifest").minor >= 2
}

fn unauthenticated() -> Response {
    problem(Problem::new(
        401,
        "unauthenticated",
        "Unauthenticated",
        "no staff session",
    ))
}

fn incompatible() -> Response {
    problem(Problem::new(
        409,
        "incompatible_adapter",
        "Adapter incompatible",
        "this adapter does not provide media",
    ))
}

async fn too_large(state: &AppState, staff: &Staff) -> Response {
    let _ = record(
        state,
        &staff.actor,
        "media.upload",
        "media",
        None,
        "too_large",
    )
    .await;
    problem(Problem::new(
        413,
        "too_large",
        "Too large",
        "media body exceeds 10MiB",
    ))
}

async fn note(
    state: &AppState,
    staff: &Staff,
    idem: &str,
    sha: Option<&str>,
    step: &str,
) -> Result<(), ()> {
    sqlx::query(
        "INSERT INTO media_uploads (id, idem_key, sha256, state, actor, created_at) VALUES ($1,$2,$3,$4,$5,$6)
         ON CONFLICT (idem_key) DO UPDATE SET sha256 = COALESCE(EXCLUDED.sha256, media_uploads.sha256), state = EXCLUDED.state",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(idem)
    .bind(sha)
    .bind(step)
    .bind(&staff.actor)
    .bind(super::now_millis())
    .execute(&state.pool)
    .await
    .map(|_| ())
    .map_err(|_| ())
}

fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
}

fn sniff_mime(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        "image/gif"
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        "image/jpeg"
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else {
        "application/octet-stream"
    }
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
