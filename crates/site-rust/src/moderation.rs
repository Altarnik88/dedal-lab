use super::{
    commit_idempotent, content_sha256, guard, hold_idempotency, idempotency_key,
    idempotency_unavailable, json_ok, problem, protocol_minor, read_body, App, Hold,
};
use adapter_protocol::Problem;
use axum::extract::{Path, Request, State};
use axum::http::{header, StatusCode};
use axum::response::Response;
use hmac::{Hmac, Mac};
use serde_json::{json, Map, Value};
use sha2::Sha256;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

const FORM_SCOPE: &str = "moderation-form";
const MAX_TOKEN_AGE_MS: i64 = 900_000;

const REASONS: [&str; 5] = ["spam", "abuse", "off_topic", "duplicate", "other"];
const STOPWORDS: [&str; 2] = ["buy-now", "casino-link"];
const MIN_FILL_MS: i64 = 3000;

pub(super) async fn list_items(State(state): State<App>, request: Request) -> Response {
    let (request, bytes) = read_body(request).await;
    let (method, path, headers) = super::parts_of(&request);
    let claims = match guard(&state, &method, &path, &headers, &bytes, "moderation.read").await {
        Ok(claims) => claims,
        Err(response) => return response,
    };
    if protocol_minor(&state.protocol) < 5 {
        return incompatible(&state, &claims).await;
    }
    let status = request
        .uri()
        .query()
        .and_then(|query| {
            query.split('&').find_map(|pair| {
                let (key, value) = pair.split_once('=')?;
                (key == "status").then_some(value.to_owned())
            })
        })
        .unwrap_or_else(|| "pending".into());
    if status != "pending"
        && status != "approved"
        && status != "rejected"
        && status != "hidden"
        && status != "all"
    {
        return problem(Problem::new(
            422,
            "invalid_payload",
            "Invalid payload",
            "status filter is not allowed",
        ));
    }
    let rows = if status == "all" {
        sqlx::query_as::<_, ItemRow>("SELECT id, author, body, status, revision, reason_code, note, decided_by FROM moderation_items ORDER BY id")
            .fetch_all(&state.pool).await
    } else {
        sqlx::query_as::<_, ItemRow>("SELECT id, author, body, status, revision, reason_code, note, decided_by FROM moderation_items WHERE status = $1 ORDER BY id")
            .bind(status).fetch_all(&state.pool).await
    };
    let Ok(rows) = rows else {
        return idempotency_unavailable();
    };
    json_ok(
        StatusCode::OK,
        json!({"items": rows.iter().map(item_json).collect::<Vec<_>>()}),
    )
}

pub(super) async fn get_item(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let (request, bytes) = read_body(request).await;
    let (method, path, headers) = super::parts_of(&request);
    let claims = match guard(&state, &method, &path, &headers, &bytes, "moderation.read").await {
        Ok(claims) => claims,
        Err(response) => return response,
    };
    if protocol_minor(&state.protocol) < 5 {
        return incompatible(&state, &claims).await;
    }
    match load_item(&state, &id).await {
        Ok(Some(row)) => json_ok(StatusCode::OK, item_json(&row)),
        Ok(None) => problem(Problem::new(
            404,
            "not_found",
            "Not found",
            "moderation item does not exist",
        )),
        Err(()) => idempotency_unavailable(),
    }
}

pub(super) async fn get_public(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let (request, bytes) = read_body(request).await;
    let (method, path, headers) = super::parts_of(&request);
    let claims = match guard(&state, &method, &path, &headers, &bytes, "moderation.read").await {
        Ok(claims) => claims,
        Err(response) => return response,
    };
    if protocol_minor(&state.protocol) < 5 {
        return incompatible(&state, &claims).await;
    }
    match load_item(&state, &id).await {
        Ok(Some(row)) if row.status == "approved" => json_ok(
            StatusCode::OK,
            json!({"id": row.id, "author": row.author, "body": row.body, "status": row.status}),
        ),
        Ok(Some(_)) | Ok(None) => problem(Problem::new(
            404,
            "not_visible",
            "Not visible",
            "the item is not public",
        )),
        Err(()) => idempotency_unavailable(),
    }
}

