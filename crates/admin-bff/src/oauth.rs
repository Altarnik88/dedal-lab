//! Staff OAuth/OIDC for Yandex ID and Google.
//!
//! The checks are the same shape as a careful authorization-code client:
//! one-time state, PKCE S256, Google nonce, issuer, audience, and expiry.
//! This module does not share code with the storefront. Tokens are not stored.

use crate::factor_crypto::{random_bytes, recovery_hash};
use crate::staff_auth::{sync_staff_mirror, StaffEngine};
use crate::{problem, require_origin, AppState};
use adapter_protocol::Problem;
use admin_core::Role;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper_util::rt::TokioIo;
use rsa::pkcs1v15::VerifyingKey;
use rsa::{BigUint, RsaPublicKey};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use signature::Verifier;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;
use subtle::ConstantTimeEq;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use uuid::Uuid;

const FLOW_TTL_SECS: i64 = 10 * 60;
const INVITE_TTL_SECS: i64 = 72 * 60 * 60;
const CLOCK_SKEW_SECS: u64 = 60;

#[derive(Clone)]
pub struct OauthProvider {
    pub name: String,
    pub client_id: String,
    pub client_secret: String,
    pub authorize_url: String,
    pub token_url: String,
    pub userinfo_url: Option<String>,
    pub jwks_url: Option<String>,
    pub issuers: Vec<String>,
    pub scopes: String,
    pub optional_scope: Option<String>,
    pub redirect_uri: String,
}

pub const YANDEX_SECRET_FILE: &str = "/etc/universal-site-admin/secrets/yandex_client_secret";
pub const GOOGLE_SECRET_FILE: &str = "/etc/universal-site-admin/secrets/google_client_secret";

#[derive(Debug)]
pub enum OauthConfigError {
    MissingClientId(&'static str),
    MissingRedirect(&'static str),
    MissingSecret {
        provider: &'static str,
        path: String,
    },
    EmptySecret {
        provider: &'static str,
        path: String,
    },
    InsecureSecret {
        provider: &'static str,
        path: String,
    },
}

impl std::fmt::Display for OauthConfigError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingClientId(provider) => {
                write!(formatter, "{provider} oauth client id is not configured")
            }
            Self::MissingRedirect(provider) => {
                write!(formatter, "{provider} oauth redirect uri is not configured")
            }
            Self::MissingSecret { provider, path } => {
                write!(formatter, "{provider} oauth secret file is missing: {path}")
            }
            Self::EmptySecret { provider, path } => {
                write!(formatter, "{provider} oauth secret file is empty: {path}")
            }
            Self::InsecureSecret { provider, path } => write!(
                formatter,
                "{provider} oauth secret file must be mode 0400: {path}"
            ),
        }
    }
}

pub fn providers_from_env(origin: &str) -> Result<Vec<OauthProvider>, OauthConfigError> {
    let mut providers = Vec::new();
    if let Some(provider) = google_from_env(origin, false)? {
        providers.push(provider);
    }
    if let Some(provider) = yandex_from_env(origin, false)? {
        providers.push(provider);
    }
    Ok(providers)
}

/// Release staff start. Every provider is optional: a provider is enabled when its
/// `UA_OAUTH_<NAME>_CLIENT_ID` is set, and then it must also have an explicit
/// redirect URI and a mode-0400 secret file. An inline client secret in the
/// environment is ignored. Zero providers is valid: staff then sign in with
/// password + TOTP or a passkey.
pub fn load_release_oauth(origin: &str) -> Result<Vec<OauthProvider>, OauthConfigError> {
    let mut providers = Vec::new();
    if let Some(yandex) = yandex_from_env(origin, true)? {
        providers.push(yandex);
    }
    if let Some(google) = google_from_env(origin, true)? {
        providers.push(google);
    }
    Ok(providers)
}

fn google_from_env(
    origin: &str,
    files_only: bool,
) -> Result<Option<OauthProvider>, OauthConfigError> {
    let Some(client_id) = env_nonempty("UA_OAUTH_GOOGLE_CLIENT_ID") else {
        return Ok(None);
    };
    let client_secret = resolve_secret(
        "google",
        "UA_OAUTH_GOOGLE_CLIENT_SECRET_FILE",
        "UA_OAUTH_GOOGLE_CLIENT_SECRET",
        files_only,
    )?;
    let Some(client_secret) = client_secret else {
        return Ok(None);
    };
    let issuers = std::env::var("UA_OAUTH_GOOGLE_ISSUERS")
        .ok()
        .filter(|value| !value.is_empty())
        .map(|value| {
            value
                .split(',')
                .map(|item| item.trim().to_owned())
                .filter(|item| !item.is_empty())
                .collect()
        })
        .unwrap_or_else(|| {
            vec![
                "https://accounts.google.com".into(),
                "accounts.google.com".into(),
            ]
        });
    Ok(Some(OauthProvider {
        name: "google".into(),
        client_id,
        client_secret,
        authorize_url: env_or(
            "UA_OAUTH_GOOGLE_AUTHORIZE_URL",
            "https://accounts.google.com/o/oauth2/v2/auth",
        ),
        token_url: env_or(
            "UA_OAUTH_GOOGLE_TOKEN_URL",
            "https://oauth2.googleapis.com/token",
        ),
        userinfo_url: None,
        jwks_url: Some(env_or(
            "UA_OAUTH_GOOGLE_JWKS_URL",
            "https://www.googleapis.com/oauth2/v3/certs",
        )),
        issuers,
        scopes: "openid email profile".into(),
        optional_scope: None,
        redirect_uri: redirect_uri("UA_OAUTH_GOOGLE_REDIRECT_URI", origin, "google", files_only)?,
    }))
}

fn yandex_from_env(
    origin: &str,
    files_only: bool,
) -> Result<Option<OauthProvider>, OauthConfigError> {
    let Some(client_id) = env_nonempty("UA_OAUTH_YANDEX_CLIENT_ID") else {
        return Ok(None);
    };
    let client_secret = resolve_secret(
        "yandex",
        "UA_OAUTH_YANDEX_CLIENT_SECRET_FILE",
        "UA_OAUTH_YANDEX_CLIENT_SECRET",
        files_only,
    )?;
    let Some(client_secret) = client_secret else {
        return Ok(None);
    };
    Ok(Some(OauthProvider {
        name: "yandex".into(),
        client_id,
        client_secret,
        authorize_url: env_or(
            "UA_OAUTH_YANDEX_AUTHORIZE_URL",
            "https://oauth.yandex.ru/authorize",
        ),
        token_url: env_or("UA_OAUTH_YANDEX_TOKEN_URL", "https://oauth.yandex.ru/token"),
        userinfo_url: Some(env_or(
            "UA_OAUTH_YANDEX_USERINFO_URL",
            "https://login.yandex.ru/info",
        )),
        jwks_url: None,
        issuers: Vec::new(),
        scopes: "login:info".into(),
        optional_scope: Some("login:email".into()),
        redirect_uri: redirect_uri("UA_OAUTH_YANDEX_REDIRECT_URI", origin, "yandex", files_only)?,
    }))
}

