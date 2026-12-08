#![allow(clippy::result_large_err, clippy::too_many_arguments)]
use adapter_client::{
    AdapterCall, AdapterResponse, ClientError, Operation, ProductionClient, SystemResolver,
};
use adapter_protocol::SigningKey;
use adapter_protocol::{
    assess_manifest, mutations_allowed, page_write_schema, parse_page_document, project_write,
    validate_instance, AdapterCompat, Problem, ADMIN_PROTOCOL,
};
use admin_core::{
    audit_event, capabilities, decide, refresh_mirror, BootDecision, MirrorEntry, Profile, Role,
};
use axum::body::Bytes;
use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde_json::{json, Map, Value};
#[cfg(all(feature = "dev-login", debug_assertions))]
use sha2::{Digest, Sha256};
use sqlx::PgPool;
#[cfg(all(feature = "dev-login", debug_assertions))]
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
#[cfg(all(feature = "dev-login", debug_assertions))]
use subtle::ConstantTimeEq;
use tokio::sync::Semaphore;
#[cfg(all(feature = "dev-login", debug_assertions))]
use uuid::Uuid;

mod design;
mod editor;
mod editor_resources;
mod factor_crypto;
mod fonts;
mod intake;
pub mod layout;
mod oauth;
mod orders;
mod passkey;
mod preview_token;
pub use preview_token::{accepts as preview_token_accepts, issue as preview_token_issue};
mod products;
mod sanitize;
pub mod site;
mod staff_auth;

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub outbound: Arc<dyn AdapterCall>,
    pub shell_origin: String,
    manifest: Arc<Mutex<CompatCache>>,
    #[cfg(all(feature = "dev-login", debug_assertions))]
    dev: Option<Arc<DevState>>,
    audit_faults: Arc<AtomicUsize>,
    slots: Arc<Semaphore>,
    pub(crate) staff: Option<Arc<staff_auth::StaffEngine>>,
}

struct CompatCache {
    compat: AdapterCompat,
    minor: u64,
}

#[cfg(all(feature = "dev-login", debug_assertions))]
struct Challenge {
    hash: [u8; 32],
    expires_at: i64,
    attempts_left: u32,
}

#[cfg(all(feature = "dev-login", debug_assertions))]
struct DevState {
    sink: PathBuf,
    challenges: Mutex<HashMap<String, Challenge>>,
    starts: Mutex<HashMap<String, Vec<i64>>>,
    ttl_secs: i64,
}

#[cfg(all(feature = "dev-login", debug_assertions))]
const OTP_ATTEMPTS: u32 = 5;
#[cfg(all(feature = "dev-login", debug_assertions))]
const OTP_STARTS_PER_MINUTE: usize = 5;

pub fn sanitizer_peak() -> usize {
    sanitize::sanitizer_peak()
}

pub fn reset_sanitizer_peak() {
    sanitize::reset_sanitizer_peak();
}

#[cfg(debug_assertions)]
pub fn set_sanitizer_override(path: Option<std::path::PathBuf>) {
    sanitize::set_sanitizer_override(path);
}

pub async fn migrate(pool: &PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    sqlx::migrate!().run(pool).await
}

pub fn boot(profile: Profile, dev_login_requested: bool) -> BootDecision {
    decide(profile, dev_login_requested)
}

pub fn boot_with(
    profile: Profile,
    dev_login_requested: bool,
    staff_auth_configured: bool,
) -> BootDecision {
    admin_core::decide_with(profile, dev_login_requested, staff_auth_configured)
}

pub fn require_loopback_bind(raw: &str) -> Result<SocketAddr, &'static str> {
    let addr: SocketAddr = raw.parse().map_err(|_| "UA_BIND is not a socket address")?;
    if loopback_ip(addr.ip()) {
        Ok(addr)
    } else {
        Err("UA_BIND must be a loopback address")
    }
}

pub(crate) fn loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    }
}

pub async fn router(
    pool: PgPool,
    outbound: Arc<dyn AdapterCall>,
    shell_origin: impl Into<String>,
    dev_sink: Option<PathBuf>,
) -> Router {
    router_for_test(
        pool,
        outbound,
        shell_origin,
        dev_sink,
        60,
        Arc::new(AtomicUsize::new(0)),
    )
    .await
}

pub async fn router_for_test(
    pool: PgPool,
    outbound: Arc<dyn AdapterCall>,
    shell_origin: impl Into<String>,
    dev_sink: Option<PathBuf>,
    otp_ttl_secs: i64,
    audit_faults: Arc<AtomicUsize>,
) -> Router {
    let _ = otp_ttl_secs;
    let state = AppState {
        pool,
        outbound,
        shell_origin: shell_origin.into(),
        manifest: Arc::new(Mutex::new(CompatCache {
            compat: AdapterCompat::Incompatible {
                reason: "manifest not loaded",
            },
            minor: 0,
        })),
        #[cfg(all(feature = "dev-login", debug_assertions))]
        dev: dev_sink.map(|sink| {
            Arc::new(DevState {
                sink,
                challenges: Mutex::new(HashMap::new()),
                starts: Mutex::new(HashMap::new()),
                ttl_secs: otp_ttl_secs,
            })
        }),
        audit_faults,
        slots: Arc::new(Semaphore::new(2)),
        staff: None,
    };
    #[cfg(not(all(feature = "dev-login", debug_assertions)))]
    let _ = dev_sink;
    mounted(state)
}

#[cfg(all(feature = "dev-login", debug_assertions))]
fn mount_dev(router: Router<AppState>) -> Router<AppState> {
    router
        .route("/api/dev/login/start", post(dev_start))
        .route("/api/dev/login", post(dev_finish))
}

#[cfg(not(all(feature = "dev-login", debug_assertions)))]
fn mount_dev(router: Router<AppState>) -> Router<AppState> {
    router
}

#[cfg(all(feature = "dev-login", debug_assertions))]
#[used]
static DEV_LOGIN_MARKER: [u8; 27] = *b"UA1_DEV_LOGIN_SENTINEL_9f3a";

#[cfg(all(feature = "dev-login", debug_assertions))]
fn demo_role(actor: &str) -> Option<Role> {
    let _ = DEV_LOGIN_MARKER[0];
    match actor {
        "demo-owner" => Some(Role::Owner),
        "demo-editor" => Some(Role::Editor),
        "demo-viewer" => Some(Role::Viewer),
        _ => None,
    }
}