pub(super) async fn issue_form_token(State(state): State<App>, request: Request) -> Response {
    let (request, bytes) = read_body(request).await;
    let (method, path, headers) = super::parts_of(&request);
    let claims = match guard(
        &state,
        &method,
        &path,
        &headers,
        &bytes,
        "moderation.submit",
    )
    .await
    {
        Ok(claims) => claims,
        Err(response) => return response,
    };
    if protocol_minor(&state.protocol) < 5 {
        return incompatible(&state, &claims).await;
    }
    let Some(secret) = state.keys.first().map(|key| key.secret.clone()) else {
        return idempotency_unavailable();
    };
    let nonce = Uuid::new_v4().simple().to_string();
    let token = moderation_form_token(&secret, now_ms(), &nonce);
    json_ok(StatusCode::OK, json!({ "token": token }))
}

pub(super) async fn submit_item(State(state): State<App>, request: Request) -> Response {
    let (request, bytes) = read_body(request).await;
    let (method, path, headers) = super::parts_of(&request);
    let claims = match guard(
        &state,
        &method,
        &path,
        &headers,
        &bytes,
        "moderation.submit",
    )
    .await
    {
        Ok(claims) => claims,
        Err(response) => return response,
    };
    if protocol_minor(&state.protocol) < 5 {
        return incompatible(&state, &claims).await;
    }
    if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
        if json_has_forbidden_control(&value) {
            return super::deny(
                &state,
                &claims,
                "moderation",
                None,
                422,
                "invalid_payload",
                "Invalid payload",
                "control characters are not allowed",
            )
            .await;
        }
    }
    let key = match idempotency_key(&headers) {
        Some(key) => key,
        None => {
            return super::deny(
                &state,
                &claims,
                "moderation",
                None,
                400,
                "idempotency_required",
                "Idempotency key required",
                "Idempotency-Key is required",
            )
            .await
        }
    };
    let hash = content_sha256(&bytes);
    let mut tx = match hold_idempotency(&state, &claims, "POST", &path, &key, &hash).await {
        Hold::Replay(response) => return response,
        Hold::Mismatch => {
            return super::deny(
                &state,
                &claims,
                "moderation",
                None,
                409,
                "idempotency_mismatch",
                "Idempotency mismatch",
                "key was reused with a different body",
            )
            .await
        }
        Hold::Unavailable => return idempotency_unavailable(),
        Hold::Ready(tx) => tx,
    };
    let parsed = serde_json::from_slice::<Value>(&bytes).ok();
    let object = parsed.as_ref().and_then(Value::as_object);
    if headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        != Some("application/json")
        || object.is_none()
    {
        return stored_problem(
            tx,
            &claims,
            &path,
            &key,
            422,
            "invalid_payload",
            "Invalid payload",
            "content type must be application/json and the body an object",
            "moderation",
            None,
        )
        .await;
    }
    let object = object.unwrap();
    if let Some(code) = signal_error(object, &state.captcha) {
        let status = if code == "rate_limited" { 429 } else { 422 };
        return stored_problem(
            tx,
            &claims,
            &path,
            &key,
            status,
            code,
            "Rejected submit",
            "the submit signal refused the item",
            "moderation",
            None,
        )
        .await;
    }
    let author = text(object, "author");
    let body = text(object, "body");
    let client_key = text(object, "client_key");
    let Some(secret) = state.keys.first().map(|key| key.secret.clone()) else {
        return idempotency_unavailable();
    };
    let nonce = match form_nonce(
        &secret,
        object
            .get("form_token")
            .and_then(Value::as_str)
            .unwrap_or(""),
        now_ms(),
    ) {
        Ok(nonce) => nonce,
        Err(()) => {
            return stored_problem(
                tx,
                &claims,
                &path,
                &key,
                422,
                "time_trap",
                "Time trap",
                "the form token is missing, forged, expired, reused, or not old enough",
                "moderation",
                None,
            )
            .await
        }
    };
    if let Some(gate) = &state.submit_gate {
        gate.wait().await;
    }
    let consumed = sqlx::query(
        "INSERT INTO moderation_form_nonces (nonce) VALUES ($1) ON CONFLICT DO NOTHING",
    )
    .bind(&nonce)
    .execute(&mut *tx)
    .await;
    let Ok(consumed) = consumed else {
        return idempotency_unavailable();
    };
    if consumed.rows_affected() == 0 {
        return stored_problem(
            tx,
            &claims,
            &path,
            &key,
            422,
            "time_trap",
            "Time trap",
            "the form token was already used",
            "moderation",
            None,
        )
        .await;
    }
    let bucket = format!("{}:{}", claims.actor, client_key);
    let actor_bucket = format!("actor-total:{}", claims.actor);
    let quota = sqlx::query(
        "INSERT INTO moderation_quota (bucket, successes) VALUES ($1, 0) ON CONFLICT DO NOTHING",
    )
    .bind(&bucket)
    .execute(&mut *tx)
    .await;
    if quota.is_err() {
        return idempotency_unavailable();
    }
    let current = sqlx::query_as::<_, (i64,)>(
        "SELECT successes FROM moderation_quota WHERE bucket = $1 FOR UPDATE",
    )
    .bind(&bucket)
    .fetch_one(&mut *tx)
    .await;
    let Ok((successes,)) = current else {
        return idempotency_unavailable();
    };
    if successes >= state.rate_limit as i64 {
        let body = Problem::new(
            429,
            "rate_limited",
            "Rate limited",
            "this actor and client key are over the submit limit",
        )
        .to_json();
        if commit_idempotent(
            tx,
            &claims,
            "POST",
            &path,
            &key,
            StatusCode::TOO_MANY_REQUESTS,
            &body,
            "moderation.submit",
            "moderation",
            None,
            "rate_limited",
        )
        .await
        .is_err()
        {
            return idempotency_unavailable();
        }
        return problem(Problem::new(
            429,
            "rate_limited",
            "Rate limited",
            "this actor and client key are over the submit limit",
        ));
    }
    let actor_quota = sqlx::query(
        "INSERT INTO moderation_quota (bucket, successes) VALUES ($1, 0) ON CONFLICT DO NOTHING",
    )
    .bind(&actor_bucket)
    .execute(&mut *tx)
    .await;
    if actor_quota.is_err() {
        return idempotency_unavailable();
    }
    let actor_current = sqlx::query_as::<_, (i64,)>(
        "SELECT successes FROM moderation_quota WHERE bucket = $1 FOR UPDATE",
    )
    .bind(&actor_bucket)
    .fetch_one(&mut *tx)
    .await;
    let Ok((actor_successes,)) = actor_current else {
        return idempotency_unavailable();
    };
    if actor_successes >= actor_ceiling(state.rate_limit) {
        let body = Problem::new(
            429,
            "rate_limited",
            "Rate limited",
            "this actor is over the coarse submit limit",
        )
        .to_json();
        if commit_idempotent(
            tx,
            &claims,
            "POST",
            &path,
            &key,
            StatusCode::TOO_MANY_REQUESTS,
            &body,
            "moderation.submit",
            "moderation",
            None,
            "rate_limited",
        )
        .await
        .is_err()
        {
            return idempotency_unavailable();
        }
        return problem(Problem::new(
            429,
            "rate_limited",
            "Rate limited",
            "this actor is over the coarse submit limit",
        ));
    }
    let id = Uuid::new_v4().to_string();
    let inserted = sqlx::query("INSERT INTO moderation_items (id, author, body, status, revision, reason_code, note, decided_by) VALUES ($1,$2,$3,'pending',1,NULL,NULL,NULL)")
        .bind(&id).bind(&author).bind(&body).execute(&mut *tx).await;
    if inserted.is_err() {
        return idempotency_unavailable();
    }
    let bumped = sqlx::query(
        "UPDATE moderation_quota SET successes = successes + 1 WHERE bucket = $1 OR bucket = $2",
    )
    .bind(&bucket)
    .bind(&actor_bucket)
    .execute(&mut *tx)
    .await;
    if bumped.is_err() {
        return idempotency_unavailable();
    }
    let stored = json!({"id": id, "author": author, "body": body, "status": "pending", "revision": 1, "reason_code": null, "note": null, "decided_by": null});
    if commit_idempotent(
        tx,
        &claims,
        "POST",
        &path,
        &key,
        StatusCode::CREATED,
        &stored,
        "moderation.submit",
        &format!("moderation:{id}"),
        Some(1),
        "created",
    )
    .await
    .is_err()
    {
        return idempotency_unavailable();
    }
    json_ok(StatusCode::CREATED, stored)
}