fn resolve_secret(
    provider: &'static str,
    file_var: &str,
    inline_var: &str,
    files_only: bool,
) -> Result<Option<String>, OauthConfigError> {
    if let Some(path) = env_nonempty(file_var) {
        return Ok(Some(read_oauth_secret_file(provider, &path)?));
    }
    if files_only {
        let path = if provider == "yandex" {
            YANDEX_SECRET_FILE
        } else {
            GOOGLE_SECRET_FILE
        };
        return Err(OauthConfigError::MissingSecret {
            provider,
            path: path.to_owned(),
        });
    }
    Ok(env_nonempty(inline_var))
}

pub fn read_oauth_secret_file(
    provider: &'static str,
    path: &str,
) -> Result<String, OauthConfigError> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(_) => {
            return Err(OauthConfigError::MissingSecret {
                provider,
                path: path.to_owned(),
            })
        }
    };
    if meta.permissions().mode() & 0o777 != 0o400 {
        return Err(OauthConfigError::InsecureSecret {
            provider,
            path: path.to_owned(),
        });
    }
    let raw = std::fs::read_to_string(path).map_err(|_| OauthConfigError::MissingSecret {
        provider,
        path: path.to_owned(),
    })?;
    let secret = raw.strip_suffix('\n').unwrap_or(&raw);
    let secret = secret.strip_suffix('\r').unwrap_or(secret);
    if secret.is_empty() {
        return Err(OauthConfigError::EmptySecret {
            provider,
            path: path.to_owned(),
        });
    }
    Ok(secret.to_owned())
}

fn redirect_uri(
    env_name: &str,
    origin: &str,
    provider: &'static str,
    files_only: bool,
) -> Result<String, OauthConfigError> {
    if let Some(value) = env_nonempty(env_name) {
        return Ok(value);
    }
    if files_only {
        return Err(OauthConfigError::MissingRedirect(provider));
    }
    Ok(format!(
        "{}/api/auth/{provider}/callback",
        origin.trim_end_matches('/')
    ))
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn env_or(name: &str, default: &str) -> String {
    std::env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| default.to_owned())
}

#[derive(Deserialize)]
pub struct StartQuery {
    invitation: Option<String>,
    owner_link: Option<String>,
}

pub(crate) fn new_owner_token() -> String {
    b64(&random_bytes(32))
}

pub async fn start(
    State(state): State<AppState>,
    Path(provider_name): Path<String>,
    Query(query): Query<StartQuery>,
) -> Response {
    let Some(engine) = state.staff.as_ref() else {
        return not_configured();
    };
    let Some(provider) = engine.provider(&provider_name).cloned() else {
        return not_configured();
    };
    let owner_link_id =
        match owner_link_id_for_start(&state, engine, &provider.name, query.owner_link.as_deref())
            .await
        {
            Ok(id) => id,
            Err(response) => return response,
        };
    let invitation_id = if owner_link_id.is_some() {
        None
    } else {
        match invitation_id_for_start(&state, engine, query.invitation.as_deref()).await {
            Ok(id) => id,
            Err(response) => return response,
        }
    };
    let state_token = b64(&random_bytes(32));
    let verifier = b64(&random_bytes(32));
    let nonce = if provider.jwks_url.is_some() {
        Some(b64(&random_bytes(32)))
    } else {
        None
    };
    let cookie = b64(&random_bytes(32));
    let id = Uuid::new_v4().to_string();
    let expires = crate::now_secs().saturating_add(FLOW_TTL_SECS);
    if sqlx::query(
        "INSERT INTO oauth_flows (id, provider, state_hash, nonce_hash, pkce_verifier, cookie_hash, invitation_id, owner_link_id, expires_at, consumed_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,NULL)",
    )
    .bind(&id)
    .bind(&provider.name)
    .bind(sha256(state_token.as_bytes()).as_slice())
    .bind(nonce.as_ref().map(|value| sha256(value.as_bytes()).to_vec()))
    .bind(&verifier)
    .bind(sha256(cookie.as_bytes()).as_slice())
    .bind(&invitation_id)
    .bind(&owner_link_id)
    .bind(expires)
    .execute(&state.pool)
    .await
    .is_err()
    {
        return unavailable();
    }
    let challenge = b64(&Sha256::digest(verifier.as_bytes()));
    let location = authorization_request_url(&provider, &state_token, nonce.as_deref(), &challenge);
    let mut headers = HeaderMap::new();
    headers.insert(
        header::LOCATION,
        location
            .parse()
            .unwrap_or_else(|_| "https://invalid".parse().expect("static")),
    );
    headers.insert(
        header::SET_COOKIE,
        format!(
            "__Host-ua_oauth={cookie}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age={FLOW_TTL_SECS}"
        )
        .parse()
        .expect("cookie"),
    );
    (StatusCode::FOUND, headers).into_response()
}

pub fn authorization_request_url(
    provider: &OauthProvider,
    state: &str,
    nonce: Option<&str>,
    challenge: &str,
) -> String {
    let mut url = format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256",
        provider.authorize_url,
        enc(&provider.client_id),
        enc(&provider.redirect_uri),
        enc(&provider.scopes),
        enc(state),
        enc(challenge),
    );
    if let Some(optional) = &provider.optional_scope {
        url.push_str("&optional_scope=");
        url.push_str(&enc(optional));
    }
    if let Some(nonce) = nonce {
        url.push_str("&nonce=");
        url.push_str(&enc(nonce));
    }
    url
}

#[derive(Deserialize)]
pub struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
    #[allow(dead_code)]
    role: Option<String>,
}

pub async fn callback(
    State(state): State<AppState>,
    Path(provider_name): Path<String>,
    Query(query): Query<CallbackQuery>,
    headers: HeaderMap,
) -> Response {
    let Some(engine) = state.staff.as_ref() else {
        return finish(&state, &headers, bad_request());
    };
    let Some(provider) = engine.provider(&provider_name).cloned() else {
        return finish(&state, &headers, not_configured());
    };
    if query.error.is_some() || query.code.as_deref().unwrap_or("").is_empty() {
        return finish(&state, &headers, bad_request());
    }
    let Some(cookie) = cookie_value(&headers, "__Host-ua_oauth") else {
        return finish(&state, &headers, bad_request());
    };
    let Some(presented_state) = query.state.as_deref() else {
        return finish(&state, &headers, bad_request());
    };
    let flow = match take_flow(&state, &provider.name, cookie, presented_state).await {
        Ok(flow) => flow,
        Err(response) => return finish(&state, &headers, response),
    };
    let code = query.code.unwrap_or_default();
    let identity = match exchange_identity(provider, &flow, &code).await {
        Ok(identity) => identity,
        Err(response) => return finish(&state, &headers, response),
    };
    match continue_login(&state, engine, &flow, identity).await {
        Ok(response) => finish(&state, &headers, response),
        Err(response) => finish(&state, &headers, response),
    }
}

struct FlowRow {
    id: String,
    nonce_hash: Option<Vec<u8>>,
    pkce_verifier: String,
    invitation_id: Option<String>,
    owner_link_id: Option<String>,
}

struct Identity {
    subject: String,
    email_hint: Option<String>,
}