#[cfg(all(feature = "dev-login", debug_assertions))]
async fn dev_start(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let Some(dev) = &state.dev else {
        return problem(Problem::new(
            404,
            "not_found",
            "Not found",
            "dev login is not mounted",
        ));
    };
    let actor = body.get("actor").and_then(Value::as_str).unwrap_or("");
    if demo_role(actor).is_some() {
        let now = now_secs();
        {
            let mut starts = dev.starts.lock().expect("otp starts");
            let recent = starts.entry(actor.to_owned()).or_default();
            recent.retain(|stamp| now.saturating_sub(*stamp) < 60);
            if recent.len() >= OTP_STARTS_PER_MINUTE {
                return problem(Problem::new(
                    429,
                    "rate_limited",
                    "Too many requests",
                    "demo sign-in start is rate limited",
                ));
            }
            recent.push(now);
        }
        let code = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        if write_otp_sink(&dev.sink, &format!("{actor} {code}\n")).is_err() {
            return problem(Problem::new(
                500,
                "otp_sink",
                "OTP sink failed",
                "the debug code was not stored",
            ));
        }
        let digest = Sha256::digest(code.as_bytes());
        let mut hash = [0_u8; 32];
        hash.copy_from_slice(&digest);
        dev.challenges.lock().expect("otp").insert(
            actor.to_owned(),
            Challenge {
                hash,
                expires_at: now.saturating_add(dev.ttl_secs),
                attempts_left: OTP_ATTEMPTS,
            },
        );
        // Local demo only (debug build with dev-login): hand the code to the
        // browser so `docker compose up` needs no access to the sink file.
        if std::env::var("UA_DEV_ECHO_CODE").ok().as_deref() == Some("1") {
            return (StatusCode::ACCEPTED, Json(json!({ "code": code }))).into_response();
        }
    }
    (StatusCode::ACCEPTED, Json(json!({}))).into_response()
}

#[cfg(all(feature = "dev-login", debug_assertions))]
fn write_otp_sink(path: &std::path::Path, contents: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let tmp = path.with_extension(format!("tmp-{}", Uuid::new_v4().simple()));
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(contents.as_bytes())?;
    file.sync_all()?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    std::fs::rename(&tmp, path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(all(feature = "dev-login", debug_assertions))]
async fn dev_finish(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let Some(dev) = &state.dev else {
        return problem(Problem::new(
            404,
            "not_found",
            "Not found",
            "dev login is not mounted",
        ));
    };
    if let Err(response) = require_origin(&state, &headers) {
        return response;
    }
    let actor = body.get("actor").and_then(Value::as_str).unwrap_or("");
    let code = body.get("code").and_then(Value::as_str).unwrap_or("");
    let Some(role) = demo_role(actor) else {
        return problem(Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "demo sign-in rejected the actor",
        ));
    };
    let digest = Sha256::digest(code.as_bytes());
    let accepted = {
        let mut challenges = dev.challenges.lock().expect("otp");
        let Some(challenge) = challenges.get_mut(actor) else {
            return problem(Problem::new(
                401,
                "unauthenticated",
                "Unauthenticated",
                "demo sign-in code was rejected",
            ));
        };
        if now_secs() >= challenge.expires_at || challenge.attempts_left == 0 {
            challenges.remove(actor);
            return problem(Problem::new(
                401,
                "unauthenticated",
                "Unauthenticated",
                "demo sign-in code was rejected",
            ));
        }
        let matches = bool::from(digest.as_slice().ct_eq(&challenge.hash));
        if !matches {
            challenge.attempts_left = challenge.attempts_left.saturating_sub(1);
            if challenge.attempts_left == 0 {
                challenges.remove(actor);
            }
            return problem(Problem::new(
                401,
                "unauthenticated",
                "Unauthenticated",
                "demo sign-in code was rejected",
            ));
        }
        challenges.remove(actor);
        true
    };
    if !accepted {
        return problem(Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "demo sign-in code was rejected",
        ));
    }
    let id = Uuid::new_v4().to_string();
    let csrf = Uuid::new_v4().to_string();
    let expires = now_secs() + 8 * 60 * 60;
    sqlx::query(
        "INSERT INTO sessions (id, actor, role, csrf_token, expires_at) VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(&id)
    .bind(actor)
    .bind(role.as_str())
    .bind(&csrf)
    .bind(expires)
    .execute(&state.pool)
    .await
    .expect("session");
    let cookie = format!("__Host-ua_session={id}; Path=/; Secure; HttpOnly; SameSite=Strict");
    (StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response()
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if session_id(&headers).is_some() {
        if require_origin(&state, &headers).is_err() {
            return problem(Problem::new(
                403,
                "csrf",
                "CSRF rejected",
                "missing or foreign CSRF token or Origin",
            ));
        }
        if let Some(staff) = load_session(&state, &headers).await {
            let supplied = headers
                .get("x-csrf-token")
                .and_then(|value| value.to_str().ok())
                .unwrap_or("");
            if !crate::csrf_matches(supplied, &staff.csrf) {
                return problem(Problem::new(
                    403,
                    "csrf",
                    "CSRF rejected",
                    "missing or foreign CSRF token or Origin",
                ));
            }
            let _ = sqlx::query("DELETE FROM sessions WHERE id = $1")
                .bind(&staff.session_id)
                .execute(&state.pool)
                .await;
        }
    }
    let cookie = "__Host-ua_session=; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=0";
    (StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response()
}

async fn session(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    let Some(staff) = load_session(&state, &headers).await else {
        // The shell asks `?probe=1` on every load: "not signed in" is an ordinary answer (204),
        // not an error that DevTools prints in red. Other callers keep the 401 problem.
        if query.get("probe").is_some_and(|value| value == "1") {
            return StatusCode::NO_CONTENT.into_response();
        }
        return problem(Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "no staff session",
        ));
    };
    let auth_kind = if staff.staff_id.is_some() {
        "staff"
    } else {
        "demo"
    };
    // The organisation name comes from the store config; the shell shows it.
    let label = std::env::var("UA_STORE_NAME")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| {
            if auth_kind == "staff" {
                "Staff".to_owned()
            } else {
                "Demo".to_owned()
            }
        });
    // The id the site adapter knows this staff member by (orders assignee).
    let adapter_id = adapter_actor(&state, &staff).await.ok();
    Json(json!({
        "actor": staff.actor,
        "adapter_id": adapter_id,
        "role": staff.role.as_str(),
        "capabilities": capabilities(staff.role),
        "csrf_token": staff.csrf,
        "label": label,
        "auth": auth_kind,
        "staff_id": staff.staff_id,
    }))
    .into_response()
}