pub(super) async fn decide_item(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let (request, bytes) = read_body(request).await;
    let (method, path, headers) = super::parts_of(&request);
    let claims = match guard(
        &state,
        &method,
        &path,
        &headers,
        &bytes,
        "moderation.decide",
    )
    .await
    {
        Ok(claims) => claims,
        Err(response) => return response,
    };
    if protocol_minor(&state.protocol) < 5 {
        return incompatible(&state, &claims).await;
    }
    let key = match idempotency_key(&headers) {
        Some(key) => key,
        None => {
            return super::deny(
                &state,
                &claims,
                &format!("moderation:{id}"),
                None,
                400,
                "idempotency_required",
                "Idempotency key required",
                "Idempotency-Key is required",
            )
            .await
        }
    };
    let hash = content_sha256(&bytes);
    let mut tx = match hold_idempotency(&state, &claims, "POST", &path, &key, &hash).await {
        Hold::Replay(response) => return response,
        Hold::Mismatch => {
            return super::deny(
                &state,
                &claims,
                &format!("moderation:{id}"),
                None,
                409,
                "idempotency_mismatch",
                "Idempotency mismatch",
                "key was reused with a different body",
            )
            .await
        }
        Hold::Unavailable => return idempotency_unavailable(),
        Hold::Ready(tx) => tx,
    };
    let parsed = serde_json::from_slice::<Value>(&bytes).ok();
    let Some(object) = parsed.as_ref().and_then(Value::as_object) else {
        return stored_problem(
            tx,
            &claims,
            &path,
            &key,
            422,
            "invalid_payload",
            "Invalid payload",
            "body was not an object",
            &format!("moderation:{id}"),
            None,
        )
        .await;
    };
    let expected = object
        .get("expected_revision")
        .and_then(Value::as_i64)
        .unwrap_or(-1);
    let resource = format!("moderation:{id}");
    if object.keys().any(|key| {
        !matches!(
            key.as_str(),
            "expected_revision" | "action" | "reason_code" | "note"
        )
    }) {
        return stored_problem(
            tx,
            &claims,
            &path,
            &key,
            422,
            "invalid_payload",
            "Invalid payload",
            "decide has an unknown field",
            &resource,
            None,
        )
        .await;
    }
    let action = text(object, "action");
    let reason = text(object, "reason_code");
    if !matches!(action.as_str(), "approve" | "reject" | "hide") {
        return stored_problem(
            tx,
            &claims,
            &path,
            &key,
            422,
            "invalid_payload",
            "Invalid payload",
            "action is not approve, reject, or hide",
            &resource,
            Some(expected),
        )
        .await;
    }
    if !REASONS.contains(&reason.as_str()) {
        return stored_problem(
            tx,
            &claims,
            &path,
            &key,
            422,
            "unknown_reason",
            "Unknown reason",
            "reason_code is not in the allowlist",
            &resource,
            Some(expected),
        )
        .await;
    }
    let note = object
        .get("note")
        .and_then(Value::as_str)
        .map(str::to_owned);
    if note
        .as_ref()
        .is_some_and(|value| value.chars().count() > 200)
    {
        return stored_problem(
            tx,
            &claims,
            &path,
            &key,
            422,
            "invalid_payload",
            "Invalid payload",
            "note is too long",
            &resource,
            Some(expected),
        )
        .await;
    }
    if let Some(gate) = &state.decide_gate {
        gate.wait().await;
    }
    let status = match action.as_str() {
        "approve" => "approved",
        "reject" => "rejected",
        _ => "hidden",
    };
    let updated = sqlx::query_as::<_, ItemRow>(
        "UPDATE moderation_items SET status = $1, revision = revision + 1, reason_code = $2, note = $3, decided_by = $4 WHERE id = $5 AND revision = $6 AND status = 'pending' RETURNING id, author, body, status, revision, reason_code, note, decided_by",
    )
    .bind(status).bind(&reason).bind(&note).bind(&claims.actor).bind(&id).bind(expected)
    .fetch_optional(&mut *tx).await;
    let Ok(updated) = updated else {
        return idempotency_unavailable();
    };
    let Some(row) = updated else {
        drop(tx);
        return super::deny(
            &state,
            &claims,
            &format!("moderation:{id}"),
            Some(expected),
            409,
            "already_decided",
            "Already decided",
            "the item is not pending at that revision",
        )
        .await;
    };
    let stored = item_json(&row);
    if commit_idempotent(
        tx,
        &claims,
        "POST",
        &path,
        &key,
        StatusCode::OK,
        &stored,
        "moderation.decide",
        &format!("moderation:{id}"),
        Some(row.revision),
        status,
    )
    .await
    .is_err()
    {
        return idempotency_unavailable();
    }
    json_ok(StatusCode::OK, stored)
}