async fn take_flow(
    state: &AppState,
    provider: &str,
    cookie: &str,
    presented_state: &str,
) -> Result<FlowRow, Response> {
    let cookie_hash = sha256(cookie.as_bytes());
    let state_hash = sha256(presented_state.as_bytes());
    let mut tx = state.pool.begin().await.map_err(|_| unavailable())?;
    type FlowSql = (
        String,
        Vec<u8>,
        Option<Vec<u8>>,
        String,
        Option<String>,
        Option<String>,
        i64,
    );
    let row: Option<FlowSql> = sqlx::query_as(
        "SELECT id, state_hash, nonce_hash, pkce_verifier, invitation_id, owner_link_id, expires_at FROM oauth_flows WHERE provider = $1 AND cookie_hash = $2 AND consumed_at IS NULL",
    )
    .bind(provider)
    .bind(cookie_hash.as_slice())
    .fetch_optional(&mut *tx)
    .await
    .map_err(|_| unavailable())?;
    let Some(row) = row else {
        return Err(bad_request());
    };
    if row.6 < crate::now_secs() || !bool::from(row.1.as_slice().ct_eq(state_hash.as_slice())) {
        return Err(bad_request());
    }
    let updated: Option<String> = sqlx::query_scalar(
        "UPDATE oauth_flows SET consumed_at = $1 WHERE id = $2 AND consumed_at IS NULL RETURNING id",
    )
    .bind(crate::now_secs())
    .bind(&row.0)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|_| unavailable())?;
    if updated.is_none() || tx.commit().await.is_err() {
        return Err(bad_request());
    }
    Ok(FlowRow {
        id: row.0,
        nonce_hash: row.2,
        pkce_verifier: row.3,
        invitation_id: row.4,
        owner_link_id: row.5,
    })
}

async fn exchange_identity(
    provider: OauthProvider,
    flow: &FlowRow,
    code: &str,
) -> Result<Identity, Response> {
    let form = format!(
        "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&client_secret={}&code_verifier={}",
        enc(code),
        enc(&provider.redirect_uri),
        enc(&provider.client_id),
        enc(&provider.client_secret),
        enc(&flow.pkce_verifier),
    );
    let (status, body) = http_exchange(
        "POST",
        &provider.token_url,
        Some("application/x-www-form-urlencoded"),
        None,
        form.as_bytes(),
    )
    .await
    .map_err(|_| bad_request())?;
    if !(200..300).contains(&status) {
        return Err(bad_request());
    }
    let token: Value = serde_json::from_slice(&body).map_err(|_| bad_request())?;
    if provider.jwks_url.is_some() {
        let id_token = token
            .get("id_token")
            .and_then(Value::as_str)
            .ok_or_else(bad_request)?;
        return verify_id_token(&provider, flow, id_token).await;
    }
    let access = token
        .get("access_token")
        .and_then(Value::as_str)
        .ok_or_else(bad_request)?;
    let userinfo = provider.userinfo_url.clone().ok_or_else(bad_request)?;
    let (status, body) = http_exchange(
        "GET",
        &userinfo,
        None,
        Some(&format!("OAuth {access}")),
        b"",
    )
    .await
    .map_err(|_| bad_request())?;
    if !(200..300).contains(&status) {
        return Err(bad_request());
    }
    let profile: Value = serde_json::from_slice(&body).map_err(|_| bad_request())?;
    let subject = profile
        .get("id")
        .and_then(Value::as_str)
        .filter(|value| valid_subject(value))
        .ok_or_else(bad_request)?
        .to_owned();
    Ok(Identity {
        subject,
        email_hint: None,
    })
}

async fn verify_id_token(
    provider: &OauthProvider,
    flow: &FlowRow,
    id_token: &str,
) -> Result<Identity, Response> {
    let mut parts = id_token.split('.');
    let (Some(header_b64), Some(payload_b64), Some(sig_b64), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(bad_request());
    };
    let header: Value =
        serde_json::from_slice(&b64_decode(header_b64)?).map_err(|_| bad_request())?;
    if header.get("alg").and_then(Value::as_str) != Some("RS256") {
        return Err(bad_request());
    }
    let signing_input = format!("{header_b64}.{payload_b64}");
    let signature = b64_decode(sig_b64)?;
    let jwks_url = provider.jwks_url.clone().ok_or_else(bad_request)?;
    let (status, body) = http_exchange("GET", &jwks_url, None, None, b"")
        .await
        .map_err(|_| bad_request())?;
    if !(200..300).contains(&status) {
        return Err(bad_request());
    }
    let jwks: Value = serde_json::from_slice(&body).map_err(|_| bad_request())?;
    let kid = header.get("kid").and_then(Value::as_str);
    let key = jwk_key(jwks.get("keys").and_then(Value::as_array), kid).ok_or_else(bad_request)?;
    let verifying = VerifyingKey::<Sha256>::new(key);
    let signature =
        rsa::pkcs1v15::Signature::try_from(signature.as_slice()).map_err(|_| bad_request())?;
    verifying
        .verify(signing_input.as_bytes(), &signature)
        .map_err(|_| bad_request())?;
    let payload: Value =
        serde_json::from_slice(&b64_decode(payload_b64)?).map_err(|_| bad_request())?;
    let iss = payload.get("iss").and_then(Value::as_str).unwrap_or("");
    if !provider.issuers.iter().any(|item| item == iss) {
        return Err(bad_request());
    }
    if !audience_matches(payload.get("aud"), &provider.client_id) {
        return Err(bad_request());
    }
    let now = crate::now_secs().max(0) as u64;
    let exp = payload
        .get("exp")
        .and_then(Value::as_u64)
        .ok_or_else(bad_request)?;
    if exp + CLOCK_SKEW_SECS < now {
        return Err(bad_request());
    }
    if let Some(nbf) = payload.get("nbf").and_then(Value::as_u64) {
        if nbf > now.saturating_add(CLOCK_SKEW_SECS) {
            return Err(bad_request());
        }
    }
    let nonce = payload.get("nonce").and_then(Value::as_str).unwrap_or("");
    let nonce_hash = sha256(nonce.as_bytes());
    let Some(expected) = flow.nonce_hash.as_deref() else {
        return Err(bad_request());
    };
    if !bool::from(expected.ct_eq(nonce_hash.as_slice())) {
        return Err(bad_request());
    }
    let subject = payload
        .get("sub")
        .and_then(Value::as_str)
        .filter(|value| valid_subject(value))
        .ok_or_else(bad_request)?
        .to_owned();
    let email_hint = if payload.get("email_verified").and_then(Value::as_bool) == Some(true) {
        payload
            .get("email")
            .and_then(Value::as_str)
            .filter(|value| value.contains('@') && value.len() <= 200)
            .map(str::to_owned)
    } else {
        None
    };
    Ok(Identity {
        subject,
        email_hint,
    })
}

fn jwk_key(keys: Option<&Vec<Value>>, kid: Option<&str>) -> Option<RsaPublicKey> {
    let keys = keys?;
    let key = keys.iter().find(|key| {
        key.get("kty").and_then(Value::as_str) == Some("RSA")
            && key.get("alg").and_then(Value::as_str).unwrap_or("RS256") == "RS256"
            && kid.is_none_or(|wanted| key.get("kid").and_then(Value::as_str) == Some(wanted))
    })?;
    let n = b64_decode(key.get("n")?.as_str()?).ok()?;
    let e = b64_decode(key.get("e")?.as_str()?).ok()?;
    RsaPublicKey::new(BigUint::from_bytes_be(&n), BigUint::from_bytes_be(&e)).ok()
}

