//! ADM-AUTH acceptance. The provider is a local mock. No live Google or Yandex.

use adapter_client::{AdapterCall, AdapterResponse, BoxFut, ClientError, Operation};
use admin_bff::{bootstrap_owner, issue_owner_link, migrate, router_with_staff, StaffParams};
use admin_core::{base32_decode, totp_sha1};
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rsa::pkcs1v15::SigningKey;
use rsa::traits::PublicKeyParts;
use rsa::RsaPrivateKey;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use signature::{SignatureEncoding, Signer};
use site_rust::{drop_database, ephemeral_database};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const PASSWORD: &str = "local-fixture-pass-1";
const ORIGIN: &str = "https://localhost";
const SUBJECT: &str = "owner-sub-1";

struct Rec {
    ops: Mutex<Vec<Operation>>,
}

impl AdapterCall for Rec {
    fn execute<'a>(
        &'a self,
        operation: Operation,
    ) -> BoxFut<'a, Result<AdapterResponse, ClientError>> {
        self.ops.lock().expect("ops").push(operation);
        Box::pin(async {
            Ok(AdapterResponse {
                status: 200,
                body: b"{}".to_vec(),
            })
        })
    }
}

struct Mock {
    inner: Arc<Mutex<MockInner>>,
    addr: std::net::SocketAddr,
}

struct MockInner {
    challenge: String,
    nonce: String,
    subject: String,
    email_verified: bool,
    pkce_ok: bool,
}

impl Mock {
    async fn start() -> Self {
        let mut rng = rand::thread_rng();
        let key = RsaPrivateKey::new(&mut rng, 2048).unwrap();
        let inner = Arc::new(Mutex::new(MockInner {
            challenge: String::new(),
            nonce: String::new(),
            subject: SUBJECT.into(),
            email_verified: false,
            pkce_ok: false,
        }));
        let app = Router::new()
            .route("/jwks", axum::routing::get(jwks))
            .route("/token", axum::routing::post(token))
            .route("/yinfo", axum::routing::get(yinfo))
            .with_state((inner.clone(), key.clone()));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Self { inner, addr }
    }

    fn base(&self) -> String {
        format!("http://{}", self.addr)
    }
}

async fn jwks(State((inner, key)): State<(Arc<Mutex<MockInner>>, RsaPrivateKey)>) -> Response {
    let _ = inner;
    let public = key.to_public_key();
    Json(json!({
        "keys": [{
            "kty": "RSA",
            "alg": "RS256",
            "use": "sig",
            "kid": "test",
            "n": b64(&public.n().to_bytes_be()),
            "e": b64(&public.e().to_bytes_be()),
        }]
    }))
    .into_response()
}

async fn token(
    State((inner, key)): State<(Arc<Mutex<MockInner>>, RsaPrivateKey)>,
    body: String,
) -> Response {
    let form = form_map(&body);
    let mut guard = inner.lock().expect("mock");
    let verifier = form.get("code_verifier").cloned().unwrap_or_default();
    let digest = Sha256::digest(verifier.as_bytes());
    let challenge = b64(&digest);
    if form.get("code").map(String::as_str) != Some("good-code") || challenge != guard.challenge {
        return (StatusCode::BAD_REQUEST, "pkce").into_response();
    }
    guard.pkce_ok = true;
    let payload = json!({
        "iss": "https://mock.test",
        "aud": "client-google",
        "exp": now() + 300,
        "iat": now(),
        "nonce": guard.nonce,
        "sub": guard.subject,
        "email": "person@example.test",
        "email_verified": guard.email_verified,
    });
    drop(guard);
    Json(json!({ "id_token": sign_jwt(&key, &payload), "access_token": "drop-me" })).into_response()
}

async fn yinfo(
    State((inner, _key)): State<(Arc<Mutex<MockInner>>, RsaPrivateKey)>,
    headers: HeaderMap,
) -> Response {
    let auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if !auth.starts_with("OAuth ") {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let subject = inner.lock().expect("mock").subject.clone();
    Json(json!({ "id": subject })).into_response()
}

fn sign_jwt(key: &RsaPrivateKey, payload: &Value) -> String {
    let header = b64(br#"{"alg":"RS256","typ":"JWT","kid":"test"}"#);
    let body = b64(&serde_json::to_vec(payload).unwrap());
    let input = format!("{header}.{body}");
    let signer = SigningKey::<Sha256>::new(key.clone());
    let signature = signer.sign(input.as_bytes());
    format!("{input}.{}", b64(signature.to_bytes().as_ref()))
}

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn form_map(body: &str) -> std::collections::HashMap<String, String> {
    body.split('&')
        .filter_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            Some((key.to_owned(), decode(value)))
        })
        .collect()
}

