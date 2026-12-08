//! Staff accounts, sessions, and mandatory second factors.
//!
//! A full session exists only after a password and a confirmed TOTP, passkey,
//! or unused recovery code. Adding or removing a factor, or another staff
//! member, requires a second factor from the last few minutes.

use crate::factor_crypto::{
    decrypt_secret, encrypt_secret, hash_password, new_recovery_codes, qr_svg, random_bytes,
    recovery_hash, recovery_hash_matches, valid_login, valid_passkey_label, valid_password,
    verify_password, LOCKOUT_LIMIT, LOCKOUT_WINDOW_MS, PENDING_TTL_SECS, RECOVERY_CODE_COUNT,
    SESSION_ABSOLUTE_SECS, SESSION_TTL_SECS, STEP_UP_TTL_SECS,
};
use crate::passkey::{
    begin_authentication, begin_registration, complete_authentication, complete_registration,
    passkey_id, Ceremony, PasskeyFail,
};
use crate::AppState;
use admin_core::{accept_totp, otpauth_uri, Role};
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{header, HeaderMap, HeaderName, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use tokio::sync::Barrier;
use uuid::Uuid;
use webauthn_rs::prelude::{Passkey, Webauthn, WebauthnBuilder};

const INVALID_DETAIL: &str = "invalid credentials";

pub struct StaffParams {
    pub factor_key: [u8; 32],
    pub rp_id: String,
    pub origin: String,
    pub lockout_limit: i64,
    pub lockout_window_ms: i64,
    pub session_ttl_secs: i64,
    pub step_up_ttl_secs: i64,
    pub pending_ttl_secs: i64,
    pub absolute_ttl_secs: i64,
    pub password_login: bool,
    pub oauth: Vec<crate::oauth::OauthProvider>,
    pub overlap: Option<Arc<Barrier>>,
    pub client_ip_header: Option<String>,
    pub trusted_proxy_ips: Vec<IpAddr>,
}

impl StaffParams {
    pub fn production(
        factor_key: [u8; 32],
        rp_id: String,
        origin: String,
        client_ip_header: String,
    ) -> Self {
        Self {
            factor_key,
            rp_id,
            origin,
            lockout_limit: LOCKOUT_LIMIT,
            lockout_window_ms: LOCKOUT_WINDOW_MS,
            session_ttl_secs: SESSION_TTL_SECS,
            step_up_ttl_secs: STEP_UP_TTL_SECS,
            pending_ttl_secs: PENDING_TTL_SECS,
            absolute_ttl_secs: SESSION_ABSOLUTE_SECS,
            password_login: false,
            oauth: Vec::new(),
            overlap: None,
            client_ip_header: Some(client_ip_header),
            trusted_proxy_ips: Vec::new(),
        }
    }
}

pub fn valid_client_ip_header(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.chars().any(char::is_whitespace)
        && HeaderName::try_from(name).is_ok()
}

pub(crate) struct StaffEngine {
    factor_key: [u8; 32],
    webauthn: Webauthn,
    dummy_phc: String,
    lockout_limit: i64,
    lockout_window_ms: i64,
    session_ttl: i64,
    step_up_ttl: i64,
    pending_ttl: i64,
    absolute_ttl: i64,
    password_login: bool,
    oauth: Vec<crate::oauth::OauthProvider>,
    overlap: Option<Arc<Barrier>>,
    client_ip_header: Option<HeaderName>,
    trusted_proxy_ips: Vec<IpAddr>,
    ceremonies: Mutex<HashMap<String, StoredCeremony>>,
}

struct StoredCeremony {
    expires_at: i64,
    body: Ceremony,
}

#[derive(Debug)]
pub struct BootstrapMaterial {
    pub otpauth_uri: String,
    pub recovery_codes: Vec<String>,
}

#[derive(Debug)]
pub enum BootstrapError {
    InvalidLogin,
    InvalidPassword,
    AlreadyExists,
    Unavailable,
    InvalidProvider,
    OwnerMissing,
}

struct Account {
    id: String,
    password_phc: String,
    disabled: bool,
}

struct Pending {
    staff_id: String,
    login: String,
    role: Role,
}

pub(crate) async fn prepare(params: StaffParams) -> Result<Arc<StaffEngine>, &'static str> {
    let origin = url::Url::parse(&params.origin).map_err(|_| "staff origin is not a URL")?;
    let webauthn = WebauthnBuilder::new(&params.rp_id, &origin)
        .map_err(|_| "staff rp id is not an effective domain of the origin")?
        .rp_name("Stol")
        .build()
        .map_err(|_| "staff webauthn configuration was rejected")?;
    let dummy_password = hex::encode(random_bytes(32));
    let dummy_phc = tokio::task::spawn_blocking(move || hash_password(&dummy_password))
        .await
        .map_err(|_| "staff password hasher failed")?
        .map_err(|_| "staff password hasher failed")?;
    let client_ip_header = match params.client_ip_header {
        Some(name) if valid_client_ip_header(&name) => Some(
            HeaderName::try_from(name)
                .map_err(|_| "staff client IP header is not a header name")?,
        ),
        Some(_) => return Err("staff client IP header is not a header name"),
        None => None,
    };
    Ok(Arc::new(StaffEngine {
        factor_key: params.factor_key,
        webauthn,
        dummy_phc,
        lockout_limit: params.lockout_limit,
        lockout_window_ms: params.lockout_window_ms,
        session_ttl: params.session_ttl_secs,
        step_up_ttl: params.step_up_ttl_secs,
        pending_ttl: params.pending_ttl_secs,
        absolute_ttl: params.absolute_ttl_secs,
        password_login: params.password_login,
        oauth: params.oauth,
        overlap: params.overlap,
        client_ip_header,
        trusted_proxy_ips: params.trusted_proxy_ips,
        ceremonies: Mutex::new(HashMap::new()),
    }))
}