fn signal_error(object: &Map<String, Value>, captcha: &str) -> Option<&'static str> {
    if object.keys().any(|key| {
        !matches!(
            key.as_str(),
            "author"
                | "body"
                | "filled_ms"
                | "company_website"
                | "captcha_token"
                | "client_key"
                | "form_token"
        )
    }) {
        return Some("invalid_payload");
    }
    let author = text(object, "author");
    let body = text(object, "body");
    let client_key = text(object, "client_key");
    if !author_ok(&author)
        || body.is_empty()
        || body.chars().count() > 2000
        || !client_key.starts_with("ip-fixture-")
        || client_key.len() > 32
    {
        return Some("invalid_payload");
    }
    if object
        .get("company_website")
        .is_some_and(|value| value.as_str() != Some(""))
    {
        return Some("honeypot_triggered");
    }
    let folded = fold_for_stopword(&body);
    if STOPWORDS
        .iter()
        .any(|word| folded.contains(&fold_for_stopword(word)))
    {
        return Some("stopword_hit");
    }
    match captcha {
        "disabled" => None,
        "pass" => match object.get("captcha_token").and_then(Value::as_str) {
            Some("stub-pass") => None,
            Some(_) => Some("captcha_failed"),
            None => Some("captcha_required"),
        },
        _ => Some("captcha_failed"),
    }
}