fn decode(value: &str) -> String {
    let mut out = Vec::new();
    let bytes = value.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("00");
            out.push(u8::from_str_radix(hex, 16).unwrap_or(0));
            i += 3;
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

struct World {
    addr: std::net::SocketAddr,
    database_url: String,
    secret: Vec<u8>,
    mock: Mock,
    ops: Arc<Rec>,
    _shutdown: tokio::sync::oneshot::Sender<()>,
}

async fn boot_world(password_login: bool) -> World {
    boot_configured(password_login, 20).await
}

async fn boot_configured(password_login: bool, lockout_limit: i64) -> World {
    let mock = Mock::start().await;
    let base = mock.base();
    std::env::set_var("UA_OAUTH_GOOGLE_CLIENT_ID", "client-google");
    std::env::set_var("UA_OAUTH_GOOGLE_CLIENT_SECRET", "secret-google");
    std::env::set_var("UA_OAUTH_GOOGLE_AUTHORIZE_URL", format!("{base}/authorize"));
    std::env::set_var("UA_OAUTH_GOOGLE_TOKEN_URL", format!("{base}/token"));
    std::env::set_var("UA_OAUTH_GOOGLE_JWKS_URL", format!("{base}/jwks"));
    std::env::set_var("UA_OAUTH_GOOGLE_ISSUERS", "https://mock.test");
    std::env::set_var("UA_OAUTH_YANDEX_CLIENT_ID", "client-yandex");
    std::env::set_var("UA_OAUTH_YANDEX_CLIENT_SECRET", "secret-yandex");
    std::env::set_var(
        "UA_OAUTH_YANDEX_AUTHORIZE_URL",
        format!("{base}/yauthorize"),
    );
    std::env::set_var("UA_OAUTH_YANDEX_TOKEN_URL", format!("{base}/ytoken"));
    std::env::set_var("UA_OAUTH_YANDEX_USERINFO_URL", format!("{base}/yinfo"));
    let oauth = admin_bff::oauth_providers_from_env(ORIGIN).expect("oauth config");
    let database_url = ephemeral_database("admauth").await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(8)
        .connect(&database_url)
        .await
        .unwrap();
    migrate(&pool).await.unwrap();
    let key = [9_u8; 32];
    let material = bootstrap_owner(&pool, &key, "owner", PASSWORD)
        .await
        .unwrap();
    let secret = secret_from_uri(&material.otpauth_uri);
    let ops = Arc::new(Rec {
        ops: Mutex::new(Vec::new()),
    });
    let mut params = StaffParams {
        factor_key: key,
        rp_id: "localhost".into(),
        origin: ORIGIN.into(),
        lockout_limit,
        lockout_window_ms: 15 * 60 * 1000,
        session_ttl_secs: 30 * 60,
        step_up_ttl_secs: 300,
        pending_ttl_secs: 300,
        absolute_ttl_secs: 8 * 60 * 60,
        password_login,
        oauth,
        overlap: None,
        client_ip_header: Some("x-ua-test-ip".into()),
        trusted_proxy_ips: Vec::new(),
    };
    if !password_login {
        params.password_login = false;
    }
    let app = router_with_staff(pool, ops.clone(), params).await.unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .with_graceful_shutdown(async move {
            let _ = rx.await;
        })
        .await;
    });
    World {
        addr,
        database_url,
        secret,
        mock,
        ops,
        _shutdown: tx,
    }
}

fn secret_from_uri(uri: &str) -> Vec<u8> {
    let secret = uri
        .split("secret=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap();
    base32_decode(secret).unwrap()
}

fn code_for(secret: &[u8], unix_time: u64) -> String {
    format!("{:06}", totp_sha1(secret, unix_time, 30, 6))
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

async fn http(
    addr: std::net::SocketAddr,
    method: &str,
    path: &str,
    body: &str,
    headers: &[(&str, &str)],
) -> (u16, String, Vec<String>, String) {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nhost: {addr}\r\ncontent-length: {}\r\nconnection: close\r\n",
        body.len()
    );
    for (name, value) in headers {
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    if !headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("x-ua-test-ip"))
    {
        // The harness is the trusted proxy: it always names one client IP.
        head.push_str("x-ua-test-ip: 203.0.113.250\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(body.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    let text = String::from_utf8_lossy(&buf).to_string();
    let status = text.split_whitespace().nth(1).unwrap().parse().unwrap();
    let header = text.split("\r\n\r\n").next().unwrap_or("");
    let cookies = header
        .lines()
        .filter(|line| line.to_ascii_lowercase().starts_with("set-cookie:"))
        .map(|line| line.split_once(':').unwrap().1.trim().to_owned())
        .collect();
    let location = header
        .lines()
        .find(|line| line.to_ascii_lowercase().starts_with("location:"))
        .map(|line| line.split_once(':').unwrap().1.trim().to_owned())
        .unwrap_or_default();
    let raw = text.split("\r\n\r\n").nth(1).unwrap_or("").to_owned();
    (status, raw, cookies, location)
}

fn pair(set_cookie: &str) -> String {
    set_cookie.split(';').next().unwrap().to_owned()
}

fn named<'a>(cookies: &'a [String], name: &str) -> Option<&'a String> {
    cookies
        .iter()
        .find(|cookie| cookie.starts_with(&format!("{name}=")))
}

fn json_body(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap_or(json!({}))
}

fn query_param(url: &str, name: &str) -> String {
    let query = url.split('?').nth(1).unwrap_or("");
    for pair in query.split('&') {
        if let Some((key, value)) = pair.split_once('=') {
            if key == name {
                return decode(value);
            }
        }
    }
    panic!("missing {name} in {url}");
}

async fn link_owner(world: &World, provider: &str, subject: &str) {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO staff_identities (provider, subject, staff_id, site_user_id, email_hint) SELECT $1, $2, id, site_user_id, NULL FROM staff_accounts WHERE login = 'owner'",
    )
    .bind(provider)
    .bind(subject)
    .execute(&pool)
    .await
    .unwrap();
}