fn audience_matches(aud: Option<&Value>, client_id: &str) -> bool {
    match aud {
        Some(Value::String(value)) => value == client_id,
        Some(Value::Array(values)) => values.iter().any(|value| value.as_str() == Some(client_id)),
        _ => false,
    }
}

async fn continue_login(
    state: &AppState,
    engine: &StaffEngine,
    flow: &FlowRow,
    identity: Identity,
) -> Result<Response, Response> {
    let _ = flow.id;
    let provider =
        sqlx::query_scalar::<_, String>("SELECT provider FROM oauth_flows WHERE id = $1")
            .bind(&flow.id)
            .fetch_one(&state.pool)
            .await
            .map_err(|_| unavailable())?;
    let existing: Option<(String, bool, String)> = sqlx::query_as(
        "SELECT a.id, a.disabled, a.role FROM staff_identities i JOIN staff_accounts a ON a.id = i.staff_id WHERE i.provider = $1 AND i.subject = $2",
    )
    .bind(&provider)
    .bind(&identity.subject)
    .fetch_optional(&state.pool)
    .await
    .map_err(|_| unavailable())?;
    if let Some(email) = &identity.email_hint {
        let _ = sqlx::query(
            "UPDATE staff_identities SET email_hint = $1 WHERE provider = $2 AND subject = $3 AND email_hint IS NULL",
        )
        .bind(email)
        .bind(&provider)
        .bind(&identity.subject)
        .execute(&state.pool)
        .await;
    }
    if let Some((staff_id, disabled, role)) = existing {
        if disabled {
            return Err(forbidden());
        }
        let Some(role) = Role::parse(&role) else {
            return Err(forbidden());
        };
        let login: String = sqlx::query_scalar("SELECT login FROM staff_accounts WHERE id = $1")
            .bind(&staff_id)
            .fetch_one(&state.pool)
            .await
            .map_err(|_| unavailable())?;
        return issue_challenge(state, engine, &staff_id, &login, role).await;
    }
    if let Some(link_id) = flow.owner_link_id.clone() {
        return bind_owner_link(state, engine, &link_id, &provider, &identity).await;
    }
    let Some(invitation_id) = flow.invitation_id.clone() else {
        return Err(forbidden());
    };
    accept_new_identity(state, engine, &invitation_id, &provider, &identity).await
}

async fn bind_owner_link(
    state: &AppState,
    engine: &StaffEngine,
    link_id: &str,
    provider: &str,
    identity: &Identity,
) -> Result<Response, Response> {
    let mut tx = state.pool.begin().await.map_err(|_| unavailable())?;
    let row: Option<(String, i64, Option<i64>)> = sqlx::query_as(
        "SELECT provider, expires_at, consumed_at FROM owner_links WHERE id = $1 FOR UPDATE",
    )
    .bind(link_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|_| unavailable())?;
    let Some((link_provider, expires, consumed)) = row else {
        return Err(forbidden());
    };
    if link_provider != provider {
        return Err(forbidden());
    }
    if consumed.is_some() || expires < crate::now_secs() {
        return Err(gone());
    }
    let owner: Option<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT id, login, site_user_id FROM staff_accounts WHERE role = 'owner' AND disabled = FALSE ORDER BY created_at LIMIT 1 FOR UPDATE",
    )
    .fetch_optional(&mut *tx)
    .await
    .map_err(|_| unavailable())?;
    let Some((staff_id, login, site_user_id)) = owner else {
        return Err(forbidden());
    };
    let site_user_id = match site_user_id.filter(|id| !id.is_empty()) {
        Some(id) => id,
        None => return Err(unavailable()),
    };
    let already: Option<String> = sqlx::query_scalar(
        "SELECT provider FROM staff_identities WHERE staff_id = $1 AND provider = $2",
    )
    .bind(&staff_id)
    .bind(provider)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|_| unavailable())?;
    if already.is_some() {
        return Err(forbidden());
    }
    if sqlx::query(
        "INSERT INTO staff_identities (provider, subject, staff_id, site_user_id, email_hint) VALUES ($1,$2,$3,$4,NULL)",
    )
    .bind(provider)
    .bind(&identity.subject)
    .bind(&staff_id)
    .bind(&site_user_id)
    .execute(&mut *tx)
    .await
    .is_err()
        || sqlx::query("UPDATE owner_links SET consumed_at = $1 WHERE id = $2 AND consumed_at IS NULL")
            .bind(crate::now_secs())
            .bind(link_id)
            .execute(&mut *tx)
            .await
            .is_err()
        || crate::staff_auth::audit_tx(&mut tx, &login, "auth.owner_link", "owner", "bound")
            .await
            .is_err()
    {
        return Err(unavailable());
    }
    if tx.commit().await.is_err() {
        return Err(unavailable());
    }
    issue_challenge(state, engine, &staff_id, &login, Role::Owner).await
}

async fn owner_link_id_for_start(
    state: &AppState,
    engine: &StaffEngine,
    provider: &str,
    token: Option<&str>,
) -> Result<Option<String>, Response> {
    let Some(token) = token.filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let hash = recovery_hash(&engine.factor_key_bytes(), token);
    let row: Option<(String, String, i64, Option<i64>)> = sqlx::query_as(
        "SELECT id, provider, expires_at, consumed_at FROM owner_links WHERE token_hash = $1",
    )
    .bind(hash.as_slice())
    .fetch_optional(&state.pool)
    .await
    .map_err(|_| unavailable())?;
    let Some((id, link_provider, expires, consumed)) = row else {
        return Err(forbidden());
    };
    if link_provider != provider {
        return Err(forbidden());
    }
    if consumed.is_some() || expires < crate::now_secs() {
        return Err(gone());
    }
    Ok(Some(id))
}

async fn accept_new_identity(
    state: &AppState,
    engine: &StaffEngine,
    invitation_id: &str,
    provider: &str,
    identity: &Identity,
) -> Result<Response, Response> {
    let mut tx = state.pool.begin().await.map_err(|_| unavailable())?;
    let row: Option<(String, i64, Option<i64>)> = sqlx::query_as(
        "SELECT role, expires_at, consumed_at FROM staff_invitations WHERE id = $1 FOR UPDATE",
    )
    .bind(invitation_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|_| unavailable())?;
    let Some((role_name, expires, consumed)) = row else {
        return Err(forbidden());
    };
    if consumed.is_some() || expires < crate::now_secs() {
        return Err(gone());
    }
    let Some(role) = Role::parse(&role_name) else {
        return Err(forbidden());
    };
    if role == Role::Owner {
        return Err(forbidden());
    }
    let staff_id = Uuid::new_v4().to_string();
    let login = oauth_login(provider, &identity.subject);
    let site_user_id = Uuid::new_v4().to_string();
    if sqlx::query(
        "INSERT INTO staff_accounts (id, login, role, password_phc, disabled, created_at, site_user_id) VALUES ($1,$2,$3,$4,TRUE,$5,$6)",
    )
    .bind(&staff_id)
    .bind(&login)
    .bind(role.as_str())
    .bind(engine_dummy(engine))
    .bind(crate::now_secs())
    .bind(&site_user_id)
    .execute(&mut *tx)
    .await
    .is_err()
        || sqlx::query(
            "INSERT INTO staff_identities (provider, subject, staff_id, site_user_id, email_hint) VALUES ($1,$2,$3,$4,$5)",
        )
        .bind(provider)
        .bind(&identity.subject)
        .bind(&staff_id)
        .bind(&site_user_id)
        .bind(&identity.email_hint)
        .execute(&mut *tx)
        .await
        .is_err()
        || sqlx::query(
            "UPDATE staff_invitations SET provider = $1, subject = $2, staff_id = $3 WHERE id = $4",
        )
        .bind(provider)
        .bind(&identity.subject)
        .bind(&staff_id)
        .bind(invitation_id)
        .execute(&mut *tx)
        .await
        .is_err()
    {
        return Err(unavailable());
    }
    let issued = insert_pending(&mut tx, engine, &staff_id, &login, "enroll").await?;
    if tx.commit().await.is_err() {
        return Err(unavailable());
    }
    Ok(challenge_response(
        engine,
        "enroll",
        &issued.0,
        &issued.1,
        &[],
    ))
}