async fn manifest_route(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(staff) = load_session(&state, &headers).await else {
        return problem(Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "no staff session",
        ));
    };
    let manifest = match refresh_manifest(&state, &staff).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    let compatible = mutations_allowed(&state.manifest.lock().expect("manifest").compat);
    let caps: Vec<_> = capabilities(staff.role)
        .iter()
        .map(|cap| (*cap).to_owned())
        .collect();
    Json(json!({
        "manifest": manifest,
        "compatible": compatible,
        "capabilities": caps
    }))
    .into_response()
}

async fn list_pages(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(staff) = load_session(&state, &headers).await else {
        return problem(Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "no staff session",
        ));
    };
    if !staff.role.allows("page.read") {
        return deny(
            &state,
            &staff,
            "page.read",
            "page",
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
        "/v1/pages",
        Vec::new(),
        "page.read",
        None,
        document_header(&headers),
    )
    .await
    {
        Ok(response) if response.status == 200 => {
            let value: Value = serde_json::from_slice(&response.body).unwrap_or(json!({}));
            if let Some(pages) = value.get("pages").and_then(Value::as_array) {
                for page in pages {
                    remember(&state, page).await;
                }
            }
            Json(value).into_response()
        }
        Ok(response) => proxy_response(response),
        Err(response) => response,
    }
}

async fn get_page(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(staff) = load_session(&state, &headers).await else {
        return problem(Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "no staff session",
        ));
    };
    let path = format!("/v1/pages/{id}");
    match call(
        &state,
        &staff,
        "GET",
        &path,
        Vec::new(),
        "page.read",
        None,
        document_header(&headers),
    )
    .await
    {
        Ok(response) if response.status == 200 => {
            let value: Value = serde_json::from_slice(&response.body).unwrap_or(json!({}));
            remember(&state, &value).await;
            Json(value).into_response()
        }
        Ok(response) => proxy_response(response),
        Err(response) => response,
    }
}

async fn create_page(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    write_page(
        &state,
        headers,
        body,
        "POST",
        "/v1/pages".into(),
        "page.draft",
        true,
    )
    .await
}

async fn update_page(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    write_page(
        &state,
        headers,
        body,
        "PATCH",
        format!("/v1/pages/{id}"),
        "page.draft",
        true,
    )
    .await
}

async fn publish_page(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    write_page(
        &state,
        headers,
        body,
        "POST",
        format!("/v1/pages/{id}/publish"),
        "page.publish",
        false,
    )
    .await
}

async fn validate_page(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    write_page(
        &state,
        headers,
        body,
        "POST",
        "/v1/pages/validate".into(),
        "page.draft",
        true,
    )
    .await
}

async fn write_page(
    state: &AppState,
    headers: HeaderMap,
    body: Bytes,
    method: &str,
    path: String,
    capability: &str,
    content: bool,
) -> Response {
    let Some(staff) = load_session(state, &headers).await else {
        return problem(Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "no staff session",
        ));
    };
    if let Err(response) = refresh_manifest(state, &staff).await {
        return response;
    }
    if let Err(response) = guard_mutation(state, &headers, &staff).await {
        return response;
    }
    let idem = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let mut value: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(_) => {
            return deny(
                state,
                &staff,
                capability,
                "page",
                None,
                400,
                "invalid_json",
                "Invalid JSON",
                "body is not json",
            )
            .await
        }
    };
    // Journal heroes carry the brightness the admin measured, never a client value.
    let body = match value.get_mut("document") {
        Some(document) if layout::journal::is_v3(document) => {
            layout::journal::stamp_luma(state, document).await;
            Bytes::from(serde_json::to_vec(&value).unwrap_or_default())
        }
        _ => body,
    };
    let minor = state.manifest.lock().expect("manifest").minor;
    let has_document = value.get("document").is_some();
    let capability = if has_document {
        "page.document"
    } else {
        capability
    };
    if !staff.role.allows(capability) {
        return deny(
            state,
            &staff,
            capability,
            "page",
            None,
            403,
            "forbidden",
            "Forbidden",
            "missing capability",
        )
        .await;
    }
    if has_document && minor < 4 {
        return deny(
            state,
            &staff,
            capability,
            "page",
            None,
            409,
            "incompatible_adapter",
            "Adapter incompatible",
            "this adapter does not accept a document",
        )
        .await;
    }
    let allow_v2 = adapter_protocol::allows_document_v2(
        headers
            .get("x-ua-document")
            .and_then(|value| value.to_str().ok()),
    );
    if let Some(document) = value.get("document") {
        if let Err(err) = adapter_protocol::validate_for_write(document, allow_v2) {
            return deny(
                state,
                &staff,
                capability,
                "page",
                None,
                422,
                err.code,
                "Rejected document",
                err.detail,
            )
            .await;
        }
    }
    let forwarded = if content {
        let mut object = value.as_object().cloned().unwrap_or_default();
        let expected = object.remove("expected_revision");
        let schema_name = if minor >= 4 { "1.4.0" } else { "1.1.0" };
        if let Err(detail) = validate_instance(
            &page_write_schema(schema_name),
            &Value::Object(object.clone()),
        ) {
            return deny(
                state,
                &staff,
                capability,
                "page",
                None,
                422,
                "invalid_payload",
                "Invalid payload",
                &detail.to_string(),
            )
            .await;
        }
        let mut projected = match project_write(minor, &object) {
            Value::Object(map) => map,
            other => Map::from_iter([("body".into(), other)]),
        };
        if let Some(expected) = expected {
            projected.insert("expected_revision".into(), expected);
        }
        serde_json::to_vec(&Value::Object(projected)).unwrap_or_default()
    } else {
        body.to_vec()
    };
    let mut extra = Vec::new();
    if allow_v2 {
        extra.push(("x-ua-document".to_owned(), "v2".to_owned()));
    }
    match call(
        state, &staff, method, &path, forwarded, capability, idem, extra,
    )
    .await
    {
        Ok(response) => {
            let parsed = serde_json::from_slice::<Value>(&response.body).unwrap_or(json!({}));
            let (resource, revision, result) = audit_outcome(response.status, &parsed);
            let _ = audit_event(&staff.actor, capability, &resource, revision, &result);
            if record(
                state,
                &staff.actor,
                capability,
                &resource,
                revision,
                &result,
            )
            .await
            .is_err()
            {
                return problem(Problem::new(
                    503,
                    "audit_unavailable",
                    "Audit unavailable",
                    "the adapter outcome was withheld because the audit insert failed; retry the same idempotency key",
                ));
            }
            if (response.status == 200 || response.status == 201) && parsed.get("id").is_some() {
                remember(state, &parsed).await;
                if let (Some(id), Some(document)) = (
                    parsed.get("id").and_then(Value::as_str),
                    value.get("document"),
                ) {
                    layout::journal::note_blocks(state, id, document).await;
                }
            }
            proxy_response(response)
        }
        Err(response) => response,
    }
}