async fn google_callback(
    world: &World,
    subject: &str,
    invitation: Option<&str>,
    role_query: bool,
) -> (u16, Value, Vec<String>) {
    {
        let mut guard = world.mock.inner.lock().unwrap();
        guard.subject = subject.to_owned();
        guard.email_verified = false;
        guard.pkce_ok = false;
    }
    let path = match invitation {
        Some(token) => format!("/api/auth/google/start?invitation={token}"),
        None => "/api/auth/google/start".into(),
    };
    let (status, raw, cookies, location) = http(world.addr, "GET", &path, "", &[]).await;
    assert_eq!(status, 302, "{raw} {location}");
    let oauth = pair(named(&cookies, "__Host-ua_oauth").expect("oauth cookie"));
    {
        let mut guard = world.mock.inner.lock().unwrap();
        guard.challenge = query_param(&location, "code_challenge");
        guard.nonce = query_param(&location, "nonce");
    }
    assert!(location.contains("code_challenge_method=S256"));
    let state = query_param(&location, "state");
    let mut callback = format!("/api/auth/google/callback?code=good-code&state={state}");
    if role_query {
        callback.push_str("&role=admin");
    }
    let (status, raw, cookies, _) = http(
        world.addr,
        "GET",
        &callback,
        "",
        &[("cookie", &oauth), ("accept", "application/json")],
    )
    .await;
    assert!(world.mock.inner.lock().unwrap().pkce_ok || status != 200);
    (status, json_body(&raw), cookies)
}

async fn owner_session(world: &World) -> (String, String) {
    let (status, body, cookies) = login(world, "owner", PASSWORD).await;
    assert_eq!(status, 200, "{body}");
    let (pending, csrf) = pending_and_csrf(&body, &cookies);
    let (status, raw, session_cookies) =
        finish_totp(world, &pending, &csrf, &code_for(&world.secret, now())).await;
    assert_eq!(status, 204, "{raw}");
    let session = pair(named(&session_cookies, "__Host-ua_session").unwrap());
    let (status, raw, _, _) = http(
        world.addr,
        "GET",
        "/api/session",
        "",
        &[("cookie", &session)],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let csrf = json_body(&raw)["csrf_token"].as_str().unwrap().to_owned();
    (session, csrf)
}

async fn login(world: &World, name: &str, password: &str) -> (u16, Value, Vec<String>) {
    let (status, raw, cookies, _) = http(
        world.addr,
        "POST",
        "/api/auth/login",
        &json!({"login": name, "password": password, "role": "admin"}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("x-ua-test-ip", "203.0.113.10"),
        ],
    )
    .await;
    (status, json_body(&raw), cookies)
}

async fn finish_totp(
    world: &World,
    pending: &str,
    csrf: &str,
    code: &str,
) -> (u16, String, Vec<String>) {
    let (status, raw, cookies, _) = http(
        world.addr,
        "POST",
        "/api/auth/totp",
        &json!({"code": code}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", pending),
            ("x-csrf-token", csrf),
            ("x-ua-test-ip", "203.0.113.10"),
        ],
    )
    .await;
    (status, raw, cookies)
}

fn pending_and_csrf(body: &Value, cookies: &[String]) -> (String, String) {
    (
        pair(named(cookies, "__Host-ua_pending").expect("pending")),
        body["csrf_token"].as_str().unwrap().to_owned(),
    )
}

async fn post(world: &World, path: &str, body: &str, cookie: &str, csrf: &str) -> (u16, String) {
    let (status, raw, _, _) = http(
        world.addr,
        "POST",
        path,
        body,
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", cookie),
            ("x-csrf-token", csrf),
        ],
    )
    .await;
    (status, raw)
}

#[test]
fn sa_production_disables_password_and_uses_the_long_session() {
    let params = StaffParams::production(
        [7; 32],
        "admin.example.com".into(),
        "https://admin.example.com".into(),
        "x-forwarded-for".into(),
    );
    assert!(!params.password_login);
    assert_eq!(params.session_ttl_secs, 30 * 60);
    assert_eq!(params.absolute_ttl_secs, 8 * 60 * 60);
}