pub async fn bootstrap_owner(
    pool: &PgPool,
    factor_key: &[u8; 32],
    login: &str,
    password: &str,
) -> Result<BootstrapMaterial, BootstrapError> {
    if !valid_login(login) {
        return Err(BootstrapError::InvalidLogin);
    }
    if !valid_password(password) {
        return Err(BootstrapError::InvalidPassword);
    }
    let password = password.to_owned();
    let password_phc = tokio::task::spawn_blocking(move || hash_password(&password))
        .await
        .map_err(|_| BootstrapError::Unavailable)?
        .map_err(|_| BootstrapError::Unavailable)?;
    let staff_id = Uuid::new_v4().to_string();
    let secret = random_bytes(20);
    let uri = otpauth_uri(login, &secret);
    let codes = new_recovery_codes();
    let (nonce, ciphertext) = encrypt_secret(factor_key, staff_id.as_bytes(), &secret)
        .map_err(|_| BootstrapError::Unavailable)?;
    let hashes: Vec<[u8; 32]> = codes
        .iter()
        .map(|code| recovery_hash(factor_key, code))
        .collect();
    let mut tx = pool
        .begin()
        .await
        .map_err(|_| BootstrapError::Unavailable)?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(8_142_016_i64)
        .execute(&mut *tx)
        .await
        .map_err(|_| BootstrapError::Unavailable)?;
    let existing: i64 = sqlx::query_scalar("SELECT count(*) FROM staff_accounts")
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| BootstrapError::Unavailable)?;
    if existing > 0 {
        return Err(BootstrapError::AlreadyExists);
    }
    let now = crate::now_secs();
    let site_user_id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO staff_accounts (id, login, role, password_phc, disabled, created_at, site_user_id) VALUES ($1,$2,'owner',$3,FALSE,$4,$5)",
    )
    .bind(&staff_id)
    .bind(login)
    .bind(&password_phc)
    .bind(now)
    .bind(&site_user_id)
    .execute(&mut *tx)
    .await
    .map_err(|_| BootstrapError::Unavailable)?;
    sqlx::query(
        "INSERT INTO totp_factors (id, staff_id, secret_nonce, secret_ciphertext, confirmed, created_at) VALUES ($1,$2,$3,$4,TRUE,$5)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&staff_id)
    .bind(&nonce)
    .bind(&ciphertext)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(|_| BootstrapError::Unavailable)?;
    for hash in &hashes {
        sqlx::query(
            "INSERT INTO recovery_codes (id, staff_id, code_hash, used_at) VALUES ($1,$2,$3,NULL)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&staff_id)
        .bind(hash.as_slice())
        .execute(&mut *tx)
        .await
        .map_err(|_| BootstrapError::Unavailable)?;
    }
    audit_tx(&mut tx, login, "auth.enroll", "totp", "ok")
        .await
        .map_err(|_| BootstrapError::Unavailable)?;
    tx.commit().await.map_err(|_| BootstrapError::Unavailable)?;
    Ok(BootstrapMaterial {
        otpauth_uri: uri,
        recovery_codes: codes,
    })
}

pub struct OwnerLinkMaterial {
    pub token: String,
    pub provider: String,
    pub expires_at: i64,
}

pub async fn issue_owner_link(
    pool: &PgPool,
    factor_key: &[u8; 32],
    provider: &str,
) -> Result<OwnerLinkMaterial, BootstrapError> {
    if provider != "yandex" && provider != "google" {
        return Err(BootstrapError::InvalidProvider);
    }
    let token = crate::oauth::new_owner_token();
    let expires_at = crate::now_secs().saturating_add(30 * 60);
    let mut tx = pool
        .begin()
        .await
        .map_err(|_| BootstrapError::Unavailable)?;
    let owner: Option<String> = sqlx::query_scalar(
        "SELECT id FROM staff_accounts WHERE role = 'owner' AND disabled = FALSE ORDER BY created_at LIMIT 1",
    )
    .fetch_optional(&mut *tx)
    .await
    .map_err(|_| BootstrapError::Unavailable)?;
    if owner.is_none() {
        return Err(BootstrapError::OwnerMissing);
    }
    sqlx::query(
        "INSERT INTO owner_links (id, token_hash, provider, expires_at, consumed_at) VALUES ($1,$2,$3,$4,NULL)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(recovery_hash(factor_key, &token).as_slice())
    .bind(provider)
    .bind(expires_at)
    .execute(&mut *tx)
    .await
    .map_err(|_| BootstrapError::Unavailable)?;
    tx.commit().await.map_err(|_| BootstrapError::Unavailable)?;
    Ok(OwnerLinkMaterial {
        token,
        provider: provider.to_owned(),
        expires_at,
    })
}

pub async fn mode(State(state): State<AppState>) -> Response {
    let mode = if demo_mounted(&state) {
        "demo"
    } else if state.staff.is_some() {
        "staff"
    } else {
        "unavailable"
    };
    let (providers, password) = state
        .staff
        .as_ref()
        .map(|engine| (engine.provider_names(), engine.password_login_enabled()))
        .unwrap_or_else(|| (Vec::new(), false));
    Json(json!({ "mode": mode, "providers": providers, "password": password })).into_response()
}

pub async fn login(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let Some(engine) = state.staff.as_ref() else {
        return not_configured();
    };
    if !engine.password_login_enabled() {
        return not_configured();
    }
    let _ignored_role = body.get("role");
    if let Err(response) = crate::require_origin(&state, &headers) {
        return response;
    }
    let login = body.get("login").and_then(Value::as_str).unwrap_or("");
    let password = body.get("password").and_then(Value::as_str).unwrap_or("");
    let account = match lookup_account(&state.pool, login).await {
        Ok(account) => account,
        Err(response) => return response,
    };
    let actor = account
        .as_ref()
        .map(|_| login.to_owned())
        .unwrap_or_else(|| "unknown".into());
    let account_key = match &account {
        Some(account) => format!("account:{}", account.id),
        None => format!("login:{}", hex::encode(Sha256::digest(login.as_bytes()))),
    };
    let ip = match engine.client_ip(&headers, addr) {
        Ok(ip) => ip,
        Err(response) => return response,
    };
    let subject = pair_subject(&account_key, &ip);
    let phc = account
        .as_ref()
        .map(|account| account.password_phc.clone())
        .unwrap_or_else(|| engine.dummy_phc.clone());
    let check = if valid_password(password) {
        password.to_owned()
    } else {
        "invalid-password".into()
    };
    let verified = tokio::task::spawn_blocking(move || verify_password(&phc, &check))
        .await
        .unwrap_or(false);
    let password_ok =
        verified && valid_password(password) && account.as_ref().is_some_and(|item| !item.disabled);
    let mut tx = match state.pool.begin().await {
        Ok(tx) => tx,
        Err(response) => return response_from_db(response),
    };
    if lock_subject(&mut tx, &subject).await.is_err() {
        return unavailable();
    }
    let now_ms = crate::now_millis();
    let failures = match pair_pressure(&mut tx, &subject, now_ms, engine).await {
        Ok(count) => count,
        Err(response) => return response,
    };
    let locked = failures >= engine.lockout_limit;
    if locked || !password_ok {
        if record_limited_failure(
            &mut tx,
            "pair",
            &subject,
            now_ms,
            failures,
            engine.lockout_window_ms,
        )
        .await
        .is_err()
            || tx.commit().await.is_err()
        {
            return unavailable();
        }
        return audited_failure(
            &state,
            &actor,
            "auth.login",
            if locked { "locked" } else { "password" },
        )
        .await;
    }
    let Some(account) = account else {
        return audited_failure(&state, "unknown", "auth.login", "password").await;
    };
    // A correct password does not clear the shared counter. Factor and step-up
    // failures stay until a second factor succeeds or the window expires.
    let (totp, passkeys) = match factor_counts(&mut tx, &account.id).await {
        Ok(counts) => counts,
        Err(response) => return response,
    };
    let purpose = if totp || passkeys > 0 {
        "second_factor"
    } else {
        "enroll"
    };
    let pending_id = Uuid::new_v4().to_string();
    let csrf = Uuid::new_v4().to_string();
    let expires = crate::now_secs().saturating_add(engine.pending_ttl);
    if sqlx::query("DELETE FROM sessions WHERE staff_id = $1")
        .bind(&account.id)
        .execute(&mut *tx)
        .await
        .is_err()
        || sqlx::query("DELETE FROM pending_logins WHERE staff_id = $1")
            .bind(&account.id)
            .execute(&mut *tx)
            .await
            .is_err()
        || sqlx::query(
            "INSERT INTO pending_logins (id, staff_id, csrf_token, purpose, expires_at) VALUES ($1,$2,$3,$4,$5)",
        )
        .bind(&pending_id)
        .bind(&account.id)
        .bind(&csrf)
        .bind(purpose)
        .bind(expires)
        .execute(&mut *tx)
        .await
        .is_err()
    {
        return unavailable();
    }
    if audit_tx(&mut tx, &actor, "auth.login", "password", "challenge")
        .await
        .is_err()
        || tx.commit().await.is_err()
    {
        return unavailable();
    }
    let mut methods = Vec::new();
    if totp {
        methods.push("totp");
    }
    if passkeys > 0 {
        methods.push("passkey");
    }
    json_cookies(
        StatusCode::OK,
        json!({
            "status": purpose,
            "methods": methods,
            "csrf_token": csrf,
        }),
        &[
            host_cookie("__Host-ua_pending", &pending_id, engine.pending_ttl),
            clear_cookie("__Host-ua_session"),
        ],
    )
}

pub async fn totp(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    finish_totp_login(
        &state,
        addr,
        &headers,
        body.get("code").and_then(Value::as_str).unwrap_or(""),
        false,
    )
    .await
}

pub async fn step_up_totp(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    finish_totp_login(
        &state,
        addr,
        &headers,
        body.get("code").and_then(Value::as_str).unwrap_or(""),
        true,
    )
    .await
}

pub async fn recovery(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let Some(engine) = state.staff.as_ref() else {
        return not_configured();
    };
    let pending = match require_pending(&state, &headers, "second_factor").await {
        Ok(pending) => pending,
        Err(response) => return response,
    };
    let code = body.get("code").and_then(Value::as_str).unwrap_or("");
    let ip = match engine.client_ip(&headers, addr) {
        Ok(ip) => ip,
        Err(response) => return response,
    };
    let subject = pair_subject(&format!("account:{}", pending.staff_id), &ip);
    let rows = match sqlx::query_as::<_, (String, Vec<u8>)>(
        "SELECT id, code_hash FROM recovery_codes WHERE staff_id = $1 AND used_at IS NULL",
    )
    .bind(&pending.staff_id)
    .fetch_all(&state.pool)
    .await
    {
        Ok(rows) => rows,
        Err(_) => return unavailable(),
    };
    let mut matched = None;
    for (id, hash) in &rows {
        if recovery_hash_matches(&engine.factor_key, code, hash) {
            matched = Some(id.clone());
        }
    }
    let Some(code_id) = matched else {
        return record_factor_failure(&state, engine, &pending, &ip, "auth.recovery", "recovery")
            .await;
    };
    let mut tx = match state.pool.begin().await {
        Ok(tx) => tx,
        Err(_) => return unavailable(),
    };
    if let Some(barrier) = &engine.overlap {
        barrier.wait().await;
    }
    if lock_subject(&mut tx, &subject).await.is_err() {
        return unavailable();
    }
    let count = match pair_pressure(&mut tx, &subject, crate::now_millis(), engine).await {
        Ok(count) => count,
        Err(response) => return response,
    };
    if count >= engine.lockout_limit {
        return fail_open(
            tx,
            &state,
            &pending.login,
            &subject,
            count,
            engine.lockout_limit,
            "auth.recovery",
            "locked",
        )
        .await;
    }
    let updated: Option<String> = match sqlx::query_scalar(
        "UPDATE recovery_codes SET used_at = $1 WHERE id = $2 AND used_at IS NULL RETURNING id",
    )
    .bind(crate::now_secs())
    .bind(&code_id)
    .fetch_optional(&mut *tx)
    .await
    {
        Ok(updated) => updated,
        Err(_) => return unavailable(),
    };
    if updated.is_none() {
        return fail_open(
            tx,
            &state,
            &pending.login,
            &subject,
            count,
            engine.lockout_limit,
            "auth.recovery",
            "recovery",
        )
        .await;
    }
    if clear_pair(&mut tx, &subject).await.is_err() {
        return unavailable();
    }
    let (session_id, _csrf) = match open_session(
        &mut tx,
        &pending,
        engine.session_ttl,
        engine.absolute_ttl,
        engine.step_up_ttl,
    )
    .await
    {
        Ok(session) => session,
        Err(response) => return response,
    };
    if audit_tx(&mut tx, &pending.login, "auth.recovery", "recovery", "ok")
        .await
        .is_err()
        || tx.commit().await.is_err()
    {
        return unavailable();
    }
    no_content_cookies(&[
        host_cookie("__Host-ua_session", &session_id, engine.session_ttl),
        clear_cookie("__Host-ua_pending"),
    ])
}

pub async fn passkey_options(State(state): State<AppState>, headers: HeaderMap) -> Response {
    authentication_options(&state, &headers, false).await
}

pub async fn step_up_passkey_options(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Response {
    authentication_options(&state, &headers, true).await
}

pub async fn passkey_finish(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    finish_passkey(&state, addr, &headers, &body, false).await
}

pub async fn step_up_passkey(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    finish_passkey(&state, addr, &headers, &body, true).await
}

pub async fn factors(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(staff) = crate::load_session(&state, &headers).await else {
        return unauthenticated();
    };
    let Some(staff_id) = staff.staff_id.as_deref() else {
        return unauthenticated();
    };
    let (totp, passkeys, recovery_remaining) = match factor_view(&state.pool, staff_id).await {
        Ok(view) => view,
        Err(response) => return response,
    };
    Json(json!({
        "login": staff.actor,
        "role": staff.role.as_str(),
        "totp": totp,
        "passkeys": passkeys,
        "recovery_remaining": recovery_remaining,
        "step_up": staff.step_up_until >= crate::now_secs(),
    }))
    .into_response()
}

pub async fn totp_enroll_start(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(engine) = state.staff.as_ref() else {
        return not_configured();
    };
    let gate = match require_enroll(&state, &headers).await {
        Ok(gate) => gate,
        Err(response) => return response,
    };
    let secret = random_bytes(20);
    let (nonce, ciphertext) =
        match encrypt_secret(&engine.factor_key, gate.staff_id.as_bytes(), &secret) {
            Ok(sealed) => sealed,
            Err(_) => return unavailable(),
        };
    let uri = otpauth_uri(&gate.login, &secret);
    let svg = match qr_svg(&uri) {
        Ok(svg) => svg,
        Err(_) => return unavailable(),
    };
    if sqlx::query("DELETE FROM totp_factors WHERE staff_id = $1 AND confirmed = FALSE")
        .bind(&gate.staff_id)
        .execute(&state.pool)
        .await
        .is_err()
        || sqlx::query(
            "INSERT INTO totp_factors (id, staff_id, secret_nonce, secret_ciphertext, confirmed, created_at) VALUES ($1,$2,$3,$4,FALSE,$5)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&gate.staff_id)
        .bind(&nonce)
        .bind(&ciphertext)
        .bind(crate::now_secs())
        .execute(&state.pool)
        .await
        .is_err()
    {
        return unavailable();
    }
    Json(json!({ "otpauth_uri": uri, "qr_svg": svg })).into_response()
}

pub async fn totp_enroll_finish(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let Some(engine) = state.staff.as_ref() else {
        return not_configured();
    };
    let gate = match require_enroll(&state, &headers).await {
        Ok(gate) => gate,
        Err(response) => return response,
    };
    let code = body.get("code").and_then(Value::as_str).unwrap_or("");
    let factor = match sqlx::query_as::<_, (String, Vec<u8>, Vec<u8>)>(
        "SELECT id, secret_nonce, secret_ciphertext FROM totp_factors WHERE staff_id = $1 AND confirmed = FALSE ORDER BY created_at DESC LIMIT 1",
    )
    .bind(&gate.staff_id)
    .fetch_optional(&state.pool)
    .await
    {
        Ok(Some(factor)) => factor,
        Ok(None) => return invalid(),
        Err(_) => return unavailable(),
    };
    let Some(secret) = decrypt_secret(
        &engine.factor_key,
        gate.staff_id.as_bytes(),
        &factor.1,
        &factor.2,
    ) else {
        return invalid();
    };
    let Some(step) = accept_totp(&secret, code, crate::now_secs().max(0) as u64, &[]) else {
        return invalid();
    };
    let mut tx = match state.pool.begin().await {
        Ok(tx) => tx,
        Err(_) => return unavailable(),
    };
    let inserted: Option<i64> = match sqlx::query_scalar(
        "INSERT INTO totp_used_steps (factor_id, step) VALUES ($1,$2) ON CONFLICT DO NOTHING RETURNING step",
    )
    .bind(&factor.0)
    .bind(step as i64)
    .fetch_optional(&mut *tx)
    .await
    {
        Ok(inserted) => inserted,
        Err(_) => return unavailable(),
    };
    if inserted.is_none() {
        return invalid();
    }
    if sqlx::query("UPDATE totp_factors SET confirmed = TRUE WHERE id = $1")
        .bind(&factor.0)
        .execute(&mut *tx)
        .await
        .is_err()
        || sqlx::query("DELETE FROM totp_factors WHERE staff_id = $1 AND id <> $2")
            .bind(&gate.staff_id)
            .bind(&factor.0)
            .execute(&mut *tx)
            .await
            .is_err()
    {
        return unavailable();
    }
    let codes = match ensure_recovery_codes(&mut tx, engine, &gate.staff_id).await {
        Ok(codes) => codes,
        Err(response) => return response,
    };
    if audit_tx(&mut tx, &gate.login, "auth.enroll", "totp", "ok")
        .await
        .is_err()
    {
        return unavailable();
    }
    let active = match staff_is_active(&mut tx, &gate.staff_id).await {
        Ok(active) => active,
        Err(response) => return response,
    };
    let session = if gate.pending && active {
        match open_session_parts(
            &mut tx,
            &gate.login,
            gate.role,
            &gate.staff_id,
            engine.session_ttl,
            engine.absolute_ttl,
            engine.step_up_ttl,
        )
        .await
        {
            Ok(session) => Some(session),
            Err(response) => return response,
        }
    } else {
        None
    };
    if tx.commit().await.is_err() {
        return unavailable();
    }
    let body = json!({ "recovery_codes": codes });
    if let Some((session_id, _)) = session {
        json_cookies(
            StatusCode::OK,
            body,
            &[
                host_cookie("__Host-ua_session", &session_id, engine.session_ttl),
                clear_cookie("__Host-ua_pending"),
            ],
        )
    } else {
        Json(body).into_response()
    }
}

pub async fn passkey_register_options(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Response {
    let Some(engine) = state.staff.as_ref() else {
        return not_configured();
    };
    let gate = match require_enroll(&state, &headers).await {
        Ok(gate) => gate,
        Err(response) => return response,
    };
    let exclude = match credential_ids(&state.pool, &gate.staff_id).await {
        Ok(ids) => ids,
        Err(response) => return response,
    };
    let Ok(user_id) = Uuid::parse_str(&gate.staff_id) else {
        return unavailable();
    };
    let Ok((json, ceremony)) = begin_registration(&engine.webauthn, user_id, &gate.login, exclude)
    else {
        return unavailable();
    };
    engine.remember(
        &format!("{}:register", gate.staff_id),
        Ceremony::Register(ceremony),
        crate::now_secs().saturating_add(engine.pending_ttl),
    );
    Json(json).into_response()
}

pub async fn passkey_register(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let Some(engine) = state.staff.as_ref() else {
        return not_configured();
    };
    let gate = match require_enroll(&state, &headers).await {
        Ok(gate) => gate,
        Err(response) => return response,
    };
    let Some(Ceremony::Register(ceremony)) = engine.take(&format!("{}:register", gate.staff_id))
    else {
        return invalid();
    };
    let (label, credential) = split_credential(&body);
    let label = if valid_passkey_label(&label) {
        label
    } else {
        "Passkey".into()
    };
    let passkey = match complete_registration(&engine.webauthn, &credential, &ceremony) {
        Ok(passkey) => passkey,
        Err(fail) => return enroll_fail(&state, &gate.login, fail).await,
    };
    let mut tx = match state.pool.begin().await {
        Ok(tx) => tx,
        Err(_) => return unavailable(),
    };
    if insert_passkey(&mut tx, &gate.staff_id, &label, &passkey)
        .await
        .is_err()
    {
        return unavailable();
    }
    let codes = match ensure_recovery_codes(&mut tx, engine, &gate.staff_id).await {
        Ok(codes) => codes,
        Err(response) => return response,
    };
    if audit_tx(&mut tx, &gate.login, "auth.enroll", "passkey", "ok")
        .await
        .is_err()
    {
        return unavailable();
    }
    let active = match staff_is_active(&mut tx, &gate.staff_id).await {
        Ok(active) => active,
        Err(response) => return response,
    };
    let session = if gate.pending && active {
        match open_session_parts(
            &mut tx,
            &gate.login,
            gate.role,
            &gate.staff_id,
            engine.session_ttl,
            engine.absolute_ttl,
            engine.step_up_ttl,
        )
        .await
        {
            Ok(session) => Some(session),
            Err(response) => return response,
        }
    } else {
        None
    };
    if tx.commit().await.is_err() {
        return unavailable();
    }
    let body = json!({ "recovery_codes": codes });
    if let Some((session_id, _)) = session {
        json_cookies(
            StatusCode::OK,
            body,
            &[
                host_cookie("__Host-ua_session", &session_id, engine.session_ttl),
                clear_cookie("__Host-ua_pending"),
            ],
        )
    } else {
        Json(body).into_response()
    }
}

pub async fn totp_revoke(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(engine) = state.staff.as_ref() else {
        return not_configured();
    };
    let staff = match require_owner_or_self(&state, &headers, false).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    let staff_id = staff.staff_id.clone().unwrap_or_default();
    let mut tx = match state.pool.begin().await {
        Ok(tx) => tx,
        Err(_) => return unavailable(),
    };
    let (totp, _) = match factor_counts(&mut tx, &staff_id).await {
        Ok(counts) => counts,
        Err(response) => return response,
    };
    if !totp {
        return not_found();
    }
    if let Some(barrier) = &engine.overlap {
        barrier.wait().await;
    }
    if lock_staff_row(&mut tx, &staff_id).await.is_err() {
        return unavailable();
    }
    let (totp, passkeys) = match factor_counts(&mut tx, &staff_id).await {
        Ok(counts) => counts,
        Err(response) => return response,
    };
    if !totp {
        return not_found();
    }
    if passkeys == 0 {
        return last_factor();
    }
    if sqlx::query("DELETE FROM totp_factors WHERE staff_id = $1")
        .bind(&staff_id)
        .execute(&mut *tx)
        .await
        .is_err()
        || audit_tx(&mut tx, &staff.actor, "auth.revoke", "totp", "ok")
            .await
            .is_err()
        || tx.commit().await.is_err()
    {
        return unavailable();
    }
    StatusCode::NO_CONTENT.into_response()
}

pub async fn passkey_revoke(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let Some(engine) = state.staff.as_ref() else {
        return not_configured();
    };
    let staff = match require_owner_or_self(&state, &headers, false).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    let staff_id = staff.staff_id.clone().unwrap_or_default();
    let mut tx = match state.pool.begin().await {
        Ok(tx) => tx,
        Err(_) => return unavailable(),
    };
    let owned: Option<String> = match active_passkey(&mut tx, &id, &staff_id).await {
        Ok(owned) => owned,
        Err(response) => return response,
    };
    if owned.is_none() {
        return not_found();
    }
    if let Some(barrier) = &engine.overlap {
        barrier.wait().await;
    }
    if lock_staff_row(&mut tx, &staff_id).await.is_err() {
        return unavailable();
    }
    let owned: Option<String> = match active_passkey(&mut tx, &id, &staff_id).await {
        Ok(owned) => owned,
        Err(response) => return response,
    };
    if owned.is_none() {
        return not_found();
    }
    let (totp, passkeys) = match factor_counts(&mut tx, &staff_id).await {
        Ok(counts) => counts,
        Err(response) => return response,
    };
    let remaining = i64::from(totp) + passkeys;
    if remaining <= 1 {
        return last_factor();
    }
    if sqlx::query("UPDATE passkeys SET revoked_at = $1 WHERE id = $2")
        .bind(crate::now_secs())
        .bind(&id)
        .execute(&mut *tx)
        .await
        .is_err()
        || audit_tx(&mut tx, &staff.actor, "auth.revoke", "passkey", "ok")
            .await
            .is_err()
        || tx.commit().await.is_err()
    {
        return unavailable();
    }
    StatusCode::NO_CONTENT.into_response()
}

pub async fn recovery_regenerate(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(engine) = state.staff.as_ref() else {
        return not_configured();
    };
    let staff = match require_owner_or_self(&state, &headers, false).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    let staff_id = staff.staff_id.clone().unwrap_or_default();
    let codes = new_recovery_codes();
    let hashes: Vec<[u8; 32]> = codes
        .iter()
        .map(|code| recovery_hash(&engine.factor_key, code))
        .collect();
    let mut tx = match state.pool.begin().await {
        Ok(tx) => tx,
        Err(_) => return unavailable(),
    };
    if sqlx::query("DELETE FROM recovery_codes WHERE staff_id = $1")
        .bind(&staff_id)
        .execute(&mut *tx)
        .await
        .is_err()
    {
        return unavailable();
    }
    for hash in &hashes {
        if sqlx::query(
            "INSERT INTO recovery_codes (id, staff_id, code_hash, used_at) VALUES ($1,$2,$3,NULL)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&staff_id)
        .bind(hash.as_slice())
        .execute(&mut *tx)
        .await
        .is_err()
        {
            return unavailable();
        }
    }
    if audit_tx(
        &mut tx,
        &staff.actor,
        "auth.recovery",
        "recovery",
        "regenerated",
    )
    .await
    .is_err()
        || tx.commit().await.is_err()
    {
        return unavailable();
    }
    Json(json!({ "recovery_codes": codes })).into_response()
}

pub async fn list_staff(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(staff) = crate::load_session(&state, &headers).await else {
        return unauthenticated();
    };
    if staff.staff_id.is_none() {
        return unauthenticated();
    }
    if !staff.role.allows("staff.manage") {
        return forbidden(&state, &staff.actor).await;
    }
    let rows = match sqlx::query_as::<_, (String, String, String)>(
        "SELECT id, login, role FROM staff_accounts ORDER BY login",
    )
    .fetch_all(&state.pool)
    .await
    {
        Ok(rows) => rows,
        Err(_) => return unavailable(),
    };
    let mut staff_rows = Vec::new();
    for (id, login, role) in rows {
        let (totp, passkeys) = match factor_counts_pool(&state.pool, &id).await {
            Ok(counts) => counts,
            Err(response) => return response,
        };
        staff_rows.push(json!({
            "id": id,
            "login": login,
            "role": role,
            "factor_count": i64::from(totp) + passkeys,
        }));
    }
    Json(json!({ "staff": staff_rows })).into_response()
}

pub async fn create_staff(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let staff = match require_owner_or_self(&state, &headers, true).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    if !staff.role.allows("staff.manage") {
        return forbidden(&state, &staff.actor).await;
    }
    if staff.step_up_until < crate::now_secs() {
        return step_up_required();
    }
    let login = body.get("login").and_then(Value::as_str).unwrap_or("");
    let role = body
        .get("role")
        .and_then(Value::as_str)
        .and_then(Role::parse);
    let password = body.get("password").and_then(Value::as_str).unwrap_or("");
    let Some(role) = role else {
        return invalid_payload();
    };
    if let Err(response) = guard_owner_authority(staff.role, None, Some(role)) {
        return response;
    }
    if !valid_login(login) || !valid_password(password) {
        return invalid_payload();
    }
    let password = password.to_owned();
    let password_phc = match tokio::task::spawn_blocking(move || hash_password(&password)).await {
        Ok(Ok(phc)) => phc,
        _ => return unavailable(),
    };
    let id = Uuid::new_v4().to_string();
    let site_user_id = Uuid::new_v4().to_string();
    let inserted = sqlx::query(
        "INSERT INTO staff_accounts (id, login, role, password_phc, disabled, created_at, site_user_id) VALUES ($1,$2,$3,$4,FALSE,$5,$6)",
    )
    .bind(&id)
    .bind(login)
    .bind(role.as_str())
    .bind(&password_phc)
    .bind(crate::now_secs())
    .bind(&site_user_id)
    .execute(&state.pool)
    .await;
    if inserted.is_err() {
        return invalid_payload();
    }
    if crate::record(&state, &staff.actor, "auth.staff", &id, None, "created")
        .await
        .is_err()
    {
        return unavailable();
    }
    if sync_staff_mirror(
        &state,
        staff.staff_id.as_deref().unwrap_or(""),
        &id,
        Some(role),
        signed_step_up_at(&state, staff.step_up_until),
    )
    .await
    .is_err()
    {
        let _ = sqlx::query("DELETE FROM staff_accounts WHERE id = $1")
            .bind(&id)
            .execute(&state.pool)
            .await;
        return unavailable();
    }
    (
        StatusCode::CREATED,
        Json(json!({ "id": id, "login": login, "role": role.as_str() })),
    )
        .into_response()
}

pub async fn remove_staff(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let staff = match require_owner_or_self(&state, &headers, true).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    if !staff.role.allows("staff.manage") {
        return forbidden(&state, &staff.actor).await;
    }
    if staff.step_up_until < crate::now_secs() {
        return step_up_required();
    }
    if staff.staff_id.as_deref() == Some(id.as_str()) {
        return problem(
            409,
            "self_remove",
            "Self remove",
            "a staff member cannot remove their own account",
        );
    }
    let mut tx = match state.pool.begin().await {
        Ok(tx) => tx,
        Err(_) => return unavailable(),
    };
    let target: Option<(String, String)> =
        match sqlx::query_as("SELECT login, role FROM staff_accounts WHERE id = $1")
            .bind(&id)
            .fetch_optional(&mut *tx)
            .await
        {
            Ok(target) => target,
            Err(_) => return unavailable(),
        };
    let Some((_login, target_role)) = target else {
        return not_found();
    };
    if let Err(response) = guard_owner_authority(staff.role, Role::parse(&target_role), None) {
        return response;
    }
    if let Err(response) = guard_last_administrator(&mut tx, &id, None).await {
        return response;
    }
    if let Err(response) = guard_last_owner(&mut tx, &id, None).await {
        return response;
    }
    if sync_staff_mirror(
        &state,
        staff.staff_id.as_deref().unwrap_or(""),
        &id,
        None,
        signed_step_up_at(&state, staff.step_up_until),
    )
    .await
    .is_err()
    {
        return unavailable();
    }
    if sqlx::query("DELETE FROM sessions WHERE staff_id = $1")
        .bind(&id)
        .execute(&mut *tx)
        .await
        .is_err()
        || sqlx::query("DELETE FROM staff_accounts WHERE id = $1")
            .bind(&id)
            .execute(&mut *tx)
            .await
            .is_err()
        || audit_tx(&mut tx, &staff.actor, "auth.staff", &id, "removed")
            .await
            .is_err()
        || tx.commit().await.is_err()
    {
        return unavailable();
    }
    StatusCode::NO_CONTENT.into_response()
}

pub async fn change_role(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let staff = match require_owner_or_self(&state, &headers, true).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    if !staff.role.allows("staff.manage") {
        return forbidden(&state, &staff.actor).await;
    }
    if staff.step_up_until < crate::now_secs() {
        return step_up_required();
    }
    let Some(role) = body
        .get("role")
        .and_then(Value::as_str)
        .and_then(Role::parse)
    else {
        return invalid_payload();
    };
    let mut tx = match state.pool.begin().await {
        Ok(tx) => tx,
        Err(_) => return unavailable(),
    };
    let current: Option<String> =
        match sqlx::query_scalar("SELECT role FROM staff_accounts WHERE id = $1")
            .bind(&id)
            .fetch_optional(&mut *tx)
            .await
        {
            Ok(current) => current,
            Err(_) => return unavailable(),
        };
    let Some(current) = current else {
        return not_found();
    };
    if let Err(response) = guard_owner_authority(staff.role, Role::parse(&current), Some(role)) {
        return response;
    }
    if let Err(response) = guard_last_administrator(&mut tx, &id, Some(role.as_str())).await {
        return response;
    }
    if let Err(response) = guard_last_owner(&mut tx, &id, Some(role)).await {
        return response;
    }
    if sqlx::query("UPDATE staff_accounts SET role = $1 WHERE id = $2")
        .bind(role.as_str())
        .bind(&id)
        .execute(&mut *tx)
        .await
        .is_err()
        || sqlx::query("DELETE FROM sessions WHERE staff_id = $1")
            .bind(&id)
            .execute(&mut *tx)
            .await
            .is_err()
        || audit_tx(&mut tx, &staff.actor, "auth.staff", &id, "role")
            .await
            .is_err()
    {
        return unavailable();
    }
    if sync_staff_mirror(
        &state,
        staff.staff_id.as_deref().unwrap_or(""),
        &id,
        Some(role),
        signed_step_up_at(&state, staff.step_up_until),
    )
    .await
    .is_err()
        || tx.commit().await.is_err()
    {
        return unavailable();
    }
    if staff.staff_id.as_deref() == Some(id.as_str()) {
        return no_content_cookies(&[clear_cookie("__Host-ua_session")]);
    }
    StatusCode::NO_CONTENT.into_response()
}

impl StaffEngine {
    fn remember(&self, key: &str, body: Ceremony, expires_at: i64) {
        let mut map = self.ceremonies.lock().expect("ceremony");
        let now = crate::now_secs();
        map.retain(|_, item| item.expires_at > now);
        map.insert(key.to_owned(), StoredCeremony { expires_at, body });
    }

    fn take(&self, key: &str) -> Option<Ceremony> {
        let mut map = self.ceremonies.lock().expect("ceremony");
        let item = map.remove(key)?;
        if item.expires_at <= crate::now_secs() {
            None
        } else {
            Some(item.body)
        }
    }
}

struct Gate {
    staff_id: String,
    login: String,
    role: Role,
    pending: bool,
}

async fn finish_totp_login(
    state: &AppState,
    addr: SocketAddr,
    headers: &HeaderMap,
    code: &str,
    step_up: bool,
) -> Response {
    let Some(engine) = state.staff.as_ref() else {
        return not_configured();
    };
    let (actor, staff_id, session_id, pending) = if step_up {
        let staff = match require_session_csrf(state, headers).await {
            Ok(staff) => staff,
            Err(response) => return response,
        };
        let Some(staff_id) = staff.staff_id.clone() else {
            return unauthenticated();
        };
        (staff.actor, staff_id, Some(staff.session_id), None)
    } else {
        let pending = match require_pending(state, headers, "second_factor").await {
            Ok(pending) => pending,
            Err(response) => return response,
        };
        (
            pending.login.clone(),
            pending.staff_id.clone(),
            None,
            Some(pending),
        )
    };
    let ip = match engine.client_ip(headers, addr) {
        Ok(ip) => ip,
        Err(response) => return response,
    };
    let subject = pair_subject(&format!("account:{staff_id}"), &ip);
    let secret = match confirmed_totp_secret(state, engine, &staff_id).await {
        Ok(secret) => secret,
        Err(response) => return response,
    };
    let used = match used_steps(state, &staff_id).await {
        Ok(used) => used,
        Err(response) => return response,
    };
    let step = secret
        .as_ref()
        .and_then(|item| accept_totp(&item.1, code, crate::now_secs().max(0) as u64, &used));
    let (mut tx, count) = match begin_pair(&state.pool, engine, &subject).await {
        Ok(opened) => opened,
        Err(response) => return response,
    };
    if count >= engine.lockout_limit {
        return fail_open(
            tx,
            state,
            &actor,
            &subject,
            count,
            engine.lockout_limit,
            "auth.login",
            "locked",
        )
        .await;
    }
    let (Some(step), Some(secret)) = (step, secret) else {
        return fail_open(
            tx,
            state,
            &actor,
            &subject,
            count,
            engine.lockout_limit,
            "auth.login",
            "totp",
        )
        .await;
    };
    if burn_step(&mut tx, &secret.0, step).await.is_err() {
        return fail_open(
            tx,
            state,
            &actor,
            &subject,
            count,
            engine.lockout_limit,
            "auth.login",
            "totp",
        )
        .await;
    }
    if clear_pair(&mut tx, &subject).await.is_err() {
        return unavailable();
    }
    if step_up {
        let until = crate::now_secs().saturating_add(engine.step_up_ttl);
        if sqlx::query("UPDATE sessions SET step_up_until = $1 WHERE id = $2")
            .bind(until)
            .bind(session_id.unwrap_or_default())
            .execute(&mut *tx)
            .await
            .is_err()
            || audit_tx(&mut tx, &actor, "auth.login", "totp", "step_up")
                .await
                .is_err()
            || tx.commit().await.is_err()
        {
            return unavailable();
        }
        return StatusCode::NO_CONTENT.into_response();
    }
    let Some(pending) = pending else {
        return unavailable();
    };
    let (session_cookie, _) = match open_session(
        &mut tx,
        &pending,
        engine.session_ttl,
        engine.absolute_ttl,
        engine.step_up_ttl,
    )
    .await
    {
        Ok(session) => session,
        Err(response) => return response,
    };
    if audit_tx(&mut tx, &pending.login, "auth.login", "totp", "ok")
        .await
        .is_err()
        || tx.commit().await.is_err()
    {
        return unavailable();
    }
    no_content_cookies(&[
        host_cookie("__Host-ua_session", &session_cookie, engine.session_ttl),
        clear_cookie("__Host-ua_pending"),
    ])
}

async fn authentication_options(state: &AppState, headers: &HeaderMap, step_up: bool) -> Response {
    let Some(engine) = state.staff.as_ref() else {
        return not_configured();
    };
    let (staff_id, login) = if step_up {
        let staff = match require_session_csrf(state, headers).await {
            Ok(staff) => staff,
            Err(response) => return response,
        };
        let Some(staff_id) = staff.staff_id.clone() else {
            return unauthenticated();
        };
        (staff_id, staff.actor)
    } else {
        let pending = match require_pending(state, headers, "second_factor").await {
            Ok(pending) => pending,
            Err(response) => return response,
        };
        (pending.staff_id, pending.login)
    };
    let passkeys = match load_passkeys(&state.pool, &staff_id).await {
        Ok(passkeys) => passkeys,
        Err(response) => return response,
    };
    let Ok((json, ceremony)) = begin_authentication(&engine.webauthn, &passkeys) else {
        return invalid();
    };
    engine.remember(
        &format!("{staff_id}:authenticate"),
        Ceremony::Authenticate(ceremony),
        crate::now_secs().saturating_add(engine.pending_ttl),
    );
    let _ = login;
    Json(json).into_response()
}

async fn finish_passkey(
    state: &AppState,
    addr: SocketAddr,
    headers: &HeaderMap,
    body: &Value,
    step_up: bool,
) -> Response {
    let Some(engine) = state.staff.as_ref() else {
        return not_configured();
    };
    let (staff_id, login, role, _pending, session_id) = if step_up {
        let staff = match require_session_csrf(state, headers).await {
            Ok(staff) => staff,
            Err(response) => return response,
        };
        let Some(staff_id) = staff.staff_id.clone() else {
            return unauthenticated();
        };
        (
            staff_id,
            staff.actor.clone(),
            staff.role,
            false,
            Some(staff.session_id),
        )
    } else {
        let pending_row = match require_pending(state, headers, "second_factor").await {
            Ok(pending_row) => pending_row,
            Err(response) => return response,
        };
        (
            pending_row.staff_id.clone(),
            pending_row.login.clone(),
            pending_row.role,
            true,
            None,
        )
    };
    let Some(Ceremony::Authenticate(ceremony)) = engine.take(&format!("{staff_id}:authenticate"))
    else {
        return invalid();
    };
    let ip = match engine.client_ip(headers, addr) {
        Ok(ip) => ip,
        Err(response) => return response,
    };
    let subject = pair_subject(&format!("account:{staff_id}"), &ip);
    let (_label, credential) = split_credential(body);
    let result = match complete_authentication(&engine.webauthn, &credential, &ceremony) {
        Ok(result) => result,
        Err(fail) => {
            let resource = match fail {
                PasskeyFail::SignCount => "sign_count",
                PasskeyFail::UserVerification => "user_verification",
                PasskeyFail::Invalid => "passkey",
            };
            return record_account_failure(
                state,
                engine,
                &login,
                &format!("account:{staff_id}"),
                &ip,
                "auth.login",
                resource,
            )
            .await;
        }
    };
    let cred_id = result.cred_id().clone();
    let (mut tx, count) = match begin_pair(&state.pool, engine, &subject).await {
        Ok(opened) => opened,
        Err(response) => return response,
    };
    if count >= engine.lockout_limit {
        return fail_open(
            tx,
            state,
            &login,
            &subject,
            count,
            engine.lockout_limit,
            "auth.login",
            "locked",
        )
        .await;
    }
    let stored: Option<(String, String, i64)> = match sqlx::query_as(
        "SELECT id, passkey_json, sign_count FROM passkeys WHERE staff_id = $1 AND credential_id = $2 AND revoked_at IS NULL",
    )
    .bind(&staff_id)
    .bind(Vec::<u8>::from(cred_id))
    .fetch_optional(&mut *tx)
    .await
    {
        Ok(stored) => stored,
        Err(_) => return unavailable(),
    };
    let Some((row_id, passkey_json, _)) = stored else {
        return fail_open(
            tx,
            state,
            &login,
            &subject,
            count,
            engine.lockout_limit,
            "auth.login",
            "passkey",
        )
        .await;
    };
    let Ok(mut passkey) = serde_json::from_str::<Passkey>(&passkey_json) else {
        return unavailable();
    };
    if passkey.update_credential(&result).is_none() {
        return fail_open(
            tx,
            state,
            &login,
            &subject,
            count,
            engine.lockout_limit,
            "auth.login",
            "passkey",
        )
        .await;
    }
    let Ok(updated_json) = serde_json::to_string(&passkey) else {
        return unavailable();
    };
    if sqlx::query("UPDATE passkeys SET passkey_json = $1, sign_count = $2 WHERE id = $3")
        .bind(&updated_json)
        .bind(i64::from(result.counter()))
        .bind(&row_id)
        .execute(&mut *tx)
        .await
        .is_err()
    {
        return unavailable();
    }
    if clear_pair(&mut tx, &subject).await.is_err() {
        return unavailable();
    }
    if step_up {
        let until = crate::now_secs().saturating_add(engine.step_up_ttl);
        if sqlx::query("UPDATE sessions SET step_up_until = $1 WHERE id = $2")
            .bind(until)
            .bind(session_id.unwrap_or_default())
            .execute(&mut *tx)
            .await
            .is_err()
            || audit_tx(&mut tx, &login, "auth.login", "passkey", "step_up")
                .await
                .is_err()
            || tx.commit().await.is_err()
        {
            return unavailable();
        }
        return StatusCode::NO_CONTENT.into_response();
    }
    let pending_row = Pending {
        staff_id,
        login,
        role,
    };
    let (session_id, _) = match open_session(
        &mut tx,
        &pending_row,
        engine.session_ttl,
        engine.absolute_ttl,
        engine.step_up_ttl,
    )
    .await
    {
        Ok(session) => session,
        Err(response) => return response,
    };
    if audit_tx(&mut tx, &pending_row.login, "auth.login", "passkey", "ok")
        .await
        .is_err()
        || tx.commit().await.is_err()
    {
        return unavailable();
    }
    no_content_cookies(&[
        host_cookie("__Host-ua_session", &session_id, engine.session_ttl),
        clear_cookie("__Host-ua_pending"),
    ])
}

async fn lookup_account(pool: &PgPool, login: &str) -> Result<Option<Account>, Response> {
    if !valid_login(login) {
        return Ok(None);
    }
    let row = sqlx::query_as::<_, (String, String, bool)>(
        "SELECT id, password_phc, disabled FROM staff_accounts WHERE login = $1",
    )
    .bind(login)
    .fetch_optional(pool)
    .await
    .map_err(|_| unavailable())?;
    Ok(row.map(|row| Account {
        id: row.0,
        password_phc: row.1,
        disabled: row.2,
    }))
}

async fn require_pending(
    state: &AppState,
    headers: &HeaderMap,
    purpose: &str,
) -> Result<Pending, Response> {
    crate::require_origin(state, headers)?;
    let Some(id) = cookie(headers, "__Host-ua_pending") else {
        return Err(invalid());
    };
    let row = sqlx::query_as::<_, (String, String, String, String, i64, String)>(
        "SELECT p.staff_id, p.csrf_token, p.purpose, a.login, p.expires_at, a.role FROM pending_logins p JOIN staff_accounts a ON a.id = p.staff_id WHERE p.id = $1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await
    .map_err(|_| unavailable())?;
    let Some(row) = row else {
        return Err(invalid());
    };
    if row.4 < crate::now_secs() || row.2 != purpose {
        return Err(invalid());
    }
    let supplied = headers
        .get("x-csrf-token")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if !crate::csrf_matches(supplied, &row.1) {
        return Err(csrf_rejected());
    }
    let Some(role) = Role::parse(&row.5) else {
        return Err(invalid());
    };
    Ok(Pending {
        staff_id: row.0,
        login: row.3,
        role,
    })
}

async fn require_session_csrf(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<crate::Staff, Response> {
    crate::require_origin(state, headers)?;
    let Some(staff) = crate::load_session(state, headers).await else {
        return Err(unauthenticated());
    };
    if staff.staff_id.is_none() {
        return Err(unauthenticated());
    }
    let supplied = headers
        .get("x-csrf-token")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if !crate::csrf_matches(supplied, &staff.csrf) {
        return Err(csrf_rejected());
    }
    Ok(staff)
}

async fn require_enroll(state: &AppState, headers: &HeaderMap) -> Result<Gate, Response> {
    if cookie(headers, "__Host-ua_session").is_some() {
        let staff = require_session_csrf(state, headers).await?;
        if staff.step_up_until < crate::now_secs() {
            return Err(step_up_required());
        }
        let Some(staff_id) = staff.staff_id.clone() else {
            return Err(unauthenticated());
        };
        return Ok(Gate {
            staff_id,
            login: staff.actor,
            role: staff.role,
            pending: false,
        });
    }
    let pending = require_pending(state, headers, "enroll").await?;
    Ok(Gate {
        staff_id: pending.staff_id,
        login: pending.login,
        role: pending.role,
        pending: true,
    })
}

async fn require_owner_or_self(
    state: &AppState,
    headers: &HeaderMap,
    owner_only_step_up: bool,
) -> Result<crate::Staff, Response> {
    let staff = require_session_csrf(state, headers).await?;
    let needs_step_up = if owner_only_step_up {
        staff.role.allows("staff.manage")
    } else {
        true
    };
    if needs_step_up && staff.step_up_until < crate::now_secs() {
        return Err(step_up_required());
    }
    Ok(staff)
}

async fn confirmed_totp_secret(
    state: &AppState,
    engine: &StaffEngine,
    staff_id: &str,
) -> Result<Option<(String, Vec<u8>)>, Response> {
    let row = sqlx::query_as::<_, (String, Vec<u8>, Vec<u8>)>(
        "SELECT id, secret_nonce, secret_ciphertext FROM totp_factors WHERE staff_id = $1 AND confirmed = TRUE",
    )
    .bind(staff_id)
    .fetch_optional(&state.pool)
    .await
    .map_err(|_| unavailable())?;
    let Some(row) = row else {
        return Ok(None);
    };
    let Some(secret) = decrypt_secret(&engine.factor_key, staff_id.as_bytes(), &row.1, &row.2)
    else {
        return Ok(None);
    };
    Ok(Some((row.0, secret)))
}

async fn used_steps(state: &AppState, staff_id: &str) -> Result<Vec<u64>, Response> {
    let current = (crate::now_secs().max(0) as u64) / 30;
    let min_step = current.saturating_sub(1) as i64;
    let rows = sqlx::query_scalar::<_, i64>(
        "SELECT step FROM totp_used_steps WHERE factor_id IN (SELECT id FROM totp_factors WHERE staff_id = $1 AND confirmed = TRUE) AND step >= $2",
    )
    .bind(staff_id)
    .bind(min_step)
    .fetch_all(&state.pool)
    .await
    .map_err(|_| unavailable())?;
    Ok(rows.into_iter().map(|step| step as u64).collect())
}

async fn burn_step(
    tx: &mut Transaction<'_, Postgres>,
    factor_id: &str,
    step: u64,
) -> Result<(), ()> {
    let inserted: Option<i64> = sqlx::query_scalar(
        "INSERT INTO totp_used_steps (factor_id, step) VALUES ($1,$2) ON CONFLICT DO NOTHING RETURNING step",
    )
    .bind(factor_id)
    .bind(step as i64)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| ())?;
    if inserted.is_none() {
        Err(())
    } else {
        let _ = sqlx::query("DELETE FROM totp_used_steps WHERE factor_id = $1 AND step < $2")
            .bind(factor_id)
            .bind((step as i64).saturating_sub(2))
            .execute(&mut **tx)
            .await;
        Ok(())
    }
}

async fn open_session(
    tx: &mut Transaction<'_, Postgres>,
    pending: &Pending,
    session_ttl: i64,
    absolute_ttl: i64,
    step_up_ttl: i64,
) -> Result<(String, String), Response> {
    open_session_parts(
        tx,
        &pending.login,
        pending.role,
        &pending.staff_id,
        session_ttl,
        absolute_ttl,
        step_up_ttl,
    )
    .await
}

async fn open_session_parts(
    tx: &mut Transaction<'_, Postgres>,
    login: &str,
    role: Role,
    staff_id: &str,
    session_ttl: i64,
    absolute_ttl: i64,
    step_up_ttl: i64,
) -> Result<(String, String), Response> {
    let disabled: bool = sqlx::query_scalar("SELECT disabled FROM staff_accounts WHERE id = $1")
        .bind(staff_id)
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| unavailable())?;
    if disabled {
        return Err(problem(
            403,
            "forbidden",
            "Forbidden",
            "the role cannot do that",
        ));
    }
    sqlx::query("DELETE FROM sessions WHERE staff_id = $1")
        .bind(staff_id)
        .execute(&mut **tx)
        .await
        .map_err(|_| unavailable())?;
    sqlx::query("DELETE FROM pending_logins WHERE staff_id = $1")
        .bind(staff_id)
        .execute(&mut **tx)
        .await
        .map_err(|_| unavailable())?;
    let id = Uuid::new_v4().to_string();
    let csrf = Uuid::new_v4().to_string();
    let now = crate::now_secs();
    let absolute = now.saturating_add(absolute_ttl);
    sqlx::query(
        "INSERT INTO sessions (id, actor, role, csrf_token, expires_at, staff_id, step_up_until, created_at, absolute_expires_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
    )
    .bind(&id)
    .bind(login)
    .bind(role.as_str())
    .bind(&csrf)
    .bind(now.saturating_add(session_ttl).min(absolute))
    .bind(staff_id)
    .bind(now.saturating_add(step_up_ttl))
    .bind(now)
    .bind(absolute)
    .execute(&mut **tx)
    .await
    .map_err(|_| unavailable())?;
    Ok((id, csrf))
}

async fn ensure_recovery_codes(
    tx: &mut Transaction<'_, Postgres>,
    engine: &StaffEngine,
    staff_id: &str,
) -> Result<Vec<String>, Response> {
    let existing: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM recovery_codes WHERE staff_id = $1 AND used_at IS NULL",
    )
    .bind(staff_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| unavailable())?;
    if existing > 0 {
        return Ok(Vec::new());
    }
    let codes = new_recovery_codes();
    for code in &codes {
        let hash = recovery_hash(&engine.factor_key, code);
        sqlx::query(
            "INSERT INTO recovery_codes (id, staff_id, code_hash, used_at) VALUES ($1,$2,$3,NULL)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(staff_id)
        .bind(hash.as_slice())
        .execute(&mut **tx)
        .await
        .map_err(|_| unavailable())?;
    }
    let _ = RECOVERY_CODE_COUNT;
    Ok(codes)
}

async fn insert_passkey(
    tx: &mut Transaction<'_, Postgres>,
    staff_id: &str,
    label: &str,
    passkey: &Passkey,
) -> Result<(), ()> {
    let credential_id = passkey_id(passkey);
    let passkey_json = serde_json::to_string(passkey).map_err(|_| ())?;
    let sign_count = serde_json::from_str::<Value>(&passkey_json)
        .ok()
        .and_then(|value| value.get("cred")?.get("counter")?.as_i64())
        .unwrap_or(0);
    sqlx::query(
        "INSERT INTO passkeys (id, staff_id, credential_id, passkey_json, sign_count, label, created_at, revoked_at) VALUES ($1,$2,$3,$4,$5,$6,$7,NULL)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(staff_id)
    .bind(&credential_id)
    .bind(&passkey_json)
    .bind(sign_count)
    .bind(label)
    .bind(crate::now_secs())
    .execute(&mut **tx)
    .await
    .map(|_| ())
    .map_err(|_| ())
}

async fn load_passkeys(pool: &PgPool, staff_id: &str) -> Result<Vec<Passkey>, Response> {
    let rows = sqlx::query_scalar::<_, String>(
        "SELECT passkey_json FROM passkeys WHERE staff_id = $1 AND revoked_at IS NULL",
    )
    .bind(staff_id)
    .fetch_all(pool)
    .await
    .map_err(|_| unavailable())?;
    let mut passkeys = Vec::new();
    for row in rows {
        let passkey = serde_json::from_str(&row).map_err(|_| unavailable())?;
        passkeys.push(passkey);
    }
    Ok(passkeys)
}

async fn credential_ids(pool: &PgPool, staff_id: &str) -> Result<Vec<Vec<u8>>, Response> {
    sqlx::query_scalar(
        "SELECT credential_id FROM passkeys WHERE staff_id = $1 AND revoked_at IS NULL",
    )
    .bind(staff_id)
    .fetch_all(pool)
    .await
    .map_err(|_| unavailable())
}

async fn factor_counts(
    tx: &mut Transaction<'_, Postgres>,
    staff_id: &str,
) -> Result<(bool, i64), Response> {
    let totp: bool = sqlx::query_scalar(
        "SELECT exists(SELECT 1 FROM totp_factors WHERE staff_id = $1 AND confirmed = TRUE)",
    )
    .bind(staff_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| unavailable())?;
    let passkeys: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM passkeys WHERE staff_id = $1 AND revoked_at IS NULL",
    )
    .bind(staff_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| unavailable())?;
    Ok((totp, passkeys))
}

async fn factor_counts_pool(pool: &PgPool, staff_id: &str) -> Result<(bool, i64), Response> {
    let totp: bool = sqlx::query_scalar(
        "SELECT exists(SELECT 1 FROM totp_factors WHERE staff_id = $1 AND confirmed = TRUE)",
    )
    .bind(staff_id)
    .fetch_one(pool)
    .await
    .map_err(|_| unavailable())?;
    let passkeys: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM passkeys WHERE staff_id = $1 AND revoked_at IS NULL",
    )
    .bind(staff_id)
    .fetch_one(pool)
    .await
    .map_err(|_| unavailable())?;
    Ok((totp, passkeys))
}

async fn factor_view(pool: &PgPool, staff_id: &str) -> Result<(bool, Vec<Value>, i64), Response> {
    let (totp, _) = factor_counts_pool(pool, staff_id).await?;
    let rows = sqlx::query_as::<_, (String, String)>(
        "SELECT id, label FROM passkeys WHERE staff_id = $1 AND revoked_at IS NULL ORDER BY created_at",
    )
    .bind(staff_id)
    .fetch_all(pool)
    .await
    .map_err(|_| unavailable())?;
    let passkeys = rows
        .into_iter()
        .map(|(id, label)| json!({ "id": id, "label": label }))
        .collect();
    let recovery: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM recovery_codes WHERE staff_id = $1 AND used_at IS NULL",
    )
    .bind(staff_id)
    .fetch_one(pool)
    .await
    .map_err(|_| unavailable())?;
    Ok((totp, passkeys, recovery))
}

async fn lock_subject(tx: &mut Transaction<'_, Postgres>, subject: &str) -> Result<(), ()> {
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(lock_id(subject))
        .execute(&mut **tx)
        .await
        .map(|_| ())
        .map_err(|_| ())
}

async fn staff_is_active(
    tx: &mut Transaction<'_, Postgres>,
    staff_id: &str,
) -> Result<bool, Response> {
    let disabled: bool = sqlx::query_scalar("SELECT disabled FROM staff_accounts WHERE id = $1")
        .bind(staff_id)
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| unavailable())?;
    Ok(!disabled)
}

/// Only an owner may create an owner, change an owner's role or remove an owner.
/// Without this an admin (who holds `staff.manage`) could promote itself to owner.
fn guard_owner_authority(
    actor: Role,
    target_current: Option<Role>,
    next: Option<Role>,
) -> Result<(), Response> {
    let touches_owner = target_current == Some(Role::Owner) || next == Some(Role::Owner);
    if touches_owner && actor != Role::Owner {
        return Err(problem(
            403,
            "owner_only",
            "Owner only",
            "only an owner can create, change or remove an owner",
        ));
    }
    Ok(())
}

/// The last active owner cannot be demoted or removed by anyone, owner included.
async fn guard_last_owner(
    tx: &mut Transaction<'_, Postgres>,
    staff_id: &str,
    next: Option<Role>,
) -> Result<(), Response> {
    sqlx::query(
        "SELECT id FROM staff_accounts WHERE role = 'owner' AND disabled = FALSE FOR UPDATE",
    )
    .execute(&mut **tx)
    .await
    .map_err(|_| unavailable())?;
    let current: Option<(String, bool)> =
        sqlx::query_as("SELECT role, disabled FROM staff_accounts WHERE id = $1")
            .bind(staff_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|_| unavailable())?;
    let Some((role, disabled)) = current else {
        return Ok(());
    };
    if disabled || role != "owner" || next == Some(Role::Owner) {
        return Ok(());
    }
    let owners: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM staff_accounts WHERE role = 'owner' AND disabled = FALSE",
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| unavailable())?;
    if owners <= 1 {
        return Err(problem(
            409,
            "last_owner",
            "Last owner",
            "the last owner cannot be demoted or removed",
        ));
    }
    Ok(())
}

async fn guard_last_administrator(
    tx: &mut Transaction<'_, Postgres>,
    staff_id: &str,
    next_role: Option<&str>,
) -> Result<(), Response> {
    sqlx::query(
        "SELECT id FROM staff_accounts WHERE role IN ('owner', 'admin') AND disabled = FALSE FOR UPDATE",
    )
    .execute(&mut **tx)
    .await
    .map_err(|_| unavailable())?;
    let current: Option<(String, bool)> =
        sqlx::query_as("SELECT role, disabled FROM staff_accounts WHERE id = $1")
            .bind(staff_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|_| unavailable())?;
    let Some((role, disabled)) = current else {
        return Ok(());
    };
    let stays = next_role
        .and_then(Role::parse)
        .is_some_and(Role::is_administrator);
    if disabled || !Role::parse(&role).is_some_and(Role::is_administrator) || stays {
        return Ok(());
    }
    let admins: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM staff_accounts WHERE role IN ('owner', 'admin') AND disabled = FALSE",
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| unavailable())?;
    if admins <= 1 {
        return Err(problem(
            409,
            "last_admin",
            "Last administrator",
            "the last administrator cannot be removed",
        ));
    }
    Ok(())
}

pub(crate) fn signed_step_up_at(state: &AppState, step_up_until: i64) -> i64 {
    let ttl = state
        .staff
        .as_ref()
        .map(|engine| engine.step_up_ttl)
        .unwrap_or(300);
    step_up_until.saturating_sub(ttl)
}

pub(crate) async fn sync_staff_mirror(
    state: &AppState,
    actor_staff_id: &str,
    target_staff_id: &str,
    role: Option<Role>,
    step_up_at: i64,
) -> Result<(), ()> {
    let mirror = role.and_then(Role::mirror_name);
    let previous: Option<String> =
        sqlx::query_scalar("SELECT role FROM staff_accounts WHERE id = $1")
            .bind(target_staff_id)
            .fetch_optional(&state.pool)
            .await
            .map_err(|_| ())?;
    let previous_mirror = previous
        .as_deref()
        .and_then(Role::parse)
        .and_then(Role::mirror_name);
    if mirror.is_none() && previous_mirror.is_none() {
        return Ok(());
    }
    let actor = ensure_site_user(state, actor_staff_id).await?;
    let target = ensure_site_user(state, target_staff_id).await?;
    let identity: Option<(String, String)> = sqlx::query_as(
        "SELECT provider, subject FROM staff_identities WHERE staff_id = $1 LIMIT 1",
    )
    .bind(target_staff_id)
    .fetch_optional(&state.pool)
    .await
    .map_err(|_| ())?;
    let command_id = Uuid::new_v4().to_string();
    let mut body = serde_json::Map::new();
    body.insert("command_id".into(), json!(command_id));
    body.insert("user_id".into(), json!(target));
    body.insert("revoke".into(), json!(mirror.is_none()));
    if let Some(name) = mirror {
        body.insert("role".into(), json!(name));
    }
    if let Some((provider, subject)) = identity {
        body.insert("provider".into(), json!(provider));
        body.insert("subject".into(), json!(subject));
    }
    body.insert("step_up_at".into(), json!(step_up_at));
    let bytes = Value::Object(body).to_string().into_bytes();
    let response = state
        .outbound
        .execute(adapter_client::Operation {
            method: "POST".into(),
            path_and_query: "/v1/staff".into(),
            body: bytes,
            actor,
            capability: "staff.upsert".into(),
            idempotency_key: Some(command_id),
            extra_headers: Vec::new(),
        })
        .await
        .map_err(|_| ())?;
    if (200..300).contains(&response.status) {
        Ok(())
    } else {
        Err(())
    }
}

async fn ensure_site_user(state: &AppState, staff_id: &str) -> Result<String, ()> {
    let current: Option<Option<String>> =
        sqlx::query_scalar("SELECT site_user_id FROM staff_accounts WHERE id = $1")
            .bind(staff_id)
            .fetch_optional(&state.pool)
            .await
            .map_err(|_| ())?;
    let Some(current) = current else {
        return Err(());
    };
    if let Some(id) = current.filter(|id| !id.is_empty()) {
        return Ok(id);
    }
    let id = Uuid::new_v4().to_string();
    sqlx::query(
        "UPDATE staff_accounts SET site_user_id = $1 WHERE id = $2 AND (site_user_id IS NULL OR site_user_id = '')",
    )
    .bind(&id)
    .bind(staff_id)
    .execute(&state.pool)
    .await
    .map_err(|_| ())?;
    let stored: Option<String> =
        sqlx::query_scalar("SELECT site_user_id FROM staff_accounts WHERE id = $1")
            .bind(staff_id)
            .fetch_optional(&state.pool)
            .await
            .map_err(|_| ())?
            .flatten();
    stored.filter(|id| !id.is_empty()).ok_or(())
}

async fn lock_staff_row(tx: &mut Transaction<'_, Postgres>, staff_id: &str) -> Result<(), ()> {
    sqlx::query("SELECT id FROM staff_accounts WHERE id = $1 FOR UPDATE")
        .bind(staff_id)
        .execute(&mut **tx)
        .await
        .map(|_| ())
        .map_err(|_| ())
}

async fn active_passkey(
    tx: &mut Transaction<'_, Postgres>,
    id: &str,
    staff_id: &str,
) -> Result<Option<String>, Response> {
    sqlx::query_scalar(
        "SELECT id FROM passkeys WHERE id = $1 AND staff_id = $2 AND revoked_at IS NULL",
    )
    .bind(id)
    .bind(staff_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| unavailable())
}

fn pair_subject(account_key: &str, ip: &str) -> String {
    format!("{account_key}|ip:{ip}")
}

async fn begin_pair(
    pool: &PgPool,
    engine: &StaffEngine,
    subject: &str,
) -> Result<(Transaction<'static, Postgres>, i64), Response> {
    let mut tx = pool.begin().await.map_err(|_| unavailable())?;
    if lock_subject(&mut tx, subject).await.is_err() {
        return Err(unavailable());
    }
    let count = pair_pressure(&mut tx, subject, crate::now_millis(), engine).await?;
    Ok((tx, count))
}

fn lock_id(value: &str) -> i64 {
    let digest = Sha256::digest(value.as_bytes());
    i64::from_be_bytes(digest[..8].try_into().unwrap_or([0; 8])) & i64::MAX
}

/// Failures against one account from all addresses together may reach this many
/// times the per-address limit before the account stops accepting attempts.
const ACCOUNT_LIMIT_FACTOR: i64 = 4;

fn account_of(subject: &str) -> &str {
    subject.split("|ip:").next().unwrap_or(subject)
}

/// Failure count that the lockout compares with the limit. It is the failures of this
/// account and address, raised to the limit once the account as a whole (every address)
/// has used up its own budget. Rotating addresses therefore does not reset the guess budget.
async fn pair_pressure(
    tx: &mut Transaction<'_, Postgres>,
    subject: &str,
    now_ms: i64,
    engine: &StaffEngine,
) -> Result<i64, Response> {
    let pair = failure_count(tx, "pair", subject, now_ms, engine.lockout_window_ms).await?;
    let account = failure_count(
        tx,
        "account",
        account_of(subject),
        now_ms,
        engine.lockout_window_ms,
    )
    .await?;
    if account >= engine.lockout_limit.saturating_mul(ACCOUNT_LIMIT_FACTOR) {
        return Ok(pair.max(engine.lockout_limit));
    }
    Ok(pair)
}

async fn failure_count(
    tx: &mut Transaction<'_, Postgres>,
    kind: &str,
    subject: &str,
    now_ms: i64,
    window_ms: i64,
) -> Result<i64, Response> {
    sqlx::query_scalar(
        "SELECT count(*) FROM auth_failures WHERE subject_kind = $1 AND subject = $2 AND at_unix_ms > $3",
    )
    .bind(kind)
    .bind(subject)
    .bind(now_ms.saturating_sub(window_ms))
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| unavailable())
}