fn audit_outcome(status: u16, value: &Value) -> (String, Option<i64>, String) {
    let resource = value
        .get("id")
        .and_then(Value::as_str)
        .map(|id| format!("page:{id}"))
        .unwrap_or_else(|| "page".into());
    let revision = value.get("revision").and_then(Value::as_i64);
    let result = if !(200..300).contains(&status) {
        "adapter_error".into()
    } else if status == 201 {
        "created".into()
    } else {
        match value.get("status").and_then(Value::as_str) {
            Some("published") => "published".into(),
            Some("archived") => "archived".into(),
            Some("draft") => "updated".into(),
            _ => "ok".into(),
        }
    };
    (resource, revision, result)
}

async fn list_audit(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(staff) = load_session(&state, &headers).await else {
        return problem(Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "no staff session",
        ));
    };
    if !staff.role.is_administrator() {
        return deny(
            &state,
            &staff,
            "page.read",
            "audit",
            None,
            403,
            "forbidden",
            "Forbidden",
            "audit is owner-only",
        )
        .await;
    }
    let rows = sqlx::query_as::<_, (String, String, String, Option<i64>, String)>(
        "SELECT actor, capability, resource, revision, result FROM audit_events ORDER BY id",
    )
    .fetch_all(&state.pool)
    .await
    .expect("audit");
    let events: Vec<_> = rows.into_iter().map(|(actor, capability, resource, revision, result)| {
        json!({"actor": actor, "capability": capability, "resource": resource, "revision": revision, "result": result})
    }).collect();
    Json(json!({"events": events})).into_response()
}

async fn guard_mutation(
    state: &AppState,
    headers: &HeaderMap,
    staff: &Staff,
) -> Result<(), Response> {
    require_origin(state, headers)?;
    let token = headers
        .get("x-csrf-token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !crate::csrf_matches(token, &staff.csrf) {
        if record(state, &staff.actor, "session", "request", None, "csrf")
            .await
            .is_err()
        {
            return Err(problem(Problem::new(
                503,
                "audit_unavailable",
                "Audit unavailable",
                "the denial was not recorded",
            )));
        }
        return Err(problem(Problem::new(
            403,
            "csrf",
            "CSRF rejected",
            "missing or foreign CSRF token or Origin",
        )));
    }
    let compat = state.manifest.lock().expect("manifest").compat.clone();
    if !mutations_allowed(&compat) {
        if record(
            state,
            &staff.actor,
            "session",
            "adapter",
            None,
            "incompatible",
        )
        .await
        .is_err()
        {
            return Err(problem(Problem::new(
                503,
                "audit_unavailable",
                "Audit unavailable",
                "the denial was not recorded",
            )));
        }
        return Err(problem(Problem::new(
            409,
            "incompatible_adapter",
            "Adapter incompatible",
            "mutations are disabled",
        )));
    }
    Ok(())
}

fn require_origin(state: &AppState, headers: &HeaderMap) -> Result<(), Response> {
    match headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        Some(origin) if origin == state.shell_origin => Ok(()),
        _ => Err(problem(Problem::new(
            403,
            "csrf",
            "CSRF rejected",
            "missing or foreign CSRF token or Origin",
        ))),
    }
}

async fn refresh_manifest(state: &AppState, staff: &Staff) -> Result<Value, Response> {
    let response = call(
        state,
        staff,
        "GET",
        "/.well-known/admin-adapter?ua-protocol=1.7",
        Vec::new(),
        "page.read",
        None,
        Vec::new(),
    )
    .await?;
    let value: Value = serde_json::from_slice(&response.body).unwrap_or(json!({}));
    let version = value
        .get("protocol_version")
        .and_then(Value::as_str)
        .unwrap_or("");
    let caps = value
        .get("capabilities")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let compat = assess_manifest(version, &caps);
    let minor = match &compat {
        AdapterCompat::Compatible { minor } => *minor,
        _ => 0,
    };
    *state.manifest.lock().expect("manifest") = CompatCache { compat, minor };
    if let Err(err) = validate_instance(&adapter_protocol::manifest_schema(), &value) {
        return Err(problem(Problem::new(
            502,
            "bad_manifest",
            "Bad manifest",
            err.to_string(),
        )));
    }
    Ok(value)
}

pub(crate) async fn adapter_actor(state: &AppState, staff: &Staff) -> Result<String, Response> {
    let Some(staff_id) = staff.staff_id.as_deref() else {
        return Ok(staff.actor.clone());
    };
    let id: Option<String> = sqlx::query_scalar(
        "SELECT site_user_id FROM staff_accounts WHERE id = $1 AND site_user_id <> ''",
    )
    .bind(staff_id)
    .fetch_optional(&state.pool)
    .await
    .map_err(|_| {
        problem(Problem::new(
            503,
            "unavailable",
            "Unavailable",
            "the staff identity could not be read",
        ))
    })?;
    id.ok_or_else(|| {
        problem(Problem::new(
            503,
            "unavailable",
            "Unavailable",
            "the staff account has no storefront user",
        ))
    })
}