fn author_ok(author: &str) -> bool {
    !author.is_empty()
        && author.len() <= 32
        && author
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
        && !author.contains('@')
        && author.chars().filter(|ch| ch.is_ascii_digit()).count() < 8
}

fn text(object: &Map<String, Value>, key: &str) -> String {
    object
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}

#[derive(sqlx::FromRow)]
struct ItemRow {
    id: String,
    author: String,
    body: String,
    status: String,
    revision: i64,
    reason_code: Option<String>,
    note: Option<String>,
    decided_by: Option<String>,
}

fn item_json(row: &ItemRow) -> Value {
    json!({
        "id": row.id,
        "author": row.author,
        "body": row.body,
        "status": row.status,
        "revision": row.revision,
        "reason_code": row.reason_code,
        "note": row.note,
        "decided_by": row.decided_by,
    })
}

async fn load_item(state: &App, id: &str) -> Result<Option<ItemRow>, ()> {
    sqlx::query_as::<_, ItemRow>("SELECT id, author, body, status, revision, reason_code, note, decided_by FROM moderation_items WHERE id = $1")
        .bind(id).fetch_optional(&state.pool).await.map_err(|_| ())
}

async fn incompatible(state: &App, claims: &super::Claims) -> Response {
    super::deny(
        state,
        claims,
        "moderation",
        None,
        409,
        "incompatible_adapter",
        "Adapter incompatible",
        "this adapter does not serve moderation",
    )
    .await
}