async fn record_limited_failure(
    tx: &mut Transaction<'_, Postgres>,
    kind: &str,
    subject: &str,
    now_ms: i64,
    current: i64,
    window_ms: i64,
) -> Result<(), ()> {
    // Drop rows outside the window so a long history cannot fill the cap (SEC-19, SEC-15).
    sqlx::query("DELETE FROM auth_failures WHERE at_unix_ms <= $1")
        .bind(now_ms.saturating_sub(window_ms))
        .execute(&mut **tx)
        .await
        .map_err(|_| ())?;
    if current >= 100 {
        return Ok(());
    }
    sqlx::query("INSERT INTO auth_failures (subject_kind, subject, at_unix_ms) VALUES ($1,$2,$3)")
        .bind(kind)
        .bind(subject)
        .bind(now_ms)
        .execute(&mut **tx)
        .await
        .map_err(|_| ())?;
    if kind == "pair" {
        // Lock the account key so concurrent guesses from different addresses
        // cannot each pass a stale count and write past the 400-row cap (SEC-26).
        lock_subject(tx, account_of(subject)).await?;
        let account = failure_count(tx, "account", account_of(subject), now_ms, window_ms)
            .await
            .map_err(|_| ())?;
        if account < 400 {
            sqlx::query(
                "INSERT INTO auth_failures (subject_kind, subject, at_unix_ms) VALUES ('account',$1,$2)",
            )
            .bind(account_of(subject))
            .bind(now_ms)
            .execute(&mut **tx)
            .await
            .map_err(|_| ())?;
        }
    }
    Ok(())
}