fn engine_dummy(engine: &StaffEngine) -> String {
    engine.dummy_password_phc()
}

async fn issue_challenge(
    state: &AppState,
    engine: &StaffEngine,
    staff_id: &str,
    login: &str,
    _role: Role,
) -> Result<Response, Response> {
    let (totp, passkeys) = crate::staff_auth::factor_counts_for(state, staff_id).await?;
    let purpose = if totp || passkeys > 0 {
        "second_factor"
    } else {
        "enroll"
    };
    let mut tx = state.pool.begin().await.map_err(|_| unavailable())?;
    let issued = insert_pending(&mut tx, engine, staff_id, login, purpose).await?;
    if tx.commit().await.is_err() {
        return Err(unavailable());
    }
    let mut methods = Vec::new();
    if totp {
        methods.push("totp");
    }
    if passkeys > 0 {
        methods.push("passkey");
    }
    Ok(challenge_response(
        engine, purpose, &issued.0, &issued.1, &methods,
    ))
}

async fn insert_pending(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    engine: &StaffEngine,
    staff_id: &str,
    _login: &str,
    purpose: &str,
) -> Result<(String, String), Response> {
    let pending_id = Uuid::new_v4().to_string();
    let csrf = Uuid::new_v4().to_string();
    let expires = crate::now_secs().saturating_add(engine.pending_seconds());
    if sqlx::query("DELETE FROM sessions WHERE staff_id = $1")
        .bind(staff_id)
        .execute(&mut **tx)
        .await
        .is_err()
        || sqlx::query("DELETE FROM pending_logins WHERE staff_id = $1")
            .bind(staff_id)
            .execute(&mut **tx)
            .await
            .is_err()
        || sqlx::query(
            "INSERT INTO pending_logins (id, staff_id, csrf_token, purpose, expires_at) VALUES ($1,$2,$3,$4,$5)",
        )
        .bind(&pending_id)
        .bind(staff_id)
        .bind(&csrf)
        .bind(purpose)
        .bind(expires)
        .execute(&mut **tx)
        .await
        .is_err()
    {
        return Err(unavailable());
    }
    Ok((pending_id, csrf))
}

fn challenge_response(
    engine: &StaffEngine,
    purpose: &str,
    pending_id: &str,
    csrf: &str,
    methods: &[&str],
) -> Response {
    json_with_cookies(
        StatusCode::OK,
        json!({
            "status": purpose,
            "methods": methods,
            "csrf_token": csrf,
        }),
        &[
            format!(
                "__Host-ua_pending={pending_id}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age={}",
                engine.pending_seconds()
            ),
            "__Host-ua_session=; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=0".into(),
            "__Host-ua_oauth=; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=0".into(),
        ],
    )
}

pub async fn pending(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(engine) = state.staff.as_ref() else {
        return not_configured();
    };
    let Some(id) = cookie_value(&headers, "__Host-ua_pending") else {
        return crate::staff_auth::invalid_credentials();
    };
    let row: Option<(String, String, String, i64, bool, i64)> = match sqlx::query_as(
        "SELECT p.csrf_token, p.purpose, a.login, p.expires_at, exists(SELECT 1 FROM totp_factors WHERE staff_id = a.id AND confirmed = TRUE), (SELECT count(*) FROM passkeys WHERE staff_id = a.id AND revoked_at IS NULL) FROM pending_logins p JOIN staff_accounts a ON a.id = p.staff_id WHERE p.id = $1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await
    {
        Ok(row) => row,
        Err(_) => return unavailable(),
    };
    let Some((csrf, purpose, _login, expires, totp, passkeys)) = row else {
        return crate::staff_auth::invalid_credentials();
    };
    if expires < crate::now_secs() {
        return crate::staff_auth::invalid_credentials();
    }
    let mut methods = Vec::new();
    if totp {
        methods.push("totp");
    }
    if passkeys > 0 {
        methods.push("passkey");
    }
    let _ = engine;
    Json(json!({
        "status": purpose,
        "methods": methods,
        "csrf_token": csrf,
    }))
    .into_response()
}

pub async fn create_invitation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let staff = match crate::staff_auth::require_manager(&state, &headers).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    let Some(role) = body
        .get("role")
        .and_then(Value::as_str)
        .and_then(Role::parse)
        .filter(|role| *role != Role::Owner)
    else {
        return invalid_payload();
    };
    let Some(engine) = state.staff.as_ref() else {
        return not_configured();
    };
    let token = b64(&random_bytes(32));
    let id = Uuid::new_v4().to_string();
    let expires = crate::now_secs().saturating_add(INVITE_TTL_SECS);
    if sqlx::query(
        "INSERT INTO staff_invitations (id, token_hash, role, created_by, expires_at) VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(&id)
    .bind(recovery_hash(&engine.factor_key_bytes(), &token).as_slice())
    .bind(role.as_str())
    .bind(&staff.actor)
    .bind(expires)
    .execute(&state.pool)
    .await
    .is_err()
    {
        return unavailable();
    }
    (
        StatusCode::CREATED,
        Json(json!({
            "id": id,
            "token": token,
            "role": role.as_str(),
            "expires_at": expires,
        })),
    )
        .into_response()
}

pub async fn accept_invitation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let _ignored_role = body.get("role");
    let Some(engine) = state.staff.as_ref() else {
        return not_configured();
    };
    if require_origin(&state, &headers).is_err() {
        return csrf();
    }
    let Some(pending_id) = cookie_value(&headers, "__Host-ua_pending") else {
        return forbidden();
    };
    let token = body.get("token").and_then(Value::as_str).unwrap_or("");
    let token_hash = recovery_hash(&engine.factor_key_bytes(), token);
    let mut tx = match state.pool.begin().await {
        Ok(tx) => tx,
        Err(_) => return unavailable(),
    };
    let pending: Option<(String, String, i64)> = match sqlx::query_as(
        "SELECT p.staff_id, p.csrf_token, p.expires_at FROM pending_logins p WHERE p.id = $1 AND p.purpose = 'enroll'",
    )
    .bind(pending_id)
    .fetch_optional(&mut *tx)
    .await
    {
        Ok(pending) => pending,
        Err(_) => return unavailable(),
    };
    let Some((staff_id, csrf, expires)) = pending else {
        return forbidden();
    };
    let supplied = headers
        .get("x-csrf-token")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if !crate::csrf_matches(supplied, &csrf) || expires < crate::now_secs() {
        return forbidden();
    }
    let factors = match crate::staff_auth::factor_counts_tx(&mut tx, &staff_id).await {
        Ok(factors) => factors,
        Err(response) => return response,
    };
    if !factors.0 && factors.1 == 0 {
        return forbidden();
    }
    let invite: Option<(String, i64, Option<i64>, Option<String>)> = match sqlx::query_as(
        "SELECT id, expires_at, consumed_at, staff_id FROM staff_invitations WHERE token_hash = $1 FOR UPDATE",
    )
    .bind(token_hash.as_slice())
    .fetch_optional(&mut *tx)
    .await
    {
        Ok(invite) => invite,
        Err(_) => return unavailable(),
    };
    let Some((id, invite_expires, consumed, bound)) = invite else {
        return forbidden();
    };
    if consumed.is_some() || invite_expires < crate::now_secs() {
        return gone();
    }
    if bound.as_deref() != Some(staff_id.as_str()) {
        return forbidden();
    }
    if sqlx::query("UPDATE staff_invitations SET consumed_at = $1 WHERE id = $2")
        .bind(crate::now_secs())
        .bind(&id)
        .execute(&mut *tx)
        .await
        .is_err()
        || tx.commit().await.is_err()
    {
        return unavailable();
    }
    StatusCode::NO_CONTENT.into_response()
}