async fn stored_problem(
    tx: sqlx::Transaction<'static, sqlx::Postgres>,
    claims: &super::Claims,
    path: &str,
    key: &str,
    status: u16,
    code: &'static str,
    title: &'static str,
    detail: &'static str,
    resource: &str,
    revision: Option<i64>,
) -> Response {
    let value = Problem::new(status, code, title, detail);
    let body = value.to_json();
    let http = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST);
    if commit_idempotent(
        tx,
        claims,
        "POST",
        path,
        key,
        http,
        &body,
        &claims.capability,
        resource,
        revision,
        code,
    )
    .await
    .is_err()
    {
        return idempotency_unavailable();
    }
    problem(value)
}

pub fn moderation_form_token(secret: &[u8], issued_at_ms: i64, nonce: &str) -> String {
    let payload = format!("{FORM_SCOPE}.{issued_at_ms}.{nonce}");
    let mut mac = HmacSha256::new_from_slice(secret).expect("form token key");
    mac.update(payload.as_bytes());
    let hex = mac
        .finalize()
        .into_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("{payload}.{hex}")
}

fn form_nonce(secret: &[u8], token: &str, now: i64) -> Result<String, ()> {
    let Some((payload, mac_hex)) = token.rsplit_once('.') else {
        return Err(());
    };
    let mut parts = payload.split('.');
    let (Some(scope), Some(issued_raw), Some(nonce)) = (parts.next(), parts.next(), parts.next())
    else {
        return Err(());
    };
    if parts.next().is_some()
        || scope != FORM_SCOPE
        || issued_raw.is_empty()
        || !issued_raw.bytes().all(|byte| byte.is_ascii_digit())
        || nonce.len() != 32
        || !nonce
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return Err(());
    }
    let issued = issued_raw.parse::<i64>().map_err(|_| ())?;
    let expected = decode_hex(mac_hex).ok_or(())?;
    let mut mac = HmacSha256::new_from_slice(secret).map_err(|_| ())?;
    mac.update(payload.as_bytes());
    mac.verify_slice(&expected).map_err(|_| ())?;
    let elapsed = now.checked_sub(issued).ok_or(())?;
    if !(MIN_FILL_MS..=MAX_TOKEN_AGE_MS).contains(&elapsed) {
        return Err(());
    }
    Ok(nonce.to_owned())
}

fn decode_hex(text: &str) -> Option<Vec<u8>> {
    if text.len() != 64
        || !text
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).ok())
        .collect()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

fn actor_ceiling(rate_limit: usize) -> i64 {
    rate_limit.saturating_mul(4).max(rate_limit) as i64
}

#[derive(serde::Deserialize)]
struct FoldFile {
    default_ignorable: Vec<(u32, u32)>,
    format: Vec<(u32, u32)>,
    nonspacing_mark: Vec<(u32, u32)>,
    whitespace: Vec<(u32, u32)>,
    hangul_fillers: Vec<u32>,
    dashes: Vec<u32>,
    confusable_to_latin: Vec<ConfusableEntry>,
}

#[derive(serde::Deserialize)]
struct ConfusableEntry {
    from: String,
    to: String,
}

struct FoldRules {
    early: Vec<(u32, u32)>,
    marks: Vec<(u32, u32)>,
    whitespace: Vec<(u32, u32)>,
    dashes: Vec<u32>,
    map: std::collections::BTreeMap<char, char>,
}