async fn clear_pair(tx: &mut Transaction<'_, Postgres>, subject: &str) -> Result<(), ()> {
    sqlx::query("DELETE FROM auth_failures WHERE subject_kind = 'pair' AND subject = $1")
        .bind(subject)
        .execute(&mut **tx)
        .await
        .map(|_| ())
        .map_err(|_| ())
}

async fn record_factor_failure(
    state: &AppState,
    engine: &StaffEngine,
    pending: &Pending,
    ip: &str,
    capability: &str,
    resource: &str,
) -> Response {
    record_account_failure(
        state,
        engine,
        &pending.login,
        &format!("account:{}", pending.staff_id),
        ip,
        capability,
        resource,
    )
    .await
}

async fn record_account_failure(
    state: &AppState,
    engine: &StaffEngine,
    actor: &str,
    account_key: &str,
    ip: &str,
    capability: &str,
    resource: &str,
) -> Response {
    let subject = pair_subject(account_key, ip);
    let (tx, count) = match begin_pair(&state.pool, engine, &subject).await {
        Ok(opened) => opened,
        Err(response) => return response,
    };
    fail_open(
        tx,
        state,
        actor,
        &subject,
        count,
        engine.lockout_limit,
        capability,
        resource,
    )
    .await
}

async fn fail_open(
    mut tx: Transaction<'static, Postgres>,
    state: &AppState,
    actor: &str,
    subject: &str,
    count: i64,
    limit: i64,
    capability: &str,
    resource: &str,
) -> Response {
    let now_ms = crate::now_millis();
    let window_ms = state
        .staff
        .as_ref()
        .map(|engine| engine.lockout_window_ms)
        .unwrap_or(LOCKOUT_WINDOW_MS);
    if record_limited_failure(&mut tx, "pair", subject, now_ms, count, window_ms)
        .await
        .is_err()
        || tx.commit().await.is_err()
    {
        return unavailable();
    }
    let resource = if count >= limit { "locked" } else { resource };
    audited_failure(state, actor, capability, resource).await
}