pub async fn activate_invitation(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let staff = match crate::staff_auth::require_manager(&state, &headers).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    let mut tx = match state.pool.begin().await {
        Ok(tx) => tx,
        Err(_) => return unavailable(),
    };
    let row: Option<(String, Option<i64>, String)> = match sqlx::query_as(
        "SELECT a.id, i.consumed_at, a.role FROM staff_invitations i JOIN staff_accounts a ON a.id = i.staff_id WHERE i.id = $1 FOR UPDATE",
    )
    .bind(&id)
    .fetch_optional(&mut *tx)
    .await
    {
        Ok(row) => row,
        Err(_) => return unavailable(),
    };
    let Some((staff_id, consumed, role_name)) = row else {
        return not_found();
    };
    if consumed.is_none() {
        return problem(Problem::new(
            409,
            "not_ready",
            "Not ready",
            "the invitation is not accepted yet",
        ));
    }
    let Some(role) = Role::parse(&role_name) else {
        return unavailable();
    };
    if sqlx::query("UPDATE staff_accounts SET disabled = FALSE WHERE id = $1")
        .bind(&staff_id)
        .execute(&mut *tx)
        .await
        .is_err()
    {
        return unavailable();
    }
    if sync_staff_mirror(
        &state,
        staff.staff_id.as_deref().unwrap_or(""),
        &staff_id,
        Some(role),
        crate::staff_auth::signed_step_up_at(&state, staff.step_up_until),
    )
    .await
    .is_err()
        || tx.commit().await.is_err()
    {
        return unavailable();
    }
    StatusCode::NO_CONTENT.into_response()
}

pub async fn list_invitations(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let staff = match crate::staff_auth::require_manager(&state, &headers).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    let _ = staff;
    let rows = match sqlx::query_as::<_, (String, String, i64, Option<i64>, bool)>(
        "SELECT i.id, i.role, i.expires_at, i.consumed_at, coalesce(a.disabled, TRUE) FROM staff_invitations i LEFT JOIN staff_accounts a ON a.id = i.staff_id ORDER BY i.expires_at",
    )
    .fetch_all(&state.pool)
    .await
    {
        Ok(rows) => rows,
        Err(_) => return unavailable(),
    };
    let invitations: Vec<_> = rows
        .into_iter()
        .map(|(id, role, expires_at, consumed_at, disabled)| {
            json!({
                "id": id,
                "role": role,
                "expires_at": expires_at,
                "accepted": consumed_at.is_some(),
                "active": consumed_at.is_some() && !disabled,
            })
        })
        .collect();
    Json(json!({ "invitations": invitations })).into_response()
}

async fn invitation_id_for_start(
    state: &AppState,
    engine: &StaffEngine,
    token: Option<&str>,
) -> Result<Option<String>, Response> {
    let Some(token) = token.filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let hash = recovery_hash(&engine.factor_key_bytes(), token);
    let row: Option<(String, i64, Option<i64>)> = sqlx::query_as(
        "SELECT id, expires_at, consumed_at FROM staff_invitations WHERE token_hash = $1",
    )
    .bind(hash.as_slice())
    .fetch_optional(&state.pool)
    .await
    .map_err(|_| unavailable())?;
    let Some((id, expires, consumed)) = row else {
        return Ok(None);
    };
    if consumed.is_some() || expires < crate::now_secs() {
        return Err(gone());
    }
    Ok(Some(id))
}

fn oauth_login(provider: &str, subject: &str) -> String {
    let digest = Sha256::digest(format!("{provider}\n{subject}").as_bytes());
    format!("s{}", hex_prefix(&digest[..10]))
}

fn hex_prefix(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn valid_subject(value: &str) -> bool {
    let len = value.len();
    (1..=128).contains(&len)
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.')
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn b64_decode(value: &str) -> Result<Vec<u8>, Response> {
    URL_SAFE_NO_PAD
        .decode(value)
        .or_else(|_| URL_SAFE_NO_PAD.decode(format!("{value}===")))
        .map_err(|_| bad_request())
}

fn enc(value: &str) -> String {
    urlencoding_min(value)
}

fn urlencoding_min(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn cookie_value<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let cookie = headers.get(header::COOKIE)?.to_str().ok()?;
    cookie.split(';').find_map(|part| {
        let (key, value) = part.trim().split_once('=')?;
        (key == name).then_some(value)
    })
}

fn wants_json(headers: &HeaderMap) -> bool {
    headers
        .get(header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.contains("application/json"))
}

fn finish(state: &AppState, headers: &HeaderMap, response: Response) -> Response {
    if wants_json(headers) {
        return response;
    }
    let status = response.status();
    let target = if status.is_success() {
        format!("{}/", state.shell_origin.trim_end_matches('/'))
    } else if status == StatusCode::GONE {
        format!(
            "{}/?auth_error=gone",
            state.shell_origin.trim_end_matches('/')
        )
    } else if status == StatusCode::FORBIDDEN {
        format!(
            "{}/?auth_error=forbidden",
            state.shell_origin.trim_end_matches('/')
        )
    } else {
        format!(
            "{}/?auth_error=invalid",
            state.shell_origin.trim_end_matches('/')
        )
    };
    let mut headers = HeaderMap::new();
    if let Ok(location) = target.parse() {
        headers.insert(header::LOCATION, location);
    }
    for value in response.headers().get_all(header::SET_COOKIE) {
        if let Ok(cookie) = value.to_str() {
            if let Ok(parsed) = cookie.parse() {
                headers.append(header::SET_COOKIE, parsed);
            }
        }
    }
    (StatusCode::FOUND, headers).into_response()
}

fn json_with_cookies(status: StatusCode, body: Value, cookies: &[String]) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        "application/json".parse().expect("content type"),
    );
    for cookie in cookies {
        if let Ok(parsed) = cookie.parse() {
            headers.append(header::SET_COOKIE, parsed);
        }
    }
    (status, headers, body.to_string()).into_response()
}