fn fold_rules() -> &'static FoldRules {
    static RULES: OnceLock<FoldRules> = OnceLock::new();
    RULES.get_or_init(|| {
        let file: FoldFile = serde_json::from_str(include_str!(
            "../../../fixtures/moderation/fold-classes.json"
        ))
        .expect("shared fold classes");
        let mut early = file.default_ignorable;
        early.extend(file.format);
        early.extend(file.hangul_fillers.into_iter().map(|cp| (cp, cp)));
        early.sort_unstable();
        early = coalesce(early);
        let mut map = std::collections::BTreeMap::new();
        for ConfusableEntry { from, to } in file.confusable_to_latin {
            let mut from_chars = from.chars();
            let mut to_chars = to.chars();
            let (Some(from_ch), Some(to_ch)) = (from_chars.next(), to_chars.next()) else {
                continue;
            };
            if from_chars.next().is_none() && to_chars.next().is_none() {
                map.insert(from_ch, to_ch);
            }
        }
        let mut dashes = file.dashes;
        dashes.sort_unstable();
        FoldRules {
            early,
            marks: file.nonspacing_mark,
            whitespace: file.whitespace,
            dashes,
            map,
        }
    })
}

fn coalesce(mut ranges: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    ranges.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (start, end) in ranges {
        if let Some(last) = out.last_mut() {
            if start <= last.1.saturating_add(1) {
                last.1 = last.1.max(end);
                continue;
            }
        }
        out.push((start, end));
    }
    out
}

fn in_ranges(ranges: &[(u32, u32)], cp: u32) -> bool {
    ranges
        .binary_search_by(|range| {
            if cp < range.0 {
                std::cmp::Ordering::Greater
            } else if cp > range.1 {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

fn fold_for_stopword(body: &str) -> String {
    let rules = fold_rules();
    let nfkc: String = body.nfkc().collect();
    let mut stripped = String::with_capacity(nfkc.len());
    for ch in nfkc.chars() {
        if !in_ranges(&rules.early, u32::from(ch)) {
            stripped.push(ch);
        }
    }
    let nfkd: String = stripped.nfkd().collect();
    let mut folded = String::new();
    for ch in nfkd.chars() {
        let cp = u32::from(ch);
        if in_ranges(&rules.early, cp)
            || in_ranges(&rules.marks, cp)
            || in_ranges(&rules.whitespace, cp)
            || rules.dashes.binary_search(&cp).is_ok()
        {
            continue;
        }
        if let Some(latin) = rules.map.get(&ch) {
            folded.push(*latin);
            continue;
        }
        for lower in ch.to_lowercase() {
            let mapped = rules.map.get(&lower).copied().unwrap_or(lower);
            folded.push(mapped);
        }
    }
    folded
}

fn forbidden_control(ch: char) -> bool {
    let cp = u32::from(ch);
    cp == 0x7f || (cp < 0x20 && cp != 0x09 && cp != 0x0a && cp != 0x0d)
}

fn json_has_forbidden_control(value: &Value) -> bool {
    match value {
        Value::String(text) => text.chars().any(forbidden_control),
        Value::Array(items) => items.iter().any(json_has_forbidden_control),
        Value::Object(map) => map.values().any(json_has_forbidden_control),
        _ => false,
    }
}

#[cfg(test)]
mod fold_tests {
    use super::*;
    use unicode_properties::general_category::GeneralCategory;
    use unicode_properties::UnicodeGeneralCategory;

    #[test]
    fn shared_vectors_and_format_class_match_the_fixture() {
        let doc: Value = serde_json::from_str(include_str!(
            "../../../fixtures/moderation/fold-classes.json"
        ))
        .unwrap();
        let rules = fold_rules();
        for cp in 0..=0x10FFFF {
            let Some(ch) = char::from_u32(cp) else {
                continue;
            };
            if ch.general_category() == GeneralCategory::Format {
                assert!(
                    in_ranges(&rules.early, cp),
                    "format U+{cp:04X} is not in the shared fold table"
                );
            }
        }
        for case in doc["cases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let body = case["body"].as_str().unwrap();
            let expect = case["expect"].as_str().unwrap();
            let folded = fold_for_stopword(body);
            let hit = STOPWORDS
                .iter()
                .any(|word| folded.contains(&fold_for_stopword(word)));
            match expect {
                "stopword_hit" => assert!(hit, "{name} folded to {folded}"),
                "created" => assert!(!hit, "{name} folded to {folded}"),
                "invalid_payload" => assert!(body.chars().any(forbidden_control), "{name}"),
                other => panic!("{name} unexpected {other}"),
            }
        }
    }
}