async fn enroll_fail(state: &AppState, actor: &str, fail: PasskeyFail) -> Response {
    let resource = match fail {
        PasskeyFail::SignCount => "sign_count",
        PasskeyFail::UserVerification => "user_verification",
        PasskeyFail::Invalid => "passkey",
    };
    audited_failure(state, actor, "auth.enroll", resource).await
}

async fn audited_failure(
    state: &AppState,
    actor: &str,
    capability: &str,
    resource: &str,
) -> Response {
    if crate::record(state, actor, capability, resource, None, "failure")
        .await
        .is_err()
    {
        return unavailable();
    }
    invalid()
}

async fn forbidden(state: &AppState, actor: &str) -> Response {
    if crate::record(state, actor, "auth.staff", "staff", None, "forbidden")
        .await
        .is_err()
    {
        return unavailable();
    }
    problem(403, "forbidden", "Forbidden", "the role cannot do that")
}

pub(crate) async fn audit_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    capability: &str,
    resource: &str,
    result: &str,
) -> Result<(), ()> {
    sqlx::query(
        "INSERT INTO audit_events (at_unix_ms, actor, capability, resource, revision, result) VALUES ($1,$2,$3,$4,NULL,$5)",
    )
    .bind(crate::now_millis())
    .bind(actor)
    .bind(capability)
    .bind(resource)
    .bind(result)
    .execute(&mut **tx)
    .await
    .map(|_| ())
    .map_err(|_| ())
}

