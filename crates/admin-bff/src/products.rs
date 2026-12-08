//! Catalog proxy. The BFF does not store card values. Audit records the actor,
//! capability, sku or publication id, and the result, never a price.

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
use serde_json::{json, Value};

const SENSITIVE: &[&str] = &[
    "catalog.publish",
    "catalog.price",
    "catalog.unlock",
    "catalog.rollback",
];

pub async fn missing() -> Response {
    not_found()
}

pub async fn fields(State(state): State<AppState>, headers: HeaderMap) -> Response {
    forward(
        &state,
        &headers,
        "GET",
        "/v1/catalog/fields".into(),
        Vec::new(),
        None,
    )
    .await
}

pub async fn items(State(state): State<AppState>, request: Request) -> Response {
    let path = with_query("/v1/catalog/items", request.uri().query());
    forward(&state, request.headers(), "GET", path, Vec::new(), None).await
}

pub async fn item(
    State(state): State<AppState>,
    Path(sku): Path<String>,
    headers: HeaderMap,
) -> Response {
    forward(
        &state,
        &headers,
        "GET",
        format!("/v1/catalog/items/{sku}"),
        Vec::new(),
        Some(sku),
    )
    .await
}

pub async fn draft(
    State(state): State<AppState>,
    Path(sku): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    forward(
        &state,
        &headers,
        "PUT",
        format!("/v1/catalog/items/{sku}/draft"),
        body.to_vec(),
        Some(sku),
    )
    .await
}

pub async fn preview(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    forward(
        &state,
        &headers,
        "GET",
        format!("/v1/catalog/drafts/{id}/preview"),
        Vec::new(),
        None,
    )
    .await
}

pub async fn delete_draft(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    forward(
        &state,
        &headers,
        "DELETE",
        format!("/v1/catalog/drafts/{id}"),
        Vec::new(),
        None,
    )
    .await
}

pub async fn publications(State(state): State<AppState>, request: Request) -> Response {
    let path = with_query("/v1/catalog/publications", request.uri().query());
    forward(&state, request.headers(), "GET", path, Vec::new(), None).await
}

pub async fn publication(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    forward(
        &state,
        &headers,
        "GET",
        format!("/v1/catalog/publications/{id}"),
        Vec::new(),
        None,
    )
    .await
}

pub async fn create_publication(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    forward(
        &state,
        &headers,
        "POST",
        "/v1/catalog/publications".into(),
        body.to_vec(),
        None,
    )
    .await
}

pub async fn rollback(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    forward(
        &state,
        &headers,
        "POST",
        format!("/v1/catalog/publications/{id}/rollback"),
        body.to_vec(),
        None,
    )
    .await
}

pub async fn changes(State(state): State<AppState>, request: Request) -> Response {
    let path = with_query("/v1/catalog/changes", request.uri().query());
    let markdown = path.contains("format=md");
    forward_maybe_markdown(&state, request.headers(), "GET", path, Vec::new(), markdown).await
}

pub async fn drift(State(state): State<AppState>, headers: HeaderMap) -> Response {
    forward(
        &state,
        &headers,
        "GET",
        "/v1/catalog/drift".into(),
        Vec::new(),
        None,
    )
    .await
}

async fn forward(
    state: &AppState,
    headers: &HeaderMap,
    method: &str,
    path: String,
    body: Vec<u8>,
    _sku: Option<String>,
) -> Response {
    match dispatch(state, headers, method, path, body, false).await {
        Ok(response) => response,
        Err(response) => response,
    }
}

async fn forward_maybe_markdown(
    state: &AppState,
    headers: &HeaderMap,
    method: &str,
    path: String,
    body: Vec<u8>,
    markdown: bool,
) -> Response {
    match dispatch(state, headers, method, path, body, markdown).await {
        Ok(response) => response,
        Err(response) => response,
    }
}

async fn dispatch(
    state: &AppState,
    headers: &HeaderMap,
    method: &str,
    path: String,
    body: Vec<u8>,
    markdown: bool,
) -> Result<Response, Response> {
    let Some(staff) = load_session(state, headers).await else {
        return Err(problem(Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "no staff session",
        )));
    };
    let mut outbound = body;
    if method != "GET" {
        let mut value = match object_body(&Bytes::from(outbound.clone())) {
            Ok(value) => value,
            Err(response) => return Err(response),
        };
        strip_client_claims(&mut value);
        let capability = capability_for(
            method,
            &path,
            &serde_json::to_vec(&value).unwrap_or_default(),
        );
        if !staff.role.allows(capability) {
            return Err(deny(
                state,
                &staff,
                capability,
                &audit_resource(&path, None),
                None,
                403,
                "forbidden",
                "Forbidden",
                "the role cannot do that",
            )
            .await);
        }
        if SENSITIVE.contains(&capability) {
            if staff.step_up_until < crate::now_secs() {
                return Err(problem(Problem::new(
                    401,
                    "reauth_required",
                    "Reauthentication required",
                    "confirm a second factor",
                )));
            }
            if let Some(map) = value.as_object_mut() {
                map.insert(
                    "step_up_at".into(),
                    json!(signed_step_up_at(state, staff.step_up_until)),
                );
            }
        }
        outbound = serde_json::to_vec(&value).unwrap_or_default();
        return finish(
            state, headers, &staff, method, path, outbound, capability, markdown,
        )
        .await;
    }
    let capability = "catalog.read";
    if !staff.role.allows(capability) {
        return Err(deny(
            state,
            &staff,
            capability,
            &audit_resource(&path, None),
            None,
            403,
            "forbidden",
            "Forbidden",
            "the role cannot do that",
        )
        .await);
    }
    finish(
        state, headers, &staff, method, path, outbound, capability, markdown,
    )
    .await
}

