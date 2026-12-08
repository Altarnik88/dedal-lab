//! Proxy for the site adapter's request desk.
//!
//! Adapter routes:
//! `GET /v1/orders`, `GET /v1/orders/{id}`, `POST .../phase`, `.../assignee`,
//! `.../messages`, `.../journal`, `.../cancel`. Line edits go to `.../items`,
//! which an adapter may not mount. The body is not written into the audit.

use crate::staff_auth::signed_step_up_at;
use crate::{
    call, deny, guard_mutation, load_session, problem, record, refresh_manifest, AppState,
};
use adapter_client::AdapterResponse;
use adapter_protocol::Problem;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{json, Value};
use uuid::Uuid;

const SENSITIVE: &[&str] = &["orders.phase", "orders.assign", "orders.cancel"];

pub async fn list(State(state): State<AppState>, headers: HeaderMap) -> Response {
    forward(&state, &headers, "GET", "/v1/orders".into(), Vec::new()).await
}

pub async fn card(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Ok(path) = order_path(&id, "") else {
        return not_found();
    };
    forward(&state, &headers, "GET", path, Vec::new()).await
}

pub async fn phase(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Ok(path) = order_path(&id, "/phase") else {
        return not_found();
    };
    forward(&state, &headers, "POST", path, body.to_vec()).await
}

pub async fn assignee(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Ok(path) = order_path(&id, "/assignee") else {
        return not_found();
    };
    forward(&state, &headers, "POST", path, body.to_vec()).await
}

pub async fn messages(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Ok(path) = order_path(&id, "/messages") else {
        return not_found();
    };
    forward(&state, &headers, "GET", path, Vec::new()).await
}

pub async fn message(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Ok(path) = order_path(&id, "/messages") else {
        return not_found();
    };
    forward(&state, &headers, "POST", path, body.to_vec()).await
}

pub async fn journal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Ok(path) = order_path(&id, "/journal") else {
        return not_found();
    };
    forward(&state, &headers, "GET", path, Vec::new()).await
}

pub async fn cancel(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Ok(path) = order_path(&id, "/cancel") else {
        return not_found();
    };
    forward(&state, &headers, "POST", path, body.to_vec()).await
}

pub async fn items(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Ok(path) = order_path(&id, "/items") else {
        return not_found();
    };
    forward(&state, &headers, "POST", path, body.to_vec()).await
}

#[cfg(debug_assertions)]
pub async fn intake(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    forward(
        &state,
        &headers,
        "POST",
        "/v1/orders/intake".into(),
        body.to_vec(),
    )
    .await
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
    let mut outbound = body;
    let capability = if method == "GET" {
        "orders.read"
    } else {
        let mut value = match object_body(&Bytes::from(outbound.clone())) {
            Ok(value) => value,
            Err(response) => return response,
        };
        strip_client_claims(&mut value);
        let capability = capability_for(&path);
        if !staff.role.allows(capability) {
            return deny(
                state,
                &staff,
                capability,
                &audit_resource(&path),
                None,
                403,
                "forbidden",
                "Forbidden",
                "the role cannot do that",
            )
            .await;
        }
        if SENSITIVE.contains(&capability) {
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
        capability
    };
    if !staff.role.allows(capability) {
        return deny(
            state,
            &staff,
            capability,
            &audit_resource(&path),
            None,
            403,
            "forbidden",
            "Forbidden",
            "the role cannot do that",
        )
        .await;
    }
    if method != "GET" {
        if let Err(response) = refresh_manifest(state, &staff).await {
            return response;
        }
        if let Err(response) = guard_mutation(state, headers, &staff).await {
            return response;
        }
    }
    let response = match call(
        state,
        &staff,
        method,
        &path,
        outbound,
        capability,
        None,
        Vec::new(),
    )
    .await
    {
        Ok(response) => response,
        Err(response) => return response,
    };
    if method != "GET" {
        let result = if (200..300).contains(&response.status) {
            "ok".to_owned()
        } else {
            problem_code(&response.body).unwrap_or_else(|| response.status.to_string())
        };
        if record(
            state,
            &staff.actor,
            capability,
            &audit_resource(&path),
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
                "the order result was withheld because the audit insert failed",
            ));
        }
    }
    proxy(response)
}

fn capability_for(path: &str) -> &'static str {
    if path.ends_with("/assignee") {
        "orders.assign"
    } else if path.ends_with("/messages") {
        "orders.message"
    } else if path.ends_with("/cancel") {
        "orders.cancel"
    } else {
        "orders.phase"
    }
}

fn order_path(id: &str, suffix: &str) -> Result<String, ()> {
    Uuid::parse_str(id)
        .map(|_| format!("/v1/orders/{id}{suffix}"))
        .map_err(|_| ())
}

fn audit_resource(path: &str) -> String {
    path.trim_start_matches("/v1/")
        .split('/')
        .take(2)
        .collect::<Vec<_>>()
        .join("/")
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

fn problem_code(body: &[u8]) -> Option<String> {
    let value: Value = serde_json::from_slice(body).ok()?;
    value
        .get("error")
        .or_else(|| value.get("code"))
        .and_then(Value::as_str)
        .map(str::to_owned)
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

fn not_found() -> Response {
    problem(Problem::new(
        404,
        "not_found",
        "Not found",
        "that record was not found",
    ))
}