async fn http_exchange(
    method: &str,
    url: &str,
    content_type: Option<&str>,
    authorization: Option<&str>,
    body: &[u8],
) -> Result<(u16, Vec<u8>), ()> {
    let parsed = url::Url::parse(url).map_err(|_| ())?;
    let scheme = parsed.scheme();
    let host = parsed.host_str().ok_or(())?.to_owned();
    if scheme == "http" {
        let ip_ok = host == "localhost"
            || host
                .parse::<std::net::IpAddr>()
                .is_ok_and(crate::loopback_ip);
        if !ip_ok {
            return Err(());
        }
    } else if scheme != "https" {
        return Err(());
    }
    let port = parsed.port_or_known_default().ok_or(())?;
    let mut path = if parsed.path().is_empty() {
        "/".to_owned()
    } else {
        parsed.path().to_owned()
    };
    if let Some(query) = parsed.query() {
        path.push('?');
        path.push_str(query);
    }
    let addr = tokio::net::lookup_host((host.as_str(), port))
        .await
        .map_err(|_| ())?
        .next()
        .ok_or(())?;
    let stream = tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(addr))
        .await
        .map_err(|_| ())?
        .map_err(|_| ())?;
    let mut request = hyper::Request::builder()
        .method(method)
        .uri(path)
        .header("host", host_header(&host, port, scheme == "https"));
    if let Some(content_type) = content_type {
        request = request.header("content-type", content_type);
    }
    if let Some(authorization) = authorization {
        request = request.header("authorization", authorization);
    }
    let request = request
        .body(Full::new(Bytes::copy_from_slice(body)))
        .map_err(|_| ())?;
    if scheme == "https" {
        let tls = tls_stream(stream, &host).await?;
        send_request(tls, request).await
    } else {
        send_request(stream, request).await
    }
}

fn host_header(host: &str, port: u16, https: bool) -> String {
    let default = if https { 443 } else { 80 };
    if port == default {
        host.to_owned()
    } else {
        format!("{host}:{port}")
    }
}

async fn tls_stream(
    stream: TcpStream,
    host: &str,
) -> Result<tokio_rustls::client::TlsStream<TcpStream>, ()> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(host.to_owned()).map_err(|_| ())?;
    tokio_rustls::TlsConnector::from(std::sync::Arc::new(config))
        .connect(name, stream)
        .await
        .map_err(|_| ())
}

async fn send_request<IO>(
    io: IO,
    request: hyper::Request<Full<Bytes>>,
) -> Result<(u16, Vec<u8>), ()>
where
    IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let io = TokioIo::new(io);
    let (mut sender, connection) = hyper::client::conn::http1::handshake(io)
        .await
        .map_err(|_| ())?;
    tokio::spawn(async move {
        let _ = connection.await;
    });
    let response = tokio::time::timeout(Duration::from_secs(10), sender.send_request(request))
        .await
        .map_err(|_| ())?
        .map_err(|_| ())?;
    let status = response.status();
    if status.is_redirection() {
        return Err(());
    }
    let bytes = http_body_util::Limited::new(response.into_body(), 1024 * 1024)
        .collect()
        .await
        .map_err(|_| ())?
        .to_bytes();
    Ok((status.as_u16(), bytes.to_vec()))
}

fn bad_request() -> Response {
    problem(Problem::new(
        400,
        "invalid_request",
        "Invalid request",
        "the sign-in request was rejected",
    ))
}

fn forbidden() -> Response {
    problem(Problem::new(
        403,
        "forbidden",
        "Forbidden",
        "the role cannot do that",
    ))
}

fn gone() -> Response {
    problem(Problem::new(
        410,
        "gone",
        "Gone",
        "the invitation is no longer valid",
    ))
}

fn not_configured() -> Response {
    problem(Problem::new(
        404,
        "not_found",
        "Not found",
        "staff auth is not configured",
    ))
}

fn unavailable() -> Response {
    problem(Problem::new(
        503,
        "unavailable",
        "Unavailable",
        "the request was not completed",
    ))
}

fn not_found() -> Response {
    problem(Problem::new(
        404,
        "not_found",
        "Not found",
        "that record was not found",
    ))
}

fn invalid_payload() -> Response {
    problem(Problem::new(
        422,
        "invalid_payload",
        "Invalid payload",
        "the staff fields were rejected",
    ))
}