#[tokio::test]
async fn sa_01_no_session_without_a_second_factor() {
    let world = boot_world(true).await;
    link_owner(&world, "google", SUBJECT).await;
    let (status, body, cookies) = google_callback(&world, SUBJECT, None, false).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "second_factor");
    assert!(
        named(&cookies, "__Host-ua_session").is_none()
            || named(&cookies, "__Host-ua_session")
                .unwrap()
                .contains("Max-Age=0")
    );
    assert!(named(&cookies, "__Host-ua_pending").is_some());
    let (pending, csrf) = pending_and_csrf(&body, &cookies);
    let (status, raw, session_cookies) =
        finish_totp(&world, &pending, &csrf, &code_for(&world.secret, now())).await;
    assert_eq!(status, 204, "{raw}");
    assert!(named(&session_cookies, "__Host-ua_session")
        .unwrap()
        .contains("SameSite=Strict"));
    assert!(named(&session_cookies, "__Host-ua_session")
        .unwrap()
        .contains("Max-Age=1800"));
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn sa_02_unknown_provider_subject_is_forbidden() {
    let world = boot_world(true).await;
    let (status, body, cookies) = google_callback(&world, "stranger-sub", None, false).await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["code"], "forbidden");
    assert!(named(&cookies, "__Host-ua_session").is_none());
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn sa_03_invitation_is_single_use_for_72_hours() {
    let world = boot_world(true).await;
    let (session, csrf) = owner_session(&world).await;
    let (status, raw) = post(
        &world,
        "/api/auth/invitations",
        &json!({"role": "manager"}).to_string(),
        &session,
        &csrf,
    )
    .await;
    assert_eq!(status, 201, "{raw}");
    let invite = json_body(&raw);
    let expires = invite["expires_at"].as_i64().unwrap();
    assert!(expires - now() as i64 > 71 * 60 * 60);
    let token = invite["token"].as_str().unwrap();
    let (status, body, cookies) = google_callback(&world, "invite-sub", Some(token), true).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "enroll");
    assert!(named(&cookies, "__Host-ua_session")
        .map(|cookie| cookie.contains("Max-Age=0"))
        .unwrap_or(true));
    let (pending, pending_csrf) = pending_and_csrf(&body, &cookies);
    let (status, raw, _, _) = http(
        world.addr,
        "POST",
        "/api/auth/totp/enroll/start",
        "{}",
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &pending),
            ("x-csrf-token", &pending_csrf),
        ],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let secret = secret_from_uri(json_body(&raw)["otpauth_uri"].as_str().unwrap());
    let (status, raw, session_cookies, _) = http(
        world.addr,
        "POST",
        "/api/auth/totp/enroll/finish",
        &json!({"code": code_for(&secret, now())}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &pending),
            ("x-csrf-token", &pending_csrf),
        ],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    assert!(named(&session_cookies, "__Host-ua_session").is_none());
    let (status, raw) = post(
        &world,
        "/api/auth/invitations/accept",
        &json!({"token": token, "role": "admin"}).to_string(),
        &pending,
        &pending_csrf,
    )
    .await;
    assert_eq!(status, 204, "{raw}");
    let (status, raw) = post(
        &world,
        "/api/auth/invitations/accept",
        &json!({"token": token, "role": "admin"}).to_string(),
        &pending,
        &pending_csrf,
    )
    .await;
    assert_eq!(status, 410, "{raw}");
    assert_eq!(json_body(&raw)["code"], "gone");
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let role: String = sqlx::query_scalar("SELECT role FROM staff_accounts WHERE login <> 'owner'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(role, "manager", "the browser role field is ignored");
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn sa_04_manager_cannot_manage_staff_or_prices() {
    let world = boot_world(true).await;
    let (session, csrf) = owner_session(&world).await;
    let (status, raw) = post(
        &world,
        "/api/auth/staff",
        &json!({"login": "manager-1", "role": "manager", "password": PASSWORD}).to_string(),
        &session,
        &csrf,
    )
    .await;
    assert_eq!(status, 201, "{raw}");
    let upsert = world
        .ops
        .ops
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|op| op.capability == "staff.upsert")
        .cloned();
    let upsert = upsert.expect("staff.upsert");
    assert_eq!(upsert.method, "POST");
    assert_eq!(upsert.path_and_query, "/v1/staff");
    let body = json_body(&String::from_utf8(upsert.body).unwrap());
    assert_eq!(body["role"], "manager");
    assert_eq!(body["revoke"], false);
    assert!(body["user_id"].as_str().unwrap().len() > 10);
    let (status, body, cookies) = login(&world, "manager-1", PASSWORD).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "enroll");
    assert_ne!(body["status"], "admin");
    let (pending, pending_csrf) = pending_and_csrf(&body, &cookies);
    let (status, raw, _, _) = http(
        world.addr,
        "POST",
        "/api/auth/totp/enroll/start",
        "{}",
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &pending),
            ("x-csrf-token", &pending_csrf),
        ],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let secret = secret_from_uri(json_body(&raw)["otpauth_uri"].as_str().unwrap());
    let (status, raw, session_cookies, _) = http(
        world.addr,
        "POST",
        "/api/auth/totp/enroll/finish",
        &json!({"code": code_for(&secret, now())}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &pending),
            ("x-csrf-token", &pending_csrf),
        ],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let manager = pair(named(&session_cookies, "__Host-ua_session").unwrap());
    let (status, raw, _, _) = http(
        world.addr,
        "GET",
        "/api/session",
        "",
        &[("cookie", &manager)],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    assert_eq!(json_body(&raw)["role"], "manager");
    let manager_csrf = json_body(&raw)["csrf_token"].as_str().unwrap().to_owned();
    let (status, raw) = post(
        &world,
        "/api/auth/staff",
        &json!({"login": "other", "role": "admin", "password": PASSWORD}).to_string(),
        &manager,
        &manager_csrf,
    )
    .await;
    assert_eq!(status, 403, "{raw}");
    let (status, raw, _, _) = http(
        world.addr,
        "GET",
        "/api/products/p-kettle",
        "",
        &[("cookie", &manager)],
    )
    .await;
    assert_eq!(status, 404, "{raw}");
    let (status, raw) = patch_product(
        &world,
        &manager,
        &manager_csrf,
        json!({"price_minor": 1, "role": "admin"}),
    )
    .await;
    assert_eq!(status, 404, "{raw}");
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let role: String =
        sqlx::query_scalar("SELECT role FROM staff_accounts WHERE login = 'manager-1'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(role, "manager");
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

async fn patch_product(world: &World, cookie: &str, csrf: &str, body: Value) -> (u16, String) {
    let (status, raw, _, _) = http(
        world.addr,
        "PATCH",
        "/api/products/p-kettle",
        &body.to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", cookie),
            ("x-csrf-token", csrf),
        ],
    )
    .await;
    (status, raw)
}

async fn enrolled_session(
    world: &World,
    login_name: &str,
    role: &str,
    owner: &(String, String),
) -> (String, String) {
    let (status, raw) = post(
        world,
        "/api/auth/staff",
        &json!({"login": login_name, "role": role, "password": PASSWORD}).to_string(),
        &owner.0,
        &owner.1,
    )
    .await;
    assert_eq!(status, 201, "{raw}");
    let (status, body, cookies) = login(world, login_name, PASSWORD).await;
    assert_eq!(status, 200, "{body}");
    let (pending, pending_csrf) = pending_and_csrf(&body, &cookies);
    let headers = |cookie: &str, csrf: &str| -> Vec<(String, String)> {
        vec![
            ("content-type".into(), "application/json".into()),
            ("origin".into(), ORIGIN.into()),
            ("cookie".into(), cookie.into()),
            ("x-csrf-token".into(), csrf.into()),
        ]
    };
    let h = headers(&pending, &pending_csrf);
    let pairs: Vec<(&str, &str)> = h.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let (status, raw, _, _) = http(
        world.addr,
        "POST",
        "/api/auth/totp/enroll/start",
        "{}",
        &pairs,
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let secret = secret_from_uri(json_body(&raw)["otpauth_uri"].as_str().unwrap());
    let (status, raw, session_cookies, _) = http(
        world.addr,
        "POST",
        "/api/auth/totp/enroll/finish",
        &json!({"code": code_for(&secret, now())}).to_string(),
        &pairs,
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let session = pair(named(&session_cookies, "__Host-ua_session").unwrap());
    let (status, raw, _, _) = http(
        world.addr,
        "GET",
        "/api/session",
        "",
        &[("cookie", &session)],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let csrf = json_body(&raw)["csrf_token"].as_str().unwrap().to_owned();
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    sqlx::query("UPDATE sessions SET step_up_until = $1 WHERE staff_id = (SELECT id FROM staff_accounts WHERE login = $2)")
        .bind(now() as i64 + 600)
        .bind(login_name)
        .execute(&pool)
        .await
        .unwrap();
    (session, csrf)
}

/// SEC-02: an admin holds `staff.manage` but must not be able to reach the owner role.
#[tokio::test]
async fn ua_sa_admin_cannot_create_or_demote_owner() {
    let world = boot_world(true).await;
    let owner = owner_session(&world).await;
    let admin = enrolled_session(&world, "admin-1", "admin", &owner).await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let owner_id: String =
        sqlx::query_scalar("SELECT id FROM staff_accounts WHERE login = 'owner'")
            .fetch_one(&pool)
            .await
            .unwrap();
    let admin_id: String =
        sqlx::query_scalar("SELECT id FROM staff_accounts WHERE login = 'admin-1'")
            .fetch_one(&pool)
            .await
            .unwrap();
    // 1. admin creates an owner
    let (status, raw) = post(
        &world,
        "/api/auth/staff",
        &json!({"login": "rogue-owner", "role": "owner", "password": PASSWORD}).to_string(),
        &admin.0,
        &admin.1,
    )
    .await;
    assert_eq!(status, 403, "{raw}");
    assert_eq!(json_body(&raw)["code"], "owner_only");
    // 2. admin promotes itself
    let (status, raw) = post(
        &world,
        &format!("/api/auth/staff/{admin_id}/role"),
        &json!({"role": "owner"}).to_string(),
        &admin.0,
        &admin.1,
    )
    .await;
    assert_eq!(status, 403, "{raw}");
    // 3. admin demotes the owner
    let (status, raw) = post(
        &world,
        &format!("/api/auth/staff/{owner_id}/role"),
        &json!({"role": "viewer"}).to_string(),
        &admin.0,
        &admin.1,
    )
    .await;
    assert_eq!(status, 403, "{raw}");
    // 4. admin removes the owner
    let (status, raw) = post(
        &world,
        &format!("/api/auth/staff/{owner_id}/remove"),
        "{}",
        &admin.0,
        &admin.1,
    )
    .await;
    assert_eq!(status, 403, "{raw}");
    let roles: Vec<(String, String)> =
        sqlx::query_as("SELECT login, role FROM staff_accounts ORDER BY login")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        roles,
        vec![
            ("admin-1".to_owned(), "admin".to_owned()),
            ("owner".to_owned(), "owner".to_owned())
        ]
    );
    // the owner can still make a second owner, then the last-owner rule protects the remaining one
    let (status, raw) = post(
        &world,
        "/api/auth/staff",
        &json!({"login": "owner-2", "role": "owner", "password": PASSWORD}).to_string(),
        &owner.0,
        &owner.1,
    )
    .await;
    assert_eq!(status, 201, "{raw}");
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

/// SEC-02: with an admin present the sole owner still cannot be demoted by anyone, itself included.
#[tokio::test]
async fn ua_sa_last_owner_cannot_be_demoted_even_with_other_admins() {
    let world = boot_world(true).await;
    let owner = owner_session(&world).await;
    let _admin = enrolled_session(&world, "admin-2", "admin", &owner).await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    sqlx::query("UPDATE sessions SET step_up_until = $1 WHERE staff_id = (SELECT id FROM staff_accounts WHERE login = 'owner')")
        .bind(now() as i64 + 600)
        .execute(&pool)
        .await
        .unwrap();
    let owner_id: String =
        sqlx::query_scalar("SELECT id FROM staff_accounts WHERE login = 'owner'")
            .fetch_one(&pool)
            .await
            .unwrap();
    let (status, raw) = post(
        &world,
        &format!("/api/auth/staff/{owner_id}/role"),
        &json!({"role": "admin"}).to_string(),
        &owner.0,
        &owner.1,
    )
    .await;
    assert_eq!(status, 409, "{raw}");
    assert_eq!(json_body(&raw)["code"], "last_owner");
    let role: String = sqlx::query_scalar("SELECT role FROM staff_accounts WHERE login = 'owner'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(role, "owner");
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn sa_05_last_administrator_survives_parallel_removal() {
    let world = boot_world(true).await;
    let (session, csrf) = owner_session(&world).await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let id: String = sqlx::query_scalar("SELECT id FROM staff_accounts WHERE login = 'owner'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let addr = world.addr;
    let path = format!("/api/auth/staff/{id}/role");
    let body = json!({"role": "manager"}).to_string();
    let left_cookie = session.clone();
    let left_csrf = csrf.clone();
    let right_cookie = session.clone();
    let right_csrf = csrf.clone();
    let left = tokio::spawn(async move {
        http(
            addr,
            "POST",
            &path,
            &body,
            &[
                ("content-type", "application/json"),
                ("origin", ORIGIN),
                ("cookie", &left_cookie),
                ("x-csrf-token", &left_csrf),
            ],
        )
        .await
    });
    let path = format!("/api/auth/staff/{id}/role");
    let body = json!({"role": "editor"}).to_string();
    let right = tokio::spawn(async move {
        http(
            addr,
            "POST",
            &path,
            &body,
            &[
                ("content-type", "application/json"),
                ("origin", ORIGIN),
                ("cookie", &right_cookie),
                ("x-csrf-token", &right_csrf),
            ],
        )
        .await
    });
    let (left, right) = tokio::join!(left, right);
    let left = left.unwrap();
    let right = right.unwrap();
    assert_eq!(left.0, 409, "{}", left.1);
    assert_eq!(right.0, 409, "{}", right.1);
    assert_eq!(json_body(&left.1)["code"], "last_admin");
    let role: String = sqlx::query_scalar("SELECT role FROM staff_accounts WHERE login = 'owner'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(role, "owner");
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn sa_06_role_change_revokes_sessions() {
    let world = boot_world(true).await;
    let (session, csrf) = owner_session(&world).await;
    let (status, raw) = post(
        &world,
        "/api/auth/staff",
        &json!({"login": "editor-2", "role": "editor", "password": PASSWORD}).to_string(),
        &session,
        &csrf,
    )
    .await;
    assert_eq!(status, 201, "{raw}");
    let editor_id = json_body(&raw)["id"].as_str().unwrap().to_owned();
    let (status, body, cookies) = login(&world, "editor-2", PASSWORD).await;
    assert_eq!(status, 200, "{body}");
    let (pending, pending_csrf) = pending_and_csrf(&body, &cookies);
    let (status, raw, _, _) = http(
        world.addr,
        "POST",
        "/api/auth/totp/enroll/start",
        "{}",
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &pending),
            ("x-csrf-token", &pending_csrf),
        ],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let secret = secret_from_uri(json_body(&raw)["otpauth_uri"].as_str().unwrap());
    let (status, raw, session_cookies, _) = http(
        world.addr,
        "POST",
        "/api/auth/totp/enroll/finish",
        &json!({"code": code_for(&secret, now())}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &pending),
            ("x-csrf-token", &pending_csrf),
        ],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let editor = pair(named(&session_cookies, "__Host-ua_session").unwrap());
    let (status, raw) = post(
        &world,
        &format!("/api/auth/staff/{editor_id}/role"),
        &json!({"role": "viewer"}).to_string(),
        &session,
        &csrf,
    )
    .await;
    assert_eq!(status, 204, "{raw}");
    let (status, _, _, _) = http(
        world.addr,
        "GET",
        "/api/session",
        "",
        &[("cookie", &editor)],
    )
    .await;
    assert_eq!(status, 401);
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn sa_07_browser_role_does_not_change_the_account() {
    let world = boot_world(true).await;
    link_owner(&world, "google", SUBJECT).await;
    let (status, body, _) = google_callback(&world, SUBJECT, None, true).await;
    assert_eq!(status, 200, "{body}");
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let role: String = sqlx::query_scalar("SELECT role FROM staff_accounts WHERE login = 'owner'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(role, "owner");
    let email: Option<String> =
        sqlx::query_scalar("SELECT email_hint FROM staff_identities WHERE subject = $1")
            .bind(SUBJECT)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(email.is_none(), "unverified email is not stored");
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn sa_oauth_rejects_replay_bad_nonce_and_mixup() {
    let world = boot_world(true).await;
    link_owner(&world, "google", SUBJECT).await;
    let (status, _, cookies, location) =
        http(world.addr, "GET", "/api/auth/google/start", "", &[]).await;
    assert_eq!(status, 302, "{location}");
    let oauth = pair(named(&cookies, "__Host-ua_oauth").unwrap());
    {
        let mut guard = world.mock.inner.lock().unwrap();
        guard.challenge = query_param(&location, "code_challenge");
        guard.nonce = "wrong-nonce".into();
        guard.subject = SUBJECT.into();
    }
    let state = query_param(&location, "state");
    let (status, raw, _, _) = http(
        world.addr,
        "GET",
        &format!("/api/auth/google/callback?code=good-code&state={state}"),
        "",
        &[("cookie", &oauth), ("accept", "application/json")],
    )
    .await;
    assert_eq!(status, 400, "bad nonce {raw}");
    let (status, _, cookies, location) =
        http(world.addr, "GET", "/api/auth/google/start", "", &[]).await;
    assert_eq!(status, 302);
    let oauth = pair(named(&cookies, "__Host-ua_oauth").unwrap());
    {
        let mut guard = world.mock.inner.lock().unwrap();
        guard.challenge = query_param(&location, "code_challenge");
        guard.nonce = query_param(&location, "nonce");
    }
    let state = query_param(&location, "state");
    let path = format!("/api/auth/google/callback?code=good-code&state={state}");
    let (status, _, _, _) = http(
        world.addr,
        "GET",
        &path,
        "",
        &[("cookie", &oauth), ("accept", "application/json")],
    )
    .await;
    assert_eq!(status, 200);
    let (status, raw, _, _) = http(
        world.addr,
        "GET",
        &path,
        "",
        &[("cookie", &oauth), ("accept", "application/json")],
    )
    .await;
    assert_eq!(status, 400, "replay {raw}");
    let (status, _, cookies, location) =
        http(world.addr, "GET", "/api/auth/google/start", "", &[]).await;
    assert_eq!(status, 302);
    let oauth = pair(named(&cookies, "__Host-ua_oauth").unwrap());
    let state = query_param(&location, "state");
    let (status, raw, _, _) = http(
        world.addr,
        "GET",
        &format!("/api/auth/yandex/callback?code=good-code&state={state}"),
        "",
        &[("cookie", &oauth), ("accept", "application/json")],
    )
    .await;
    assert_eq!(status, 400, "mix-up {raw}");
    let _ = status;
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn sa_password_route_is_absent_when_disabled_and_absolute_session_ends() {
    let world = boot_world(false).await;
    let (status, body, _) = login(&world, "owner", PASSWORD).await;
    assert_eq!(status, 404, "{body}");
    let enabled = boot_world(true).await;
    let (session, _) = owner_session(&enabled).await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&enabled.database_url)
        .await
        .unwrap();
    let before: i64 = sqlx::query_scalar("SELECT expires_at FROM sessions")
        .fetch_one(&pool)
        .await
        .unwrap();
    let (status, _, _, _) = http(
        enabled.addr,
        "GET",
        "/api/session",
        "",
        &[("cookie", &session)],
    )
    .await;
    assert_eq!(status, 200);
    let after: i64 = sqlx::query_scalar("SELECT expires_at FROM sessions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(after >= before);
    sqlx::query("UPDATE sessions SET absolute_expires_at = 1")
        .execute(&pool)
        .await
        .unwrap();
    let (status, _, _, _) = http(
        enabled.addr,
        "GET",
        "/api/session",
        "",
        &[("cookie", &session)],
    )
    .await;
    assert_eq!(status, 401);
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
    drop_database(&enabled.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn sa_activate_mirrors_admin_role() {
    let world = boot_world(true).await;
    let (session, csrf) = owner_session(&world).await;
    let (status, raw) = post(
        &world,
        "/api/auth/invitations",
        &json!({"role": "admin"}).to_string(),
        &session,
        &csrf,
    )
    .await;
    assert_eq!(status, 201, "{raw}");
    let invite = json_body(&raw);
    let token = invite["token"].as_str().unwrap().to_owned();
    let id = invite["id"].as_str().unwrap().to_owned();
    let (status, body, cookies) =
        google_callback(&world, "admin-invite", Some(&token), false).await;
    assert_eq!(status, 200, "{body}");
    let (pending, pending_csrf) = pending_and_csrf(&body, &cookies);
    let (status, raw, _, _) = http(
        world.addr,
        "POST",
        "/api/auth/totp/enroll/start",
        "{}",
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &pending),
            ("x-csrf-token", &pending_csrf),
        ],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let secret = secret_from_uri(json_body(&raw)["otpauth_uri"].as_str().unwrap());
    let (status, raw, _, _) = http(
        world.addr,
        "POST",
        "/api/auth/totp/enroll/finish",
        &json!({"code": code_for(&secret, now())}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &pending),
            ("x-csrf-token", &pending_csrf),
        ],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let (status, raw) = post(
        &world,
        "/api/auth/invitations/accept",
        &json!({"token": token}).to_string(),
        &pending,
        &pending_csrf,
    )
    .await;
    assert_eq!(status, 204, "{raw}");
    world.ops.ops.lock().unwrap().clear();
    let (status, raw) = post(
        &world,
        &format!("/api/auth/invitations/{id}/activate"),
        "{}",
        &session,
        &csrf,
    )
    .await;
    assert_eq!(status, 204, "{raw}");
    let upsert = world
        .ops
        .ops
        .lock()
        .unwrap()
        .iter()
        .find(|op| op.capability == "staff.upsert")
        .cloned()
        .unwrap();
    let body = json_body(&String::from_utf8(upsert.body).unwrap());
    assert_eq!(body["role"], "admin");
    assert_eq!(body["provider"], "google");
    assert_eq!(body["subject"], "admin-invite");
    assert!(body.get("step_up_at").and_then(Value::as_i64).is_some());
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn owner_link_binds_once_then_requires_totp() {
    let world = boot_world(false).await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let link = issue_owner_link(&pool, &[9_u8; 32], "google")
        .await
        .unwrap();
    let (status, body, cookies) =
        owner_link_callback(&world, &link.token, "owner-google-sub").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "second_factor");
    assert!(named(&cookies, "__Host-ua_session")
        .map(|cookie| cookie.contains("Max-Age=0"))
        .unwrap_or(true));
    let (pending, _) = pending_and_csrf(&body, &cookies);
    let (status, raw, _, _) = http(
        world.addr,
        "GET",
        "/api/session",
        "",
        &[("cookie", &pending)],
    )
    .await;
    assert_eq!(status, 401, "{raw}");
    let (status, _, _, _) = http(
        world.addr,
        "GET",
        &format!("/api/auth/google/start?owner_link={}", link.token),
        "",
        &[],
    )
    .await;
    assert_eq!(status, 410);
    let (status, _, _, _) = http(
        world.addr,
        "GET",
        "/api/auth/google/start?owner_link=not-a-real-token",
        "",
        &[],
    )
    .await;
    assert_eq!(status, 403);
    let again = issue_owner_link(&pool, &[9_u8; 32], "google")
        .await
        .unwrap();
    sqlx::query(
        "UPDATE owner_links SET expires_at = 1 WHERE consumed_at IS NULL AND provider = 'google'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let (status, _, _, _) = http(
        world.addr,
        "GET",
        &format!("/api/auth/google/start?owner_link={}", again.token),
        "",
        &[],
    )
    .await;
    assert_eq!(status, 410);
    let foreign = issue_owner_link(&pool, &[9_u8; 32], "yandex")
        .await
        .unwrap();
    let (status, _, _, _) = http(
        world.addr,
        "GET",
        &format!("/api/auth/google/start?owner_link={}", foreign.token),
        "",
        &[],
    )
    .await;
    assert_eq!(status, 403);
    let third = issue_owner_link(&pool, &[9_u8; 32], "google")
        .await
        .unwrap();
    let (status, body, _) = owner_link_callback(&world, &third.token, "another-sub").await;
    assert_eq!(status, 403, "{body}");
    let audit: String = sqlx::query_scalar(
        "SELECT coalesce(string_agg(actor || ' ' || capability || ' ' || resource || ' ' || result, ','), '') FROM audit_events WHERE capability = 'auth.owner_link'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(audit.contains("auth.owner_link owner bound"), "{audit}");
    assert!(!audit.contains(&link.token), "{audit}");
    assert!(!audit.contains("owner-google-sub"), "{audit}");
    let stored: String = sqlx::query_scalar(
        "SELECT coalesce(string_agg(coalesce(owner_link_id, '') || pkce_verifier, ''), '') FROM oauth_flows",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(!stored.contains(&link.token));
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn oauth_pending_totp_failures_lock_that_client() {
    let world = boot_configured(false, 5).await;
    link_owner(&world, "google", "pending-sub").await;
    let (status, body, cookies) = google_callback(&world, "pending-sub", None, false).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "second_factor");
    let (pending, csrf) = pending_and_csrf(&body, &cookies);
    for _ in 0..5 {
        let (status, raw, _) = finish_totp(&world, &pending, &csrf, "111111").await;
        assert_eq!(status, 401, "{raw}");
    }
    let (status, raw, session_cookies) =
        finish_totp(&world, &pending, &csrf, &code_for(&world.secret, now())).await;
    assert_eq!(status, 401, "{raw}");
    assert!(named(&session_cookies, "__Host-ua_session")
        .map(|cookie| cookie.contains("Max-Age=0"))
        .unwrap_or(true));
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn owner_link_totp_failures_lock_that_client() {
    let world = boot_configured(false, 5).await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let link = issue_owner_link(&pool, &[9_u8; 32], "google")
        .await
        .unwrap();
    let (status, body, cookies) = owner_link_callback(&world, &link.token, "locked-sub").await;
    assert_eq!(status, 200, "{body}");
    let (pending, csrf) = pending_and_csrf(&body, &cookies);
    for _ in 0..5 {
        let (status, raw, _) = finish_totp(&world, &pending, &csrf, "111111").await;
        assert_eq!(status, 401, "{raw}");
    }
    let (status, raw, session_cookies) =
        finish_totp(&world, &pending, &csrf, &code_for(&world.secret, now())).await;
    assert_eq!(status, 401, "{raw}");
    assert!(named(&session_cookies, "__Host-ua_session")
        .map(|cookie| cookie.contains("Max-Age=0"))
        .unwrap_or(true));
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

async fn owner_link_callback(
    world: &World,
    token: &str,
    subject: &str,
) -> (u16, Value, Vec<String>) {
    {
        let mut guard = world.mock.inner.lock().unwrap();
        guard.subject = subject.to_owned();
        guard.email_verified = false;
        guard.pkce_ok = false;
    }
    let path = format!("/api/auth/google/start?owner_link={token}");
    let (status, raw, cookies, location) = http(world.addr, "GET", &path, "", &[]).await;
    assert_eq!(status, 302, "{raw} {location}");
    let oauth = pair(named(&cookies, "__Host-ua_oauth").expect("oauth cookie"));
    {
        let mut guard = world.mock.inner.lock().unwrap();
        guard.challenge = query_param(&location, "code_challenge");
        guard.nonce = query_param(&location, "nonce");
    }
    let state = query_param(&location, "state");
    let callback = format!("/api/auth/google/callback?code=good-code&state={state}");
    let (status, raw, cookies, _) = http(
        world.addr,
        "GET",
        &callback,
        "",
        &[("cookie", &oauth), ("accept", "application/json")],
    )
    .await;
    (status, json_body(&raw), cookies)
}