async fn finish(
    state: &AppState,
    headers: &HeaderMap,
    staff: &crate::Staff,
    method: &str,
    path: String,
    body: Vec<u8>,
    capability: &'static str,
    markdown: bool,
) -> Result<Response, Response> {
    if method != "GET" {
        refresh_manifest(state, staff).await?;
        guard_mutation(state, headers, staff).await?;
    }
    let response = call(
        state,
        staff,
        method,
        &path,
        body,
        capability,
        None,
        Vec::new(),
    )
    .await?;
    let publication_id = publication_id_of(&path, &response.body);
    let result = if (200..300).contains(&response.status) {
        "ok".to_owned()
    } else {
        problem_code(&response.body).unwrap_or_else(|| response.status.to_string())
    };
    if method != "GET"
        && record(
            state,
            &staff.actor,
            capability,
            &audit_resource(&path, publication_id.as_deref()),
            None,
            &result,
        )
        .await
        .is_err()
    {
        return Err(problem(Problem::new(
            503,
            "audit_unavailable",
            "Audit unavailable",
            "the catalog result was withheld because the audit insert failed",
        )));
    }
    Ok(proxy(response, markdown))
}

fn capability_for(method: &str, path: &str, body: &[u8]) -> &'static str {
    if path.contains("/rollback") {
        return "catalog.rollback";
    }
    if method == "POST" && path.contains("/publications") {
        return "catalog.publish";
    }
    if method == "PUT" && path.contains("/draft") {
        let value: Value = serde_json::from_slice(body).unwrap_or(json!({}));
        return draft_capability(&value);
    }
    if method == "DELETE" {
        return "catalog.draft";
    }
    "catalog.read"
}

fn draft_capability(body: &Value) -> &'static str {
    let Some(fields) = body.get("fields").and_then(Value::as_object) else {
        return "catalog.draft";
    };
    let mut price = false;
    let mut unlock = false;
    for (name, edit) in fields {
        if name == "price" {
            price = true;
        }
        if edit
            .get("unlock_reason")
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty())
        {
            unlock = true;
        }
    }
    if unlock {
        "catalog.unlock"
    } else if price {
        "catalog.price"
    } else {
        "catalog.draft"
    }
}

fn strip_client_claims(body: &mut Value) {
    if let Some(map) = body.as_object_mut() {
        map.remove("role");
        map.remove("step_up_at");
    }
}

fn object_body(bytes: &Bytes) -> Result<Value, Response> {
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

fn with_query(path: &str, query: Option<&str>) -> String {
    match query {
        Some(query) if !query.is_empty() => format!("{path}?{query}"),
        _ => path.to_owned(),
    }
}

fn audit_resource(path: &str, publication_id: Option<&str>) -> String {
    if let Some(id) = publication_id {
        return format!("publication:{id}");
    }
    if let Some(sku) = path.split("/items/").nth(1) {
        let sku = sku.split(['/', '?']).next().unwrap_or(sku);
        if !sku.is_empty() && sku != "draft" {
            return format!("sku:{sku}");
        }
    }
    if path.contains("/publications") {
        return "publication".into();
    }
    "catalog".into()
}

fn publication_id_of(path: &str, body: &[u8]) -> Option<String> {
    if !path.contains("/publications") {
        return None;
    }
    let value: Value = serde_json::from_slice(body).ok()?;
    value
        .get("publication_id")
        .or_else(|| value.get("id"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn problem_code(body: &[u8]) -> Option<String> {
    let value: Value = serde_json::from_slice(body).ok()?;
    value.get("code").and_then(Value::as_str).map(str::to_owned)
}

fn proxy(response: AdapterResponse, markdown: bool) -> Response {
    let content_type = if markdown && (200..300).contains(&response.status) {
        "text/markdown; charset=utf-8"
    } else if (200..300).contains(&response.status) {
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

fn not_found() -> Response {
    problem(Problem::new(
        404,
        "not_found",
        "Not found",
        "that record was not found",
    ))
}