fn document_header(headers: &HeaderMap) -> Vec<(String, String)> {
    if headers
        .get("x-ua-document")
        .and_then(|value| value.to_str().ok())
        == Some("v2")
    {
        vec![("x-ua-document".to_owned(), "v2".to_owned())]
    } else {
        Vec::new()
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn call(
    state: &AppState,
    staff: &Staff,
    method: &str,
    path: &str,
    body: Vec<u8>,
    capability: &str,
    idempotency_key: Option<String>,
    extra_headers: Vec<(String, String)>,
) -> Result<AdapterResponse, Response> {
    let actor = adapter_actor(state, staff).await?;
    state
        .outbound
        .execute(Operation {
            method: method.into(),
            path_and_query: path.into(),
            body,
            actor,
            capability: capability.into(),
            idempotency_key,
            extra_headers,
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

async fn remember(state: &AppState, value: &Value) {
    let Ok(doc) = parse_page_document(value) else {
        return;
    };
    let entry = refresh_mirror(
        None,
        MirrorEntry {
            page_id: doc.id.clone(),
            revision: doc.revision,
            document: value.clone(),
        },
    );
    let now = now_millis();
    let _ = sqlx::query(
        "INSERT INTO page_mirror (page_id, revision, document, fetched_at_unix_ms) VALUES ($1,$2,$3,$4) ON CONFLICT (page_id) DO UPDATE SET revision = EXCLUDED.revision, document = EXCLUDED.document, fetched_at_unix_ms = EXCLUDED.fetched_at_unix_ms",
    )
    .bind(&entry.page_id).bind(entry.revision).bind(entry.document.to_string()).bind(now)
    .execute(&state.pool).await;
}

pub(crate) struct Staff {
    actor: String,
    role: Role,
    csrf: String,
    staff_id: Option<String>,
    step_up_until: i64,
    session_id: String,
}

async fn load_session(state: &AppState, headers: &HeaderMap) -> Option<Staff> {
    let id = session_id(headers)?.to_owned();
    let row = sqlx::query_as::<_, (String, String, String, i64, Option<String>, i64, i64, i64)>(
        "SELECT actor, role, csrf_token, expires_at, staff_id, step_up_until, created_at, absolute_expires_at FROM sessions WHERE id = $1",
    )
    .bind(&id)
    .fetch_optional(&state.pool)
    .await
    .ok()??;
    let now = now_secs();
    let absolute = row.7;
    let _created = row.6;
    if (absolute > 0 && now >= absolute) || row.3 < now {
        let _ = sqlx::query("DELETE FROM sessions WHERE id = $1")
            .bind(&id)
            .execute(&state.pool)
            .await;
        return None;
    }
    if row.4.is_some() {
        if let Some(engine) = &state.staff {
            let mut next = now.saturating_add(engine.session_idle());
            if absolute > 0 {
                next = next.min(absolute);
            }
            if next > row.3 {
                let _ = sqlx::query("UPDATE sessions SET expires_at = $1 WHERE id = $2")
                    .bind(next)
                    .bind(&id)
                    .execute(&state.pool)
                    .await;
            }
        }
    }
    let role = Role::parse(&row.1)?;
    Some(Staff {
        actor: row.0,
        role,
        csrf: row.2,
        staff_id: row.4,
        step_up_until: row.5,
        session_id: id,
    })
}

fn session_id(headers: &HeaderMap) -> Option<&str> {
    let cookie = headers.get(header::COOKIE)?.to_str().ok()?;
    cookie
        .split(';')
        .filter_map(|part| {
            let (name, value) = part.trim().split_once('=')?;
            (name == "__Host-ua_session").then_some(value)
        })
        .next()
}

async fn deny(
    state: &AppState,
    staff: &Staff,
    capability: &str,
    resource: &str,
    revision: Option<i64>,
    status: u16,
    code: &'static str,
    title: &'static str,
    detail: &str,
) -> Response {
    if record(state, &staff.actor, capability, resource, revision, code)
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
    problem(Problem::new(status, code, title, detail))
}

async fn record(
    state: &AppState,
    actor: &str,
    capability: &str,
    resource: &str,
    revision: Option<i64>,
    result: &str,
) -> Result<(), ()> {
    for _ in 0..3 {
        if state.audit_faults.load(Ordering::SeqCst) > 0
            && state
                .audit_faults
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |current| {
                    current.checked_sub(1)
                })
                .is_ok()
        {
            continue;
        }
        let inserted = sqlx::query("INSERT INTO audit_events (at_unix_ms, actor, capability, resource, revision, result) VALUES ($1,$2,$3,$4,$5,$6)")
            .bind(now_millis()).bind(actor).bind(capability).bind(resource).bind(revision).bind(result)
            .execute(&state.pool).await;
        if inserted.is_ok() {
            return Ok(());
        }
    }
    Err(())
}

async fn issue_form_token(State(state): State<AppState>, headers: HeaderMap) -> Response {
    proxy_moderation(
        &state,
        headers,
        "GET",
        "/v1/moderation/form-token".into(),
        Vec::new(),
        "moderation.submit",
        None,
    )
    .await
}

async fn list_moderation(State(state): State<AppState>, headers: HeaderMap) -> Response {
    proxy_moderation(
        &state,
        headers,
        "GET",
        "/v1/moderation/items?status=pending".into(),
        Vec::new(),
        "moderation.read",
        None,
    )
    .await
}

async fn get_moderation(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    proxy_moderation(
        &state,
        headers,
        "GET",
        format!("/v1/moderation/items/{id}"),
        Vec::new(),
        "moderation.read",
        None,
    )
    .await
}

async fn submit_moderation(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let idem = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    proxy_moderation(
        &state,
        headers,
        "POST",
        "/v1/moderation/items".into(),
        body.to_vec(),
        "moderation.submit",
        idem,
    )
    .await
}

async fn decide_moderation(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let idem = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    proxy_moderation(
        &state,
        headers,
        "POST",
        format!("/v1/moderation/items/{id}/decide"),
        body.to_vec(),
        "moderation.decide",
        idem,
    )
    .await
}

async fn proxy_moderation(
    state: &AppState,
    headers: HeaderMap,
    method: &str,
    path: String,
    body: Vec<u8>,
    capability: &str,
    idem: Option<String>,
) -> Response {
    let Some(staff) = load_session(state, &headers).await else {
        return problem(Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "no staff session",
        ));
    };
    if !staff.role.allows(capability) {
        return deny(
            state,
            &staff,
            capability,
            "moderation",
            None,
            403,
            "forbidden",
            "Forbidden",
            "the role cannot moderate",
        )
        .await;
    }
    if method != "GET" {
        if let Err(response) = refresh_manifest(state, &staff).await {
            return response;
        }
        if let Err(response) = guard_mutation(state, &headers, &staff).await {
            return response;
        }
    }
    let response = match call(
        state,
        &staff,
        method,
        &path,
        body,
        capability,
        idem,
        Vec::new(),
    )
    .await
    {
        Ok(response) => response,
        Err(response) => return response,
    };
    if method == "POST" && path.ends_with("/decide") && (200..300).contains(&response.status) {
        let parsed: Value = serde_json::from_slice(&response.body).unwrap_or(json!({}));
        let item_id = parsed.get("id").and_then(Value::as_str).unwrap_or("");
        let revision = parsed.get("revision").and_then(Value::as_i64).unwrap_or(0);
        let status_name = parsed.get("status").and_then(Value::as_str).unwrap_or("");
        let reason = parsed.get("reason_code").and_then(Value::as_str);
        let mirrored = sqlx::query(
            "INSERT INTO moderation_mirror (item_id, revision, status, reason_code, fetched_at) VALUES ($1,$2,$3,$4,$5) ON CONFLICT (item_id) DO UPDATE SET revision = EXCLUDED.revision, status = EXCLUDED.status, reason_code = EXCLUDED.reason_code, fetched_at = EXCLUDED.fetched_at",
        )
        .bind(item_id).bind(revision).bind(status_name).bind(reason).bind(now_millis())
        .execute(&state.pool).await;
        if mirrored.is_err() {
            return problem(Problem::new(
                503,
                "mirror_unavailable",
                "Mirror unavailable",
                "the decision was withheld because the mirror insert failed",
            ));
        }
        if record(
            state,
            &staff.actor,
            capability,
            &format!("moderation:{item_id}"),
            Some(revision),
            status_name,
        )
        .await
        .is_err()
        {
            return problem(Problem::new(
                503,
                "audit_unavailable",
                "Audit unavailable",
                "the decision was withheld because the audit insert failed",
            ));
        }
    }
    proxy_response(response)
}

async fn captcha_setting(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(staff) = load_session(&state, &headers).await else {
        return problem(Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "no staff session",
        ));
    };
    if !staff.role.allows("moderation.read") {
        return deny(
            &state,
            &staff,
            "moderation.read",
            "captcha",
            None,
            403,
            "forbidden",
            "Forbidden",
            "the role cannot read captcha settings",
        )
        .await;
    }
    let configured = std::env::var("UA_CAPTCHA_SECRET_REF")
        .ok()
        .is_some_and(|value| !value.is_empty());
    Json(json!({"configured": configured})).into_response()
}

async fn reject_captcha_secret(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(staff) = load_session(&state, &headers).await else {
        return problem(Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "no staff session",
        ));
    };
    if let Err(response) = refresh_manifest(&state, &staff).await {
        return response;
    }
    if let Err(response) = guard_mutation(&state, &headers, &staff).await {
        return response;
    }
    let parsed: Value = serde_json::from_slice(&body).unwrap_or(json!({}));
    let object = parsed.as_object();
    let has_secret = object.is_some_and(|map| map.contains_key("secret"));
    let has_ref = object.is_some_and(|map| {
        map.get("secret_ref")
            .and_then(Value::as_str)
            .is_some_and(|value| !value.is_empty())
    });
    if has_secret || !has_ref {
        return deny(
            &state,
            &staff,
            "moderation.decide",
            "captcha",
            None,
            422,
            "invalid_payload",
            "Invalid payload",
            "captcha settings require secret_ref and reject a raw secret",
        )
        .await;
    }
    Json(json!({"configured": true})).into_response()
}

fn proxy_response(response: AdapterResponse) -> Response {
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

fn problem(problem: Problem) -> Response {
    (
        StatusCode::from_u16(problem.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        [(header::CONTENT_TYPE, "application/problem+json")],
        problem.to_json().to_string(),
    )
        .into_response()
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub async fn router_with_staff(
    pool: PgPool,
    outbound: Arc<dyn AdapterCall>,
    params: staff_auth::StaffParams,
) -> Result<Router, &'static str> {
    let shell_origin = params.origin.clone();
    let staff = staff_auth::prepare(params).await?;
    let state = AppState {
        pool,
        outbound,
        shell_origin,
        manifest: Arc::new(Mutex::new(CompatCache {
            compat: AdapterCompat::Incompatible {
                reason: "manifest not loaded",
            },
            minor: 0,
        })),
        #[cfg(all(feature = "dev-login", debug_assertions))]
        dev: None,
        audit_faults: Arc::new(AtomicUsize::new(0)),
        slots: Arc::new(Semaphore::new(8)),
        staff: Some(staff),
    };
    Ok(mounted(state))
}

fn mounted(state: AppState) -> Router {
    let mut router = Router::new()
        .route("/api/session", get(session).post(logout))
        .route("/api/manifest", get(manifest_route))
        .route("/api/pages", get(list_pages).post(create_page))
        .route("/api/pages/validate", post(validate_page))
        .route("/api/pages/{id}", get(get_page).patch(update_page))
        .route("/api/pages/{id}/publish", post(publish_page))
        .route("/api/audit", get(list_audit))
        .route(
            "/api/media",
            get(intake::list_media).post(intake::create_media),
        )
        .route("/api/media/{id}", get(intake::get_media))
        .route("/api/media/{id}/archive", post(intake::archive_media))
        .route("/api/media/{id}/derivatives", post(intake::derive_media))
        .route("/api/moderation/form-token", get(issue_form_token))
        .route(
            "/api/moderation/items",
            get(list_moderation).post(submit_moderation),
        )
        .route("/api/moderation/items/{id}", get(get_moderation))
        .route("/api/moderation/items/{id}/decide", post(decide_moderation))
        .route(
            "/api/settings/captcha",
            get(captcha_setting).post(reject_captcha_secret),
        )
        .route("/api/auth/mode", get(staff_auth::mode))
        .route("/api/auth/login", post(staff_auth::login))
        .route("/api/auth/totp", post(staff_auth::totp))
        .route("/api/auth/recovery", post(staff_auth::recovery))
        .route(
            "/api/auth/passkey/options",
            post(staff_auth::passkey_options),
        )
        .route("/api/auth/passkey", post(staff_auth::passkey_finish))
        .route("/api/auth/step-up/totp", post(staff_auth::step_up_totp))
        .route(
            "/api/auth/step-up/passkey/options",
            post(staff_auth::step_up_passkey_options),
        )
        .route(
            "/api/auth/step-up/passkey",
            post(staff_auth::step_up_passkey),
        )
        .route("/api/auth/factors", get(staff_auth::factors))
        .route(
            "/api/auth/totp/enroll/start",
            post(staff_auth::totp_enroll_start),
        )
        .route(
            "/api/auth/totp/enroll/finish",
            post(staff_auth::totp_enroll_finish),
        )
        .route(
            "/api/auth/passkey/register/options",
            post(staff_auth::passkey_register_options),
        )
        .route(
            "/api/auth/passkey/register",
            post(staff_auth::passkey_register),
        )
        .route("/api/auth/totp/revoke", post(staff_auth::totp_revoke))
        .route(
            "/api/auth/passkeys/{id}/revoke",
            post(staff_auth::passkey_revoke),
        )
        .route(
            "/api/auth/recovery/regenerate",
            post(staff_auth::recovery_regenerate),
        )
        .route(
            "/api/auth/staff",
            get(staff_auth::list_staff).post(staff_auth::create_staff),
        )
        .route(
            "/api/auth/staff/{id}/remove",
            post(staff_auth::remove_staff),
        )
        .route("/api/auth/staff/{id}/role", post(staff_auth::change_role))
        .route("/api/auth/{provider}/start", get(oauth::start))
        .route("/api/auth/{provider}/callback", get(oauth::callback))
        .route("/api/auth/pending", get(oauth::pending))
        .route(
            "/api/auth/invitations",
            get(oauth::list_invitations).post(oauth::create_invitation),
        )
        .route(
            "/api/auth/invitations/accept",
            post(oauth::accept_invitation),
        )
        .route(
            "/api/auth/invitations/{id}/activate",
            post(oauth::activate_invitation),
        )
        .route("/api/products", get(products::missing))
        .route(
            "/api/products/{*path}",
            get(products::missing)
                .patch(products::missing)
                .put(products::missing),
        )
        .route("/api/catalog/fields", get(products::fields))
        .route("/api/catalog/items", get(products::items))
        .route("/api/catalog/items/{sku}", get(products::item))
        .route("/api/catalog/items/{sku}/draft", put(products::draft))
        .route("/api/catalog/drafts/{id}/preview", get(products::preview))
        .route("/api/catalog/drafts/{id}", delete(products::delete_draft))
        .route(
            "/api/catalog/publications",
            get(products::publications).post(products::create_publication),
        )
        .route("/api/catalog/publications/{id}", get(products::publication))
        .route(
            "/api/catalog/publications/{id}/rollback",
            post(products::rollback),
        )
        .route("/api/catalog/changes", get(products::changes))
        .route("/api/catalog/drift", get(products::drift))
        .route("/api/orders", get(orders::list))
        .route("/api/orders/{id}", get(orders::card))
        .route("/api/orders/{id}/phase", post(orders::phase))
        .route("/api/orders/{id}/assignee", post(orders::assignee))
        .route(
            "/api/orders/{id}/messages",
            get(orders::messages).post(orders::message),
        )
        .route("/api/orders/{id}/journal", get(orders::journal))
        .route("/api/orders/{id}/cancel", post(orders::cancel))
        .route("/api/orders/{id}/items", post(orders::items))
        .route("/api/design/draft", get(design::draft))
        .route(
            "/api/design/draft/tokens",
            put(design::put_token)
                .post(design::post_token)
                .delete(design::delete_token),
        )
        .route("/api/design/publications", post(design::publish_design))
        .route("/api/fonts", get(design::fonts).post(design::upload_font))
        .route("/api/fonts/{id}", delete(design::delete_font))
        .route("/api/templates", get(design::templates))
        .route("/api/templates/{id}", get(design::template))
        .route(
            "/api/templates/{id}/publications",
            post(design::publish_template),
        )
        .route("/api/templates/{id}/copies", post(design::copy_template))
        .route(
            "/api/speed/budget",
            get(design::budget).put(design::put_budget),
        )
        .route("/api/editor/cards", get(editor::cards))
        .route("/api/editor/preview/{sku}", get(editor::preview))
        .route(
            "/api/editor/journal/preview/{id}",
            get(layout::journal::preview),
        )
        .route("/api/journal/presets", get(layout::journal::presets))
        .route("/api/journal/skeleton", get(layout::journal::skeleton_doc))
        .route("/api/journal/upgrade", post(layout::journal::upgrade))
        .route(
            "/api/editor/drafts",
            get(editor::drafts).put(editor::put_draft),
        )
        .route("/api/editor/layout", get(layout::api::layout))
        .route("/api/editor/layout/slots", get(layout::api::slots))
        .route("/api/editor/layout/ops", post(layout::api::ops))
        .route("/api/editor/layout/undo", post(layout::api::undo))
        .route("/api/editor/layout/redo", post(layout::api::redo))
        .route("/api/editor/layout/history", get(layout::api::history))
        .route("/api/editor/layout/history/goto", post(layout::api::goto))
        .route("/api/editor/layout/guard", post(layout::release::report))
        .route(
            "/api/editor/layout/releases",
            get(layout::release::list).post(layout::release::publish),
        )
        .route(
            "/api/editor/layout/releases/{number}/restore",
            post(layout::release::restore),
        )
        .route("/api/editor/weigh", post(editor::weigh))
        .route("/api/editor/publications", post(editor::publish))
        .route("/api/editor/publications/rollback", post(editor::rollback))
        .route("/api/editor/templates", get(editor::category_templates))
        .route("/api/editor/metrika", get(editor::metrika))
        .route("/api/editor/lighthouse", post(editor::lighthouse))
        .route(
            "/api/editor/resources",
            get(editor_resources::list_resources),
        )
        .route(
            "/api/editor/resources/file",
            post(editor_resources::upload_file),
        )
        .route(
            "/api/editor/resources/motion",
            post(editor_resources::upload_motion),
        )
        .route(
            "/api/editor/resources/{id}/file",
            get(editor_resources::resource_file),
        )
        .route(
            "/api/editor/resources/{id}",
            delete(editor_resources::delete_resource),
        )
        .route("/api/editor/palette", post(editor_resources::save_palette))
        .route("/api/store", get(site::store))
        .route("/api/catalog/products", get(site::catalog_products))
        .route("/api/catalog/overrides", get(site::catalog_overrides))
        .route("/api/site/assets/{*path}", get(site::asset));
    #[cfg(debug_assertions)]
    {
        router = router.route("/api/orders/intake", post(orders::intake));
    }
    router = mount_dev(router);
    router
        .layer(axum::extract::DefaultBodyLimit::max(10 * 1024 * 1024 + 1))
        .layer(axum::middleware::map_response(security_headers))
        .with_state(state)
}

/// Constant-time comparison of the supplied CSRF token with the session's.
pub(crate) fn csrf_matches(supplied: &str, expected: &str) -> bool {
    use subtle::ConstantTimeEq;
    supplied.as_bytes().ct_eq(expected.as_bytes()).into()
}

#[cfg(test)]
mod csrf_tests {
    use super::csrf_matches;

    #[test]
    fn csrf_token_comparison() {
        assert!(csrf_matches("abc", "abc"));
        assert!(!csrf_matches("abc", "abd"));
        assert!(!csrf_matches("abc", "abcd"));
        assert!(!csrf_matches("", "abc"));
    }
}

/// Headers every `/api/*` response carries unless the handler set its own (the editor preview and
/// the asset proxy do). The admin API serves JSON and files, never a page that needs scripts, so
/// the default policy allows nothing and forbids framing.
pub const API_CSP: &str =
    "default-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

async fn security_headers(mut response: Response) -> Response {
    use axum::http::HeaderValue;
    let headers = response.headers_mut();
    let defaults: [(header::HeaderName, &'static str); 5] = [
        (header::CONTENT_SECURITY_POLICY, API_CSP),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "same-origin"),
        (header::STRICT_TRANSPORT_SECURITY, "max-age=31536000"),
        (header::X_FRAME_OPTIONS, "DENY"),
    ];
    for (name, value) in defaults {
        if !headers.contains_key(&name) {
            headers.insert(name, HeaderValue::from_static(value));
        }
    }
    response
}

pub use factor_crypto::{
    parse_factor_key, staff_runtime_ready, ARGON2_MEMORY_KIB, ARGON2_PARALLELISM, ARGON2_TIME,
    LOCKOUT_LIMIT, LOCKOUT_WINDOW_MS, PENDING_TTL_SECS, SESSION_ABSOLUTE_SECS, SESSION_TTL_SECS,
    STEP_UP_TTL_SECS,
};
pub use oauth::{
    authorization_request_url, load_release_oauth, providers_from_env as oauth_providers_from_env,
    read_oauth_secret_file, OauthConfigError, OauthProvider, GOOGLE_SECRET_FILE,
    YANDEX_SECRET_FILE,
};
pub use staff_auth::{
    bootstrap_owner, issue_owner_link, valid_client_ip_header, BootstrapError, BootstrapMaterial,
    OwnerLinkMaterial, StaffParams,
};

/// Shortest accepted adapter signing key, bytes. `ua-sig-v2` is the only authentication between the
/// BFF and the adapter, so a short or mistyped key must stop the start, not weaken it silently.
pub const MIN_SIGNING_KEY_BYTES: usize = 32;

/// Parses `UA_SIGNING_KEY`: hex, even length, at least 32 bytes (64 hex digits). Never panics.
pub fn parse_signing_key(hex_text: &str) -> Result<Vec<u8>, String> {
    let text = hex_text.trim();
    if text.is_empty() {
        return Err(
            "UA_SIGNING_KEY is required: 64 hex digits, for example `openssl rand -hex 32`".into(),
        );
    }
    let bytes = hex::decode(text).map_err(|_| {
        "UA_SIGNING_KEY must be hex digits only (0-9, a-f) with an even length".to_owned()
    })?;
    if bytes.len() < MIN_SIGNING_KEY_BYTES {
        return Err(format!(
            "UA_SIGNING_KEY is {} bytes: at least {MIN_SIGNING_KEY_BYTES} bytes (64 hex digits) are required, for example `openssl rand -hex 32`",
            bytes.len()
        ));
    }
    Ok(bytes)
}

pub fn configure_production_adapter(
    url: &str,
    key_id: &str,
    secret: &[u8],
) -> Result<Arc<dyn AdapterCall>, &'static str> {
    if key_id.is_empty() || secret.is_empty() {
        return Err("UA_SIGNING_KEY_ID and UA_SIGNING_KEY are required");
    }
    if secret.len() < MIN_SIGNING_KEY_BYTES {
        return Err("UA_SIGNING_KEY must be at least 32 bytes (64 hex digits)");
    }
    let key = SigningKey {
        id: key_id.to_owned(),
        secret: secret.to_owned(),
        not_before: 0,
        not_after: i64::MAX / 2,
    };
    let client = ProductionClient::new(url, SystemResolver, key)
        .map_err(|_| "UA_ADAPTER_URL must be https without userinfo")?;
    Ok(Arc::new(client))
}

pub const ADMIN_EXPECTS: &str = ADMIN_PROTOCOL;

#[allow(dead_code)]
fn _client_error_is_used(err: ClientError) -> ClientError {
    err
}

#[allow(unused_variables)]
fn _request_unused(request: Request) {}

#[cfg(test)]
mod production_adapter_tests {
    use super::configure_production_adapter;

    #[test]
    fn ua_sa_release_adapter_uses_production_client() {
        let secret = vec![0x11; 32];
        assert!(configure_production_adapter("https://adapter.example", "bff", &secret).is_ok());
        assert!(configure_production_adapter("http://adapter.example", "bff", &secret).is_err());
        assert!(configure_production_adapter("https://adapter.example", "", &secret).is_err());
    }
}