fn csrf() -> Response {
    problem(Problem::new(
        403,
        "csrf",
        "CSRF rejected",
        "missing or foreign CSRF token or Origin",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    const YANDEX_CLIENT_ID: &str = "example-yandex-client-id";
    const GOOGLE_CLIENT_ID: &str = "000000000000-example.apps.googleusercontent.com";
    const YANDEX_REDIRECT_URI: &str = "https://admin.example.com/api/auth/yandex/callback";
    const GOOGLE_REDIRECT_URI: &str = "https://admin.example.com/api/auth/google/callback";

    const SECRET: &str = "oauth-secret-sentinel-9f3a";

    fn yandex() -> OauthProvider {
        OauthProvider {
            name: "yandex".into(),
            client_id: YANDEX_CLIENT_ID.into(),
            client_secret: SECRET.into(),
            authorize_url: "https://oauth.yandex.ru/authorize".into(),
            token_url: "https://oauth.yandex.ru/token".into(),
            userinfo_url: Some("https://login.yandex.ru/info".into()),
            jwks_url: None,
            issuers: Vec::new(),
            scopes: "login:info".into(),
            optional_scope: Some("login:email".into()),
            redirect_uri: YANDEX_REDIRECT_URI.into(),
        }
    }

    fn google() -> OauthProvider {
        OauthProvider {
            name: "google".into(),
            client_id: GOOGLE_CLIENT_ID.into(),
            client_secret: SECRET.into(),
            authorize_url: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token_url: "https://oauth2.googleapis.com/token".into(),
            userinfo_url: None,
            jwks_url: Some("https://www.googleapis.com/oauth2/v3/certs".into()),
            issuers: vec![
                "https://accounts.google.com".into(),
                "accounts.google.com".into(),
            ],
            scopes: "openid email profile".into(),
            optional_scope: None,
            redirect_uri: GOOGLE_REDIRECT_URI.into(),
        }
    }

    #[test]
    fn registered_authorize_urls_use_the_admin_redirect() {
        let yandex = authorization_request_url(&yandex(), "STATE", None, "CHALLENGE");
        assert_eq!(
            yandex,
            "https://oauth.yandex.ru/authorize?response_type=code&client_id=example-yandex-client-id&redirect_uri=https%3A%2F%2Fadmin.example.com%2Fapi%2Fauth%2Fyandex%2Fcallback&scope=login%3Ainfo&state=STATE&code_challenge=CHALLENGE&code_challenge_method=S256&optional_scope=login%3Aemail"
        );
        assert!(!yandex.contains(SECRET));
        let google = authorization_request_url(&google(), "STATE", Some("NONCE"), "CHALLENGE");
        assert_eq!(
            google,
            "https://accounts.google.com/o/oauth2/v2/auth?response_type=code&client_id=000000000000-example.apps.googleusercontent.com&redirect_uri=https%3A%2F%2Fadmin.example.com%2Fapi%2Fauth%2Fgoogle%2Fcallback&scope=openid%20email%20profile&state=STATE&code_challenge=CHALLENGE&code_challenge_method=S256&nonce=NONCE"
        );
        assert!(!google.contains(SECRET));
    }

    #[test]
    fn production_example_lists_placeholders_and_secret_files_only() {
        let example = include_str!("../../../docs/ops/admin-bff.production.env.example");
        assert!(example.contains("UA_OAUTH_YANDEX_CLIENT_ID="));
        assert!(example.contains("UA_OAUTH_GOOGLE_CLIENT_ID="));
        assert!(example.contains("admin.example.com/api/auth/yandex/callback"));
        assert!(example.contains("admin.example.com/api/auth/google/callback"));
        assert!(!example.contains("apps.googleusercontent.com\n"));
        assert!(example.contains(YANDEX_SECRET_FILE));
        assert!(example.contains(GOOGLE_SECRET_FILE));
        assert!(!example.contains("UA_OAUTH_YANDEX_CLIENT_SECRET="));
        assert!(!example.contains("UA_OAUTH_GOOGLE_CLIENT_SECRET="));
        assert!(!example.contains(SECRET));
    }

    #[test]
    fn release_oauth_refuses_a_missing_empty_or_open_secret_without_logging_it() {
        let _guard = ENV_LOCK.lock().expect("env lock");
        let dir = std::env::temp_dir().join(format!("ua-oauth-{}", Uuid::new_v4().simple()));
        std::fs::create_dir(&dir).unwrap();
        let yandex_path = dir.join("yandex_client_secret");
        let google_path = dir.join("google_client_secret");
        write_mode(&google_path, SECRET, 0o400);
        let previous = clear_oauth_env();

        let none = load_release_oauth("https://admin.example.com").expect("zero providers");
        assert!(
            none.is_empty(),
            "release must start without any oauth provider"
        );
        std::env::set_var("UA_OAUTH_GOOGLE_CLIENT_ID", GOOGLE_CLIENT_ID);
        std::env::set_var("UA_OAUTH_GOOGLE_REDIRECT_URI", GOOGLE_REDIRECT_URI);
        std::env::set_var("UA_OAUTH_GOOGLE_CLIENT_SECRET_FILE", &google_path);
        let one = load_release_oauth("https://admin.example.com").expect("one provider");
        assert_eq!(one.len(), 1, "a single provider is enough");
        assert_eq!(one[0].name, "google");

        std::env::set_var("UA_OAUTH_YANDEX_CLIENT_ID", YANDEX_CLIENT_ID);
        std::env::set_var("UA_OAUTH_GOOGLE_CLIENT_ID", GOOGLE_CLIENT_ID);
        std::env::set_var("UA_OAUTH_YANDEX_REDIRECT_URI", YANDEX_REDIRECT_URI);
        std::env::set_var("UA_OAUTH_GOOGLE_REDIRECT_URI", GOOGLE_REDIRECT_URI);
        std::env::set_var(
            "UA_OAUTH_YANDEX_CLIENT_SECRET",
            "inline-secret-must-not-be-used",
        );
        std::env::set_var("UA_OAUTH_GOOGLE_CLIENT_SECRET_FILE", &google_path);

        let missing = match load_release_oauth("https://admin.example.com") {
            Err(error) => error,
            Ok(_) => panic!("expected a missing yandex secret file"),
        };
        let missing_text = missing.to_string();
        assert!(missing_text.contains("yandex oauth secret file is missing"));
        assert!(!missing_text.contains(SECRET));
        assert!(!missing_text.contains("inline-secret-must-not-be-used"));

        write_mode(&yandex_path, "", 0o400);
        std::env::set_var("UA_OAUTH_YANDEX_CLIENT_SECRET_FILE", &yandex_path);
        let empty = match load_release_oauth("https://admin.example.com") {
            Err(error) => error,
            Ok(_) => panic!("expected an empty yandex secret file"),
        };
        assert!(empty
            .to_string()
            .contains("yandex oauth secret file is empty"));
        assert!(!empty.to_string().contains(SECRET));

        write_mode(&yandex_path, SECRET, 0o644);
        let open = match load_release_oauth("https://admin.example.com") {
            Err(error) => error,
            Ok(_) => panic!("expected a world-readable yandex secret file"),
        };
        let open_text = open.to_string();
        assert!(open_text.contains("must be mode 0400"));
        assert!(!open_text.contains(SECRET));

        write_mode(&yandex_path, SECRET, 0o400);
        let loaded = match load_release_oauth("https://admin.example.com") {
            Ok(loaded) => loaded,
            Err(error) => panic!("release oauth refused a mode 0400 secret: {error}"),
        };
        assert_eq!(loaded[0].redirect_uri, YANDEX_REDIRECT_URI);
        assert_eq!(loaded[1].redirect_uri, GOOGLE_REDIRECT_URI);
        assert_eq!(loaded[0].client_secret, SECRET);
        assert_eq!(loaded[1].client_secret, SECRET);
        write_mode(&yandex_path, &format!("{SECRET}\n"), 0o400);
        let stripped = match load_release_oauth("https://admin.example.com") {
            Ok(loaded) => loaded,
            Err(error) => panic!("release oauth refused a trailing newline: {error}"),
        };
        assert_eq!(stripped[0].client_secret, SECRET);
        write_mode(&yandex_path, SECRET, 0o600);
        let owner_write = match load_release_oauth("https://admin.example.com") {
            Err(error) => error,
            Ok(_) => panic!("expected mode 0600 to be refused"),
        };
        assert!(owner_write.to_string().contains("must be mode 0400"));
        assert!(!owner_write.to_string().contains(SECRET));
        let yandex_url = authorization_request_url(&loaded[0], "STATE", None, "CHALLENGE");
        assert!(!yandex_url.contains(SECRET));
        assert!(!format!("{missing_text} {open_text}").contains(SECRET));

        restore_oauth_env(previous);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn write_mode(path: &std::path::Path, contents: &str, mode: u32) {
        if path.exists() {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .unwrap();
        file.write_all(contents.as_bytes()).unwrap();
        file.sync_all().unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn clear_oauth_env() -> Vec<(&'static str, Option<String>)> {
        let keys = [
            "UA_OAUTH_YANDEX_CLIENT_ID",
            "UA_OAUTH_YANDEX_CLIENT_SECRET",
            "UA_OAUTH_YANDEX_CLIENT_SECRET_FILE",
            "UA_OAUTH_YANDEX_REDIRECT_URI",
            "UA_OAUTH_GOOGLE_CLIENT_ID",
            "UA_OAUTH_GOOGLE_CLIENT_SECRET",
            "UA_OAUTH_GOOGLE_CLIENT_SECRET_FILE",
            "UA_OAUTH_GOOGLE_REDIRECT_URI",
        ];
        keys.into_iter()
            .map(|key| {
                let previous = std::env::var(key).ok();
                std::env::remove_var(key);
                (key, previous)
            })
            .collect()
    }

    fn restore_oauth_env(previous: Vec<(&'static str, Option<String>)>) {
        for (key, value) in previous {
            match value {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
    }
}