fn split_credential(body: &Value) -> (String, Value) {
    let label = body
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    if let Some(credential) = body.get("credential") {
        return (label, credential.clone());
    }
    let mut credential = body.clone();
    if let Some(map) = credential.as_object_mut() {
        map.remove("label");
    }
    (label, credential)
}

impl StaffEngine {
    /// The rate-limit subject IP. Behind a trusted proxy with a configured client IP
    /// header, a missing, empty or malformed header is a 400: falling back to the
    /// proxy address would put every client into one shared bucket.
    fn client_ip(&self, headers: &HeaderMap, addr: SocketAddr) -> Result<String, Response> {
        if self.peer_is_trusted_proxy(addr.ip()) {
            if let Some(name) = &self.client_ip_header {
                return single_client_ip(headers, name)
                    .map(bucket_ip)
                    .ok_or_else(bad_client_ip);
            }
        }
        Ok(bucket_ip(addr.ip()))
    }

    pub(crate) fn session_idle(&self) -> i64 {
        self.session_ttl
    }

    pub(crate) fn pending_seconds(&self) -> i64 {
        self.pending_ttl
    }

    pub(crate) fn dummy_password_phc(&self) -> String {
        self.dummy_phc.clone()
    }

    pub(crate) fn factor_key_bytes(&self) -> [u8; 32] {
        self.factor_key
    }

    pub(crate) fn password_login_enabled(&self) -> bool {
        self.password_login
    }

    pub(crate) fn provider(&self, name: &str) -> Option<&crate::oauth::OauthProvider> {
        self.oauth.iter().find(|item| item.name == name)
    }

    pub(crate) fn provider_names(&self) -> Vec<String> {
        self.oauth.iter().map(|item| item.name.clone()).collect()
    }

    fn peer_is_trusted_proxy(&self, peer: IpAddr) -> bool {
        if self.trusted_proxy_ips.is_empty() {
            crate::loopback_ip(peer)
        } else {
            self.trusted_proxy_ips
                .iter()
                .any(|trusted| canonical_ip(*trusted) == canonical_ip(peer))
        }
    }
}

fn single_client_ip(headers: &HeaderMap, name: &HeaderName) -> Option<IpAddr> {
    let value = headers.get(name)?.to_str().ok()?.trim();
    if value.is_empty()
        || value.len() > 64
        || value.contains(',')
        || value.contains(char::is_whitespace)
    {
        return None;
    }
    value.parse::<IpAddr>().ok()
}

/// Rate-limit bucket of a client address: IPv4 as is, IPv6 by its /64, the unit one
/// client controls (otherwise a single host rotates through 2^64 addresses).
fn bucket_ip(ip: IpAddr) -> String {
    match ip {
        IpAddr::V6(v6) if v6.to_ipv4_mapped().is_none() => {
            let segments = v6.segments();
            format!(
                "{:x}:{:x}:{:x}:{:x}::/64",
                segments[0], segments[1], segments[2], segments[3]
            )
        }
        other => canonical_ip(other),
    }
}

fn canonical_ip(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map(|mapped| mapped.to_string())
            .unwrap_or_else(|| v6.to_string()),
    }
}

fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let cookie = headers.get(header::COOKIE)?.to_str().ok()?;
    cookie.split(';').find_map(|part| {
        let (key, value) = part.trim().split_once('=')?;
        (key == name).then_some(value)
    })
}

fn host_cookie(name: &str, value: &str, max_age: i64) -> String {
    format!("{name}={value}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age={max_age}")
}

fn clear_cookie(name: &str) -> String {
    format!("{name}=; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=0")
}

fn json_cookies(status: StatusCode, body: Value, cookies: &[String]) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        "application/json".parse().expect("content type"),
    );
    for cookie in cookies {
        headers.append(header::SET_COOKIE, cookie.parse().expect("cookie"));
    }
    (status, headers, body.to_string()).into_response()
}

fn no_content_cookies(cookies: &[String]) -> Response {
    let mut headers = HeaderMap::new();
    for cookie in cookies {
        headers.append(header::SET_COOKIE, cookie.parse().expect("cookie"));
    }
    (StatusCode::NO_CONTENT, headers).into_response()
}

pub(crate) fn invalid_credentials() -> Response {
    invalid()
}

pub(crate) async fn factor_counts_for(
    state: &AppState,
    staff_id: &str,
) -> Result<(bool, i64), Response> {
    factor_counts_pool(&state.pool, staff_id).await
}

pub(crate) async fn factor_counts_tx(
    tx: &mut Transaction<'_, Postgres>,
    staff_id: &str,
) -> Result<(bool, i64), Response> {
    factor_counts(tx, staff_id).await
}

pub(crate) async fn require_manager(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<crate::Staff, Response> {
    let staff = require_owner_or_self(state, headers, true).await?;
    if !staff.role.allows("staff.manage") {
        return Err(forbidden(state, &staff.actor).await);
    }
    Ok(staff)
}

fn invalid() -> Response {
    problem(
        401,
        "invalid_credentials",
        "Unauthenticated",
        INVALID_DETAIL,
    )
}

fn unauthenticated() -> Response {
    problem(
        401,
        "unauthenticated",
        "Unauthenticated",
        "no staff session",
    )
}

fn unavailable() -> Response {
    problem(
        503,
        "unavailable",
        "Unavailable",
        "the request was not completed",
    )
}

fn not_configured() -> Response {
    problem(
        404,
        "not_found",
        "Not found",
        "staff auth is not configured",
    )
}

fn bad_client_ip() -> Response {
    problem(
        400,
        "bad_client_ip",
        "Bad client IP header",
        "the trusted proxy sent no single valid client IP",
    )
}

fn not_found() -> Response {
    problem(404, "not_found", "Not found", "that record was not found")
}

fn step_up_required() -> Response {
    problem(
        403,
        "step_up_required",
        "Step-up required",
        "confirm a second factor",
    )
}

fn last_factor() -> Response {
    problem(
        409,
        "last_factor",
        "Last factor",
        "a staff account needs one second factor",
    )
}

fn invalid_payload() -> Response {
    problem(
        422,
        "invalid_payload",
        "Invalid payload",
        "the staff fields were rejected",
    )
}

fn csrf_rejected() -> Response {
    problem(
        403,
        "csrf",
        "CSRF rejected",
        "missing or foreign CSRF token or Origin",
    )
}

fn problem(status: u16, code: &'static str, title: &'static str, detail: &str) -> Response {
    crate::problem(adapter_protocol::Problem::new(status, code, title, detail))
}

fn response_from_db<T>(_err: T) -> Response {
    unavailable()
}

fn demo_mounted(state: &AppState) -> bool {
    #[cfg(all(feature = "dev-login", debug_assertions))]
    {
        state.dev.is_some()
    }
    #[cfg(not(all(feature = "dev-login", debug_assertions)))]
    {
        let _ = state;
        false
    }
}

#[cfg(test)]
mod header_tests {
    use super::valid_client_ip_header;

    #[test]
    fn ua_sa_client_ip_header_is_one_token() {
        assert!(valid_client_ip_header("x-ua-client-ip"));
        assert!(valid_client_ip_header("X-Forwarded-For"));
        assert!(!valid_client_ip_header(""));
        assert!(!valid_client_ip_header("x-ua client"));
        assert!(!valid_client_ip_header("x-ua-client-ip\n"));
    }
}
