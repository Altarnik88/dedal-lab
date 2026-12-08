#[path = "staff_auth/soft.rs"]
mod soft;

use adapter_client::{AdapterCall, AdapterResponse, BoxFut, ClientError, Operation};
use admin_bff::{bootstrap_owner, migrate, router_with_staff, BootstrapMaterial, StaffParams};
use admin_core::{base32_decode, totp_sha1};
use serde_json::{json, Value};
use site_rust::{drop_database, ephemeral_database};
use soft::SoftPasskey;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const PASSWORD: &str = "local-fixture-pass-1";
const ORIGIN: &str = "https://localhost";

struct Dead;

impl AdapterCall for Dead {
    fn execute<'a>(
        &'a self,
        _operation: Operation,
    ) -> BoxFut<'a, Result<AdapterResponse, ClientError>> {
        Box::pin(async { Err(ClientError::Transport) })
    }
}

struct World {
    addr: std::net::SocketAddr,
    database_url: String,
    material: BootstrapMaterial,
    secret: Vec<u8>,
    _shutdown: tokio::sync::oneshot::Sender<()>,
}

async fn world(lockout_limit: i64, overlap: Option<Arc<tokio::sync::Barrier>>) -> World {
    world_with(lockout_limit, overlap, Vec::new()).await
}

async fn world_with(
    lockout_limit: i64,
    overlap: Option<Arc<tokio::sync::Barrier>>,
    trusted_proxy_ips: Vec<std::net::IpAddr>,
) -> World {
    let database_url = ephemeral_database("staff").await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(4)
        .connect(&database_url)
        .await
        .unwrap();
    migrate(&pool).await.unwrap();
    let key = [9_u8; 32];
    let material = bootstrap_owner(&pool, &key, "owner", PASSWORD)
        .await
        .unwrap();
    let secret = secret_from_uri(&material.otpauth_uri);
    let app = router_with_staff(
        pool,
        Arc::new(Dead),
        StaffParams {
            factor_key: key,
            rp_id: "localhost".into(),
            origin: ORIGIN.into(),
            lockout_limit,
            lockout_window_ms: 15 * 60 * 1000,
            session_ttl_secs: 900,
            step_up_ttl_secs: 300,
            pending_ttl_secs: 300,
            absolute_ttl_secs: 8 * 60 * 60,
            password_login: true,
            oauth: Vec::new(),
            overlap,
            client_ip_header: Some("x-ua-test-ip".into()),
            trusted_proxy_ips,
        },
    )
    .await
    .unwrap();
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
        material,
        secret,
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
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

async fn http(
    addr: std::net::SocketAddr,
    method: &str,
    path: &str,
    body: &str,
    headers: &[(&str, &str)],
) -> (u16, String, Vec<String>) {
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
    let raw = text.split("\r\n\r\n").nth(1).unwrap_or("").to_owned();
    (status, raw, cookies)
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

async fn login(
    world: &World,
    login_name: &str,
    password: &str,
    ip: &str,
) -> (u16, Value, Vec<String>) {
    let (status, raw, cookies) = http(
        world.addr,
        "POST",
        "/api/auth/login",
        &json!({"login": login_name, "password": password}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("x-ua-test-ip", ip),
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
    ip: &str,
) -> (u16, String, Vec<String>) {
    http(
        world.addr,
        "POST",
        "/api/auth/totp",
        &json!({"code": code}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", pending),
            ("x-csrf-token", csrf),
            ("x-ua-test-ip", ip),
        ],
    )
    .await
}

fn pending_and_csrf(body: &Value, cookies: &[String]) -> (String, String) {
    let cookie = pair(named(cookies, "__Host-ua_pending").expect("pending cookie"));
    let csrf = body["csrf_token"].as_str().unwrap().to_owned();
    (cookie, csrf)
}

async fn post_auth(
    world: &World,
    path: &str,
    body: &str,
    cookie: &str,
    csrf: &str,
    ip: &str,
) -> (u16, String, Vec<String>) {
    http(
        world.addr,
        "POST",
        path,
        body,
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", cookie),
            ("x-csrf-token", csrf),
            ("x-ua-test-ip", ip),
        ],
    )
    .await
}

async fn unused_step(world: &World) -> u64 {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let used: Vec<i64> = sqlx::query_scalar("SELECT step FROM totp_used_steps")
        .fetch_all(&pool)
        .await
        .unwrap();
    let current = now() / 30;
    for delta in [0_i64, -1, 1] {
        let step = current as i64 + delta;
        if step >= 0 && !used.contains(&step) {
            return step as u64;
        }
    }
    panic!("no unused totp step in the window, used {used:?}");
}

async fn session_csrf(world: &World, session: &str) -> String {
    let (status, raw, _) = http(
        world.addr,
        "GET",
        "/api/session",
        "",
        &[("cookie", session)],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    json_body(&raw)["csrf_token"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn ua_sa_uniform_errors_lockout_and_window() {
    let world = world(5, None).await;
    let ip = "203.0.113.10";
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let staff_id: String =
        sqlx::query_scalar("SELECT id FROM staff_accounts WHERE login = 'owner'")
            .fetch_one(&pool)
            .await
            .unwrap();
    let old = (now() as i64) * 1000 - 20 * 60 * 1000;
    for _ in 0..5 {
        sqlx::query(
            "INSERT INTO auth_failures (subject_kind, subject, at_unix_ms) VALUES ('pair', $1, $2)",
        )
        .bind(format!("account:{staff_id}|ip:{ip}"))
        .bind(old)
        .execute(&pool)
        .await
        .unwrap();
    }
    let (status, body, _) = login(&world, "owner", PASSWORD, ip).await;
    assert_eq!(status, 200, "old failures are outside the window {body}");
    assert_eq!(body["status"], "second_factor");

    let (unknown_status, unknown_body, _) = login(&world, "missing", PASSWORD, ip).await;
    let (bad_status, bad_body, _) = login(&world, "owner", "wrong-password-1", ip).await;
    assert_eq!(unknown_status, 401);
    assert_eq!(bad_status, 401);
    assert_eq!(unknown_body, bad_body);
    assert_eq!(bad_body["code"], "invalid_credentials");
    assert_eq!(bad_body["detail"], "invalid credentials");
    for _ in 0..4 {
        let (status, body, _) = login(&world, "owner", "wrong-password-1", ip).await;
        assert_eq!(status, 401);
        assert_eq!(body, bad_body);
    }
    let (locked_status, locked_body, _) = login(&world, "owner", PASSWORD, ip).await;
    assert_eq!(locked_status, 401);
    assert_eq!(
        locked_body, bad_body,
        "lockout uses the same problem document"
    );
    let audit: String = sqlx::query_scalar(
        "SELECT coalesce(string_agg(actor || ' ' || capability || ' ' || resource || ' ' || result, ','), '') FROM audit_events",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        audit.contains("auth.login locked failure") || audit.contains("locked failure"),
        "{audit}"
    );
    assert!(!audit.contains(PASSWORD));
    assert!(!audit.contains("otpauth"));
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn ua_sa_locked_client_rejects_totp_recovery_and_passkey() {
    let world = world(5, None).await;
    let home = "203.0.113.80";
    let attacker = "203.0.113.81";
    let session = full_totp_login(&world, home).await;
    let csrf = session_csrf(&world, &session).await;
    let (status, raw, _) = post_auth(
        &world,
        "/api/auth/passkey/register/options",
        "{}",
        &session,
        &csrf,
        home,
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let passkey = SoftPasskey::new();
    let (status, raw, _) = post_auth(
        &world,
        "/api/auth/passkey/register",
        &json!({"label": "Ноутбук", "credential": passkey.register(&json_body(&raw), ORIGIN, true)})
            .to_string(),
        &session,
        &csrf,
        home,
    )
    .await;
    assert_eq!(status, 200, "{raw}");

    let (status, body, cookies) = login(&world, "owner", PASSWORD, attacker).await;
    assert_eq!(status, 200, "{body}");
    let (pending, pending_csrf) = pending_and_csrf(&body, &cookies);
    for _ in 0..5 {
        let (status, raw, _) =
            finish_totp(&world, &pending, &pending_csrf, "111111", attacker).await;
        assert_eq!(status, 401, "{raw}");
        assert_eq!(json_body(&raw)["code"], "invalid_credentials");
    }
    let (status, raw, _) = post_auth(
        &world,
        "/api/auth/passkey/options",
        "{}",
        &pending,
        &pending_csrf,
        attacker,
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let assertion = passkey.authenticate(&json_body(&raw), ORIGIN, 1, true);
    let (status, raw, session_cookies) = post_auth(
        &world,
        "/api/auth/passkey",
        &assertion.to_string(),
        &pending,
        &pending_csrf,
        attacker,
    )
    .await;
    assert_eq!(status, 401, "passkey while locked {raw}");
    assert_eq!(json_body(&raw)["code"], "invalid_credentials");
    assert!(named(&session_cookies, "__Host-ua_session").is_none());

    let fresh = unused_step(&world).await;
    let (status, raw, session_cookies) = finish_totp(
        &world,
        &pending,
        &pending_csrf,
        &code_for(&world.secret, fresh * 30),
        attacker,
    )
    .await;
    assert_eq!(status, 401, "correct totp while locked {raw}");
    assert_eq!(json_body(&raw)["code"], "invalid_credentials");
    assert!(named(&session_cookies, "__Host-ua_session").is_none());

    let recovery = world.material.recovery_codes[0].clone();
    let (status, raw, session_cookies) = post_auth(
        &world,
        "/api/auth/recovery",
        &json!({"code": recovery}).to_string(),
        &pending,
        &pending_csrf,
        attacker,
    )
    .await;
    assert_eq!(status, 401, "recovery while locked {raw}");
    assert_eq!(json_body(&raw)["code"], "invalid_credentials");
    assert!(named(&session_cookies, "__Host-ua_session").is_none());
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let used: i64 =
        sqlx::query_scalar("SELECT count(*) FROM recovery_codes WHERE used_at IS NOT NULL")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        used, 0,
        "a locked recovery attempt must not consume the code"
    );
    let (status, raw, session_cookies) = finish_totp(
        &world,
        &pending,
        &pending_csrf,
        &code_for(&world.secret, fresh * 30),
        home,
    )
    .await;
    assert_eq!(
        status, 204,
        "the same account from another client IP is not locked {raw}"
    );
    assert!(named(&session_cookies, "__Host-ua_session").is_some());
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn ua_sa_password_success_does_not_reset_factor_failures() {
    let world = world(5, None).await;
    let ip = "203.0.113.77";
    let (status, body, cookies) = login(&world, "owner", PASSWORD, ip).await;
    assert_eq!(status, 200, "{body}");
    let (pending, csrf) = pending_and_csrf(&body, &cookies);
    for _ in 0..4 {
        let (status, raw, _) = finish_totp(&world, &pending, &csrf, "111111", ip).await;
        assert_eq!(status, 401, "{raw}");
        assert_eq!(json_body(&raw)["code"], "invalid_credentials");
    }
    let (status, body, cookies) = login(&world, "owner", PASSWORD, ip).await;
    assert_eq!(
        status, 200,
        "a correct password must not clear factor failures {body}"
    );
    let (pending, csrf) = pending_and_csrf(&body, &cookies);
    let (status, raw, _) = finish_totp(&world, &pending, &csrf, "111111", ip).await;
    assert_eq!(status, 401, "{raw}");
    let fresh = unused_step(&world).await;
    let (status, raw, session_cookies) = finish_totp(
        &world,
        &pending,
        &csrf,
        &code_for(&world.secret, fresh * 30),
        ip,
    )
    .await;
    assert_eq!(
        status, 401,
        "the next correct code stays locked after the password {raw}"
    );
    assert_eq!(json_body(&raw)["code"], "invalid_credentials");
    assert!(named(&session_cookies, "__Host-ua_session").is_none());
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn ua_sa_step_up_failures_lock_that_client_and_block_step_up() {
    let world = world(5, None).await;
    let home = "203.0.113.70";
    let attacker = "203.0.113.71";
    let session = full_totp_login(&world, home).await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    sqlx::query("UPDATE sessions SET step_up_until = 0")
        .execute(&pool)
        .await
        .unwrap();
    let csrf = session_csrf(&world, &session).await;
    for _ in 0..5 {
        let (status, raw, _) = post_auth(
            &world,
            "/api/auth/step-up/totp",
            &json!({"code": "111111"}).to_string(),
            &session,
            &csrf,
            attacker,
        )
        .await;
        assert_eq!(status, 401, "{raw}");
        assert_eq!(json_body(&raw)["code"], "invalid_credentials");
    }
    let fresh = unused_step(&world).await;
    let (status, raw, _) = post_auth(
        &world,
        "/api/auth/step-up/totp",
        &json!({"code": code_for(&world.secret, fresh * 30)}).to_string(),
        &session,
        &csrf,
        attacker,
    )
    .await;
    assert_eq!(status, 401, "correct step-up while locked {raw}");
    assert_eq!(json_body(&raw)["code"], "invalid_credentials");
    let (status, raw, _) = http(
        world.addr,
        "GET",
        "/api/auth/factors",
        "",
        &[("cookie", &session)],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    assert_eq!(json_body(&raw)["step_up"], false);
    let (status, raw, _) = post_auth(
        &world,
        "/api/auth/totp/enroll/start",
        "{}",
        &session,
        &csrf,
        attacker,
    )
    .await;
    assert_eq!(status, 403, "{raw}");
    assert_eq!(json_body(&raw)["code"], "step_up_required");
    let (status, raw, _) = post_auth(
        &world,
        "/api/auth/step-up/totp",
        &json!({"code": code_for(&world.secret, fresh * 30)}).to_string(),
        &session,
        &csrf,
        home,
    )
    .await;
    assert_eq!(status, 204, "step-up from the other client IP {raw}");
    let (status, body, _) = login(&world, "owner", PASSWORD, attacker).await;
    assert_eq!(status, 401, "{body}");
    assert_eq!(body["code"], "invalid_credentials");
    let (status, body, _) = login(&world, "owner", PASSWORD, home).await;
    assert_eq!(
        status, 200,
        "step-up failures on one client IP do not lock another {body}"
    );
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn ua_sa_shared_proxy_peer_does_not_lock_every_account() {
    let world = world(5, None).await;
    let shared = "203.0.113.90";
    let owner_other = "203.0.113.91";
    for _ in 0..5 {
        let (status, body, _) = login(&world, "missing", PASSWORD, shared).await;
        assert_eq!(status, 401, "{body}");
        assert_eq!(body["code"], "invalid_credentials");
        assert_eq!(body["detail"], "invalid credentials");
    }
    let (status, body, cookies) = login(&world, "owner", PASSWORD, shared).await;
    assert_eq!(
        status, 200,
        "failures against another login must not lock the owner {body}"
    );
    let (pending, csrf) = pending_and_csrf(&body, &cookies);
    let fresh = unused_step(&world).await;
    let (status, raw, session_cookies) = finish_totp(
        &world,
        &pending,
        &csrf,
        &code_for(&world.secret, fresh * 30),
        shared,
    )
    .await;
    assert_eq!(status, 204, "{raw}");
    let session = pair(named(&session_cookies, "__Host-ua_session").unwrap());
    let session_csrf = session_csrf(&world, &session).await;
    let (status, raw, _) = post_auth(
        &world,
        "/api/auth/staff",
        &json!({"login": "editor-1", "role": "editor", "password": PASSWORD}).to_string(),
        &session,
        &session_csrf,
        shared,
    )
    .await;
    assert_eq!(status, 201, "{raw}");
    for _ in 0..5 {
        let (status, body, _) = login(&world, "owner", "wrong-password-1", shared).await;
        assert_eq!(status, 401, "{body}");
    }
    let (status, body, _) = login(&world, "owner", PASSWORD, shared).await;
    assert_eq!(status, 401, "{body}");
    assert_eq!(body["code"], "invalid_credentials");
    let (status, body, _) = login(&world, "owner", PASSWORD, owner_other).await;
    assert_eq!(
        status, 200,
        "the owner remains able to sign in from another trusted client IP {body}"
    );
    let (status, body, _) = login(&world, "editor-1", PASSWORD, shared).await;
    assert_eq!(
        status, 200,
        "the editor is not locked by the owner's failures {body}"
    );
    assert_eq!(body["status"], "enroll");
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

/// SEC-03: guesses against one account must not get a fresh budget from every new address.
#[tokio::test]
async fn ua_sa_account_wide_limit_survives_ip_rotation() {
    let world = world(5, None).await;
    for index in 0..19 {
        let ip = format!("198.51.100.{}", index + 1);
        let (status, body, _) = login(&world, "owner", "wrong-password-1", &ip).await;
        assert_eq!(status, 401, "{body}");
    }
    let (status, body, _) = login(&world, "owner", PASSWORD, "198.51.100.200").await;
    assert_eq!(
        status, 200,
        "below the account budget a fresh address signs in {body}"
    );
    let (status, _, _) = login(&world, "owner", "wrong-password-1", "198.51.100.20").await;
    assert_eq!(status, 401);
    let (status, body, _) = login(&world, "owner", PASSWORD, "198.51.100.201").await;
    assert_eq!(
        status, 401,
        "account budget spent: a never-seen address is refused {body}"
    );
    assert_eq!(body["code"], "invalid_credentials");
    let (status, body, _) = login(&world, "missing", PASSWORD, "198.51.100.202").await;
    assert_eq!(status, 401, "{body}");
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

/// SEC-19: expired account-failure rows must not disable the account-wide budget.
/// A history of 400 rows older than the window still leaves the window itself in force.
#[tokio::test]
async fn ua_sa_account_budget_ignores_expired_rows() {
    let world = world(5, None).await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let staff_id: String =
        sqlx::query_scalar("SELECT id FROM staff_accounts WHERE login = 'owner'")
            .fetch_one(&pool)
            .await
            .unwrap();
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let expired = now_ms - (15 * 60 * 1000) - 60_000;
    sqlx::query(
        "INSERT INTO auth_failures (subject_kind, subject, at_unix_ms)
         SELECT 'account', $1, $2 FROM generate_series(1, 400)",
    )
    .bind(format!("account:{staff_id}"))
    .bind(expired)
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;
    for index in 0..20 {
        let ip = format!("198.51.100.{}", index + 1);
        let (status, body, _) = login(&world, "owner", "wrong-password-1", &ip).await;
        assert_eq!(status, 401, "setup failure {index}: {body}");
    }
    let (status, body, _) = login(&world, "owner", PASSWORD, "198.51.100.250").await;
    assert_eq!(
        status, 401,
        "SEC-19: 400 expired rows must not lift the account budget {body}"
    );
    assert_eq!(body["code"], "invalid_credentials");
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

/// SEC-26: the in-window cap is 400 account rows, even when many addresses race.
#[tokio::test]
async fn ua_sa_account_row_cap_stays_at_400() {
    let world = world(5, None).await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let staff_id: String =
        sqlx::query_scalar("SELECT id FROM staff_accounts WHERE login = 'owner'")
            .fetch_one(&pool)
            .await
            .unwrap();
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    sqlx::query(
        "INSERT INTO auth_failures (subject_kind, subject, at_unix_ms)
         SELECT 'account', $1, $2 FROM generate_series(1, 399)",
    )
    .bind(format!("account:{staff_id}"))
    .bind(now_ms)
    .execute(&pool)
    .await
    .unwrap();
    let results = tokio::join!(
        login(&world, "owner", "wrong-password-1", "198.51.101.1"),
        login(&world, "owner", "wrong-password-1", "198.51.101.2"),
        login(&world, "owner", "wrong-password-1", "198.51.101.3"),
        login(&world, "owner", "wrong-password-1", "198.51.101.4"),
        login(&world, "owner", "wrong-password-1", "198.51.101.5"),
        login(&world, "owner", "wrong-password-1", "198.51.101.6"),
        login(&world, "owner", "wrong-password-1", "198.51.101.7"),
        login(&world, "owner", "wrong-password-1", "198.51.101.8"),
    );
    for (status, body, _) in [
        results.0, results.1, results.2, results.3, results.4, results.5, results.6, results.7,
    ] {
        assert_eq!(status, 401, "{body}");
    }
    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM auth_failures WHERE subject_kind = 'account' AND subject = $1 AND at_unix_ms > $2",
    )
    .bind(format!("account:{staff_id}"))
    .bind(now_ms - 60_000)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(rows <= 400, "account cap is 400, wrote {rows}");
    assert_eq!(
        rows, 400,
        "the cap should be filled, not left short, got {rows}"
    );
    pool.close().await;
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

/// SEC-22: the pending-login CSRF token is compared the same way as the session token.
#[tokio::test]
async fn ua_sa_pending_csrf_rejects_a_wrong_token() {
    let world = world(5, None).await;
    let (status, body, cookies) = login(&world, "owner", PASSWORD, "203.0.113.40").await;
    assert_eq!(status, 200, "{body}");
    let (pending, csrf) = pending_and_csrf(&body, &cookies);
    let (status, raw, _) = finish_totp(
        &world,
        &pending,
        "definitely-not-the-token",
        "111111",
        "203.0.113.40",
    )
    .await;
    let body = json_body(&raw);
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["code"], "csrf", "{body}");
    let (status, raw, _) = finish_totp(&world, &pending, &csrf, "000000", "203.0.113.40").await;
    let body = json_body(&raw);
    assert_ne!(
        body["code"], "csrf",
        "the real pending token must be accepted {body}"
    );
    assert_eq!(
        status, 401,
        "a wrong TOTP is invalid_credentials, not csrf {body}"
    );
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

/// SEC-03: one IPv6 /64 is one client, so it shares one failure bucket.
#[tokio::test]
async fn ua_sa_ipv6_same_64_shares_bucket() {
    let world = world(5, None).await;
    for index in 1..=5 {
        let ip = format!("2001:db8:1:2:{index:x}::{index:x}");
        let (status, body, _) = login(&world, "owner", "wrong-password-1", &ip).await;
        assert_eq!(status, 401, "{body}");
    }
    let (status, body, _) = login(&world, "owner", PASSWORD, "2001:db8:1:2:ffff::9").await;
    assert_eq!(
        status, 401,
        "another address of the same /64 is locked {body}"
    );
    let (status, body, _) = login(&world, "owner", PASSWORD, "2001:db8:1:3::1").await;
    assert_eq!(status, 200, "a different /64 is a different client {body}");
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn ua_sa_concurrent_revoke_leaves_one_factor() {
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let world = world(20, Some(barrier)).await;
    let ip = "203.0.113.100";
    let session = full_totp_login(&world, ip).await;
    let csrf = session_csrf(&world, &session).await;
    let (status, raw, _) = post_auth(
        &world,
        "/api/auth/passkey/register/options",
        "{}",
        &session,
        &csrf,
        ip,
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let passkey = SoftPasskey::new();
    let (status, raw, _) = post_auth(
        &world,
        "/api/auth/passkey/register",
        &json!({"label": "Телефон", "credential": passkey.register(&json_body(&raw), ORIGIN, true)})
            .to_string(),
        &session,
        &csrf,
        ip,
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let (status, raw, _) = http(
        world.addr,
        "GET",
        "/api/auth/factors",
        "",
        &[("cookie", &session)],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let factors = json_body(&raw);
    assert_eq!(factors["totp"], true);
    assert_eq!(factors["passkeys"].as_array().unwrap().len(), 1);
    let passkey_id = factors["passkeys"][0]["id"].as_str().unwrap().to_owned();
    let addr = world.addr;
    let session_a = session.clone();
    let csrf_a = csrf.clone();
    let first = tokio::spawn(async move {
        http(
            addr,
            "POST",
            "/api/auth/totp/revoke",
            "{}",
            &[
                ("x-ua-test-ip", "203.0.113.250"),
                ("content-type", "application/json"),
                ("origin", ORIGIN),
                ("cookie", &session_a),
                ("x-csrf-token", &csrf_a),
            ],
        )
        .await
    });
    let session_b = session.clone();
    let csrf_b = csrf.clone();
    let second = tokio::spawn(async move {
        http(
            addr,
            "POST",
            &format!("/api/auth/passkeys/{passkey_id}/revoke"),
            "{}",
            &[
                ("x-ua-test-ip", "203.0.113.250"),
                ("content-type", "application/json"),
                ("origin", ORIGIN),
                ("cookie", &session_b),
                ("x-csrf-token", &csrf_b),
            ],
        )
        .await
    });
    let (left, right) = tokio::time::timeout(std::time::Duration::from_secs(20), async {
        tokio::join!(first, second)
    })
    .await
    .expect("both revoke requests finished");
    let left = left.unwrap();
    let right = right.unwrap();
    let mut outcomes = [left, right];
    outcomes.sort_by_key(|item| item.0);
    assert_eq!(outcomes[0].0, 204, "{:?}", outcomes[0].1);
    assert_eq!(outcomes[1].0, 409, "{}", outcomes[1].1);
    assert_eq!(json_body(&outcomes[1].1)["code"], "last_factor");
    let (status, raw, _) = http(
        world.addr,
        "GET",
        "/api/auth/factors",
        "",
        &[("cookie", &session)],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let left_factors = json_body(&raw);
    let remaining = i64::from(left_factors["totp"].as_bool().unwrap())
        + left_factors["passkeys"].as_array().unwrap().len() as i64;
    assert_eq!(remaining, 1, "concurrent revoke left {raw}");
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn ua_sa_trusted_proxy_without_valid_client_ip_is_400() {
    let world = world(5, None).await;
    let body = json!({"login": "owner", "password": PASSWORD}).to_string();
    let base = [("content-type", "application/json"), ("origin", ORIGIN)];
    let (status, raw, _) = http(world.addr, "POST", "/api/auth/login", &body, &base).await;
    let missing = json_body(&raw);
    assert_eq!(
        status, 400,
        "missing header must not fall back to 127.0.0.1: {missing}"
    );
    assert_eq!(missing["code"], "bad_client_ip");
    for bad in [
        "",
        "   ",
        "not-an-ip",
        "198.51.100.1, 198.51.100.2",
        "198.51.100.1 x",
    ] {
        let mut headers = base.to_vec();
        headers.push(("x-ua-test-ip", bad));
        let (status, raw, _) = http(world.addr, "POST", "/api/auth/login", &body, &headers).await;
        let problem = json_body(&raw);
        assert_eq!(status, 400, "{bad:?} -> {problem}");
        assert_eq!(problem["code"], "bad_client_ip", "{bad:?}");
    }
    let (status, ok, _) = login(&world, "owner", PASSWORD, "198.51.100.7").await;
    assert_eq!(status, 200, "a valid header still signs in: {ok}");
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn ua_sa_untrusted_peer_ignores_client_ip_header() {
    let world = world_with(5, None, vec![std::net::IpAddr::from([10, 9, 9, 9])]).await;
    for octet in 1..=5 {
        let ip = format!("198.51.100.{octet}");
        let (status, body, _) = login(&world, "owner", "wrong-password-1", &ip).await;
        assert_eq!(status, 401, "{body}");
        assert_eq!(body["code"], "invalid_credentials");
    }
    let (status, body, _) = login(&world, "owner", PASSWORD, "198.51.100.9").await;
    assert_eq!(
        status, 401,
        "an untrusted header must not split the lockout counter {body}"
    );
    assert_eq!(body["code"], "invalid_credentials");
    assert_eq!(body["detail"], "invalid credentials");
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn ua_sa_totp_replay_window_csrf_and_rotation() {
    let world = world(20, None).await;
    let ip = "203.0.113.20";
    let (status, _, _) = http(
        world.addr,
        "POST",
        "/api/auth/login",
        &json!({"login": "owner", "password": PASSWORD}).to_string(),
        &[("content-type", "application/json"), ("x-ua-test-ip", ip)],
    )
    .await;
    assert_eq!(status, 403);
    let (status, foreign, _) = http(
        world.addr,
        "POST",
        "/api/auth/login",
        &json!({"login": "owner", "password": PASSWORD}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", "https://evil.example"),
            ("x-ua-test-ip", ip),
        ],
    )
    .await;
    assert_eq!(status, 403);
    assert_eq!(json_body(&foreign)["code"], "csrf");

    let (status, body, cookies) = login(&world, "owner", PASSWORD, ip).await;
    assert_eq!(status, 200, "{body}");
    let (pending, csrf) = pending_and_csrf(&body, &cookies);
    let pending_cookie = named(&cookies, "__Host-ua_pending").unwrap();
    assert!(pending_cookie.contains("Secure") && pending_cookie.contains("HttpOnly"));
    assert!(pending_cookie.contains("SameSite=Strict") && pending_cookie.contains("Path=/"));
    assert!(!pending_cookie.to_ascii_lowercase().contains("domain="));
    let (status, raw, _) =
        finish_totp(&world, &pending, "", &code_for(&world.secret, now()), ip).await;
    assert_eq!(status, 403, "{raw}");
    assert_eq!(json_body(&raw)["code"], "csrf");
    let (status, raw, _) = http(
        world.addr,
        "POST",
        "/api/auth/totp",
        &json!({"code": "000000"}).to_string(),
        &[
            ("x-ua-test-ip", "203.0.113.250"),
            ("content-type", "application/json"),
            ("origin", "https://evil.example"),
            ("cookie", &pending),
            ("x-csrf-token", &csrf),
        ],
    )
    .await;
    assert_eq!(status, 403, "{raw}");

    let current = now() / 30;
    let (status, raw, _) = finish_totp(
        &world,
        &pending,
        &csrf,
        &code_for(&world.secret, (current + 2) * 30),
        ip,
    )
    .await;
    assert_eq!(status, 401, "window edge +2 {raw}");
    let (status, _, session_cookies) = finish_totp(
        &world,
        &pending,
        &csrf,
        &code_for(&world.secret, current * 30),
        ip,
    )
    .await;
    assert_eq!(status, 204);
    let session = pair(named(&session_cookies, "__Host-ua_session").expect("session"));
    let session_cookie = named(&session_cookies, "__Host-ua_session").unwrap();
    assert!(
        session_cookie.contains("Secure")
            && session_cookie.contains("HttpOnly")
            && session_cookie.contains("SameSite=Strict")
    );
    assert!(session_cookie.contains("Max-Age=900"));
    let (status, raw, _) = finish_totp(
        &world,
        &pending,
        &csrf,
        &code_for(&world.secret, current * 30),
        ip,
    )
    .await;
    assert_eq!(status, 401, "replay of the used step {raw}");

    let (status, body, cookies) = login(&world, "owner", PASSWORD, ip).await;
    assert_eq!(status, 200, "{body}");
    let (pending, csrf) = pending_and_csrf(&body, &cookies);
    let earlier = if current > 0 {
        current - 1
    } else {
        current + 1
    };
    let (status, _, rotated) = finish_totp(
        &world,
        &pending,
        &csrf,
        &code_for(&world.secret, earlier * 30),
        ip,
    )
    .await;
    assert_eq!(status, 204, "window edge");
    let new_session = pair(named(&rotated, "__Host-ua_session").unwrap());
    assert_ne!(session, new_session);
    let (old_status, _, _) = http(
        world.addr,
        "GET",
        "/api/session",
        "",
        &[("cookie", &session)],
    )
    .await;
    assert_eq!(old_status, 401, "the previous session was rotated away");
    let (new_status, raw, _) = http(
        world.addr,
        "GET",
        "/api/session",
        "",
        &[("cookie", &new_session)],
    )
    .await;
    assert_eq!(new_status, 200, "{raw}");
    assert_eq!(json_body(&raw)["auth"], "staff");
    let (status, _, _) = http(
        world.addr,
        "POST",
        "/api/auth/bootstrap",
        "{}",
        &[("content-type", "application/json"), ("origin", ORIGIN)],
    )
    .await;
    assert_eq!(status, 404);
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn ua_sa_recovery_single_use_regenerate_and_overlap() {
    let world = world(20, None).await;
    let ip = "203.0.113.30";
    let code = world.material.recovery_codes[0].clone();
    let (login_status, body, cookies) = login(&world, "owner", PASSWORD, ip).await;
    assert_eq!(login_status, 200, "{body}");
    let (pending, csrf) = pending_and_csrf(&body, &cookies);
    let (status, raw, session_cookies) = http(
        world.addr,
        "POST",
        "/api/auth/recovery",
        &json!({"code": code}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &pending),
            ("x-csrf-token", &csrf),
            ("x-ua-test-ip", ip),
        ],
    )
    .await;
    assert_eq!(status, 204, "{raw}");
    let session = pair(named(&session_cookies, "__Host-ua_session").unwrap());
    let csrf = session_csrf(&world, &session).await;
    let (status, raw, _) = http(
        world.addr,
        "POST",
        "/api/auth/recovery/regenerate",
        "{}",
        &[
            ("x-ua-test-ip", "203.0.113.250"),
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &session),
            ("x-csrf-token", &csrf),
        ],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let fresh: Vec<String> =
        serde_json::from_value(json_body(&raw)["recovery_codes"].clone()).unwrap();
    assert_eq!(fresh.len(), 10);
    assert!(!fresh.contains(&code));
    let (status, body, cookies) = login(&world, "owner", PASSWORD, ip).await;
    assert_eq!(status, 200, "{body}");
    let (pending, pending_csrf) = pending_and_csrf(&body, &cookies);
    let (status, second, _) = http(
        world.addr,
        "POST",
        "/api/auth/recovery",
        &json!({"code": code}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &pending),
            ("x-csrf-token", &pending_csrf),
            ("x-ua-test-ip", ip),
        ],
    )
    .await;
    assert_eq!(status, 401, "{second}");
    assert_eq!(json_body(&second)["code"], "invalid_credentials");
    let (status, _, _) = http(
        world.addr,
        "POST",
        "/api/auth/recovery",
        &json!({"code": code}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &pending),
            ("x-csrf-token", &pending_csrf),
            ("x-ua-test-ip", ip),
        ],
    )
    .await;
    assert_eq!(status, 401, "regenerate invalidates the previous codes");
    let (status, _, _) = http(
        world.addr,
        "POST",
        "/api/auth/recovery",
        &json!({"code": fresh[0]}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &pending),
            ("x-csrf-token", &pending_csrf),
            ("x-ua-test-ip", ip),
        ],
    )
    .await;
    assert_eq!(status, 204);
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn ua_sa_recovery_overlap_allows_one_use() {
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let world = world(20, Some(barrier)).await;
    let ip = "203.0.113.31";
    let code = world.material.recovery_codes[1].clone();
    let (status, body, cookies) = login(&world, "owner", PASSWORD, ip).await;
    assert_eq!(status, 200, "{body}");
    let (pending, csrf) = pending_and_csrf(&body, &cookies);
    let world_addr = world.addr;
    let pending_a = pending.clone();
    let csrf_a = csrf.clone();
    let code_a = code.clone();
    let first = tokio::spawn(async move {
        http(
            world_addr,
            "POST",
            "/api/auth/recovery",
            &json!({"code": code_a}).to_string(),
            &[
                ("content-type", "application/json"),
                ("origin", ORIGIN),
                ("cookie", &pending_a),
                ("x-csrf-token", &csrf_a),
                ("x-ua-test-ip", ip),
            ],
        )
        .await
    });
    let pending_b = pending.clone();
    let csrf_b = csrf.clone();
    let code_b = code.clone();
    let second = tokio::spawn(async move {
        http(
            world_addr,
            "POST",
            "/api/auth/recovery",
            &json!({"code": code_b}).to_string(),
            &[
                ("content-type", "application/json"),
                ("origin", ORIGIN),
                ("cookie", &pending_b),
                ("x-csrf-token", &csrf_b),
                ("x-ua-test-ip", ip),
            ],
        )
        .await
    });
    let (left, right) = tokio::time::timeout(std::time::Duration::from_secs(20), async {
        tokio::join!(first, second)
    })
    .await
    .expect("overlap barrier released both recovery requests");
    let (left, _, _) = left.unwrap();
    let (right, _, _) = right.unwrap();
    let mut statuses = [left, right];
    statuses.sort_unstable();
    assert_eq!(statuses, [204, 401]);
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM sessions")
        .fetch_one(&pool)
        .await
        .unwrap();
    let used: i64 =
        sqlx::query_scalar("SELECT count(*) FROM recovery_codes WHERE used_at IS NOT NULL")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(sessions, 1);
    assert_eq!(used, 1);
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn ua_sa_passkey_sign_count_revoke_and_user_verification() {
    let world = world(30, None).await;
    let ip = "203.0.113.40";
    let session = full_totp_login(&world, ip).await;
    let csrf = session_csrf(&world, &session).await;
    let (status, raw, _) = http(
        world.addr,
        "POST",
        "/api/auth/passkey/register/options",
        "{}",
        &[
            ("x-ua-test-ip", "203.0.113.250"),
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &session),
            ("x-csrf-token", &csrf),
        ],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let options = json_body(&raw);
    let weak = SoftPasskey::new();
    let (status, raw, _) = http(
        world.addr,
        "POST",
        "/api/auth/passkey/register",
        &json!({"label": "Слабый", "credential": weak.register(&options, ORIGIN, false)})
            .to_string(),
        &[
            ("x-ua-test-ip", "203.0.113.250"),
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &session),
            ("x-csrf-token", &csrf),
        ],
    )
    .await;
    assert_eq!(status, 401, "user verification is required {raw}");
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM passkeys")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(stored, 0);

    let (status, raw, _) = http(
        world.addr,
        "POST",
        "/api/auth/passkey/register/options",
        "{}",
        &[
            ("x-ua-test-ip", "203.0.113.250"),
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &session),
            ("x-csrf-token", &csrf),
        ],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let first_key = SoftPasskey::new();
    let created = first_key.register(&json_body(&raw), ORIGIN, true);
    let (status, raw, _) = http(
        world.addr,
        "POST",
        "/api/auth/passkey/register",
        &json!({"label": "Ноутбук", "credential": created}).to_string(),
        &[
            ("x-ua-test-ip", "203.0.113.250"),
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &session),
            ("x-csrf-token", &csrf),
        ],
    )
    .await;
    assert_eq!(status, 200, "{raw}");

    assert_eq!(passkey_login(&world, &first_key, ip, 1, true).await, 204);
    assert_eq!(passkey_login(&world, &first_key, ip, 1, true).await, 401);
    let audit: String = sqlx::query_scalar(
        "SELECT coalesce(string_agg(resource || ' ' || result, ','), '') FROM audit_events WHERE capability = 'auth.login'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(audit.contains("sign_count failure"), "{audit}");
    assert_eq!(passkey_login(&world, &first_key, ip, 2, true).await, 204);

    let session = full_totp_login(&world, ip).await;
    let csrf = session_csrf(&world, &session).await;
    let (status, raw, _) = http(
        world.addr,
        "POST",
        "/api/auth/passkey/register/options",
        "{}",
        &[
            ("x-ua-test-ip", "203.0.113.250"),
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &session),
            ("x-csrf-token", &csrf),
        ],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let second_key = SoftPasskey::new();
    let (status, raw, _) = http(
        world.addr,
        "POST",
        "/api/auth/passkey/register",
        &json!({"label": "Телефон", "credential": second_key.register(&json_body(&raw), ORIGIN, true)}).to_string(),
        &[
            ("x-ua-test-ip", "203.0.113.250"),
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &session),
            ("x-csrf-token", &csrf),
        ],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let (status, raw, _) = http(
        world.addr,
        "GET",
        "/api/auth/factors",
        "",
        &[("cookie", &session)],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let factors = json_body(&raw);
    assert_eq!(factors["passkeys"].as_array().unwrap().len(), 2);
    let first_id = factors["passkeys"][0]["id"].as_str().unwrap().to_owned();
    let (status, raw, _) = http(
        world.addr,
        "POST",
        &format!("/api/auth/passkeys/{first_id}/revoke"),
        "{}",
        &[
            ("x-ua-test-ip", "203.0.113.250"),
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &session),
            ("x-csrf-token", &csrf),
        ],
    )
    .await;
    assert_eq!(status, 204, "{raw}");
    assert_eq!(passkey_login(&world, &first_key, ip, 3, true).await, 401);
    assert_eq!(passkey_login(&world, &second_key, ip, 1, true).await, 204);
    let session = full_totp_login(&world, ip).await;
    let csrf = session_csrf(&world, &session).await;
    let (status, raw, _) = http(
        world.addr,
        "POST",
        "/api/auth/totp/revoke",
        "{}",
        &[
            ("x-ua-test-ip", "203.0.113.250"),
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &session),
            ("x-csrf-token", &csrf),
        ],
    )
    .await;
    assert_eq!(status, 204, "{raw}");
    let (factors_status, factors_raw, _) = http(
        world.addr,
        "GET",
        "/api/auth/factors",
        "",
        &[("cookie", &session)],
    )
    .await;
    assert_eq!(factors_status, 200, "{factors_raw}");
    let only = json_body(&factors_raw)["passkeys"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (status, raw, _) = http(
        world.addr,
        "POST",
        &format!("/api/auth/passkeys/{only}/revoke"),
        "{}",
        &[
            ("x-ua-test-ip", "203.0.113.250"),
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &session),
            ("x-csrf-token", &csrf),
        ],
    )
    .await;
    assert_eq!(status, 409, "{raw}");
    assert_eq!(json_body(&raw)["code"], "last_factor");
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

async fn full_totp_login(world: &World, ip: &str) -> String {
    let (status, body, cookies) = login(world, "owner", PASSWORD, ip).await;
    assert_eq!(status, 200, "{body}");
    let (pending, csrf) = pending_and_csrf(&body, &cookies);
    let current = now() / 30;
    let mut steps = vec![current];
    if current > 0 {
        steps.push(current - 1);
    }
    steps.push(current + 1);
    for step in steps {
        let (status, _raw, session_cookies) = finish_totp(
            world,
            &pending,
            &csrf,
            &code_for(&world.secret, step * 30),
            ip,
        )
        .await;
        if status == 204 {
            return pair(named(&session_cookies, "__Host-ua_session").unwrap());
        }
    }
    panic!("no unused totp step was accepted");
}

async fn passkey_login(
    world: &World,
    key: &SoftPasskey,
    ip: &str,
    counter: u32,
    verified: bool,
) -> u16 {
    let (status, body, cookies) = login(world, "owner", PASSWORD, ip).await;
    assert_eq!(status, 200, "{body}");
    let (pending, csrf) = pending_and_csrf(&body, &cookies);
    let (status, raw, _) = http(
        world.addr,
        "POST",
        "/api/auth/passkey/options",
        "{}",
        &[
            ("x-ua-test-ip", "203.0.113.250"),
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &pending),
            ("x-csrf-token", &csrf),
        ],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let assertion = key.authenticate(&json_body(&raw), ORIGIN, counter, verified);
    let (status, _, _) = http(
        world.addr,
        "POST",
        "/api/auth/passkey",
        &assertion.to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &pending),
            ("x-csrf-token", &csrf),
            ("x-ua-test-ip", ip),
        ],
    )
    .await;
    status
}

#[tokio::test]
async fn ua_sa_step_up_staff_changes_and_audit_keep_secrets_out() {
    let world = world(20, None).await;
    let ip = "203.0.113.50";
    let session = full_totp_login(&world, ip).await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    sqlx::query("UPDATE sessions SET step_up_until = 0")
        .execute(&pool)
        .await
        .unwrap();
    let csrf = session_csrf(&world, &session).await;
    let (status, raw, _) = http(
        world.addr,
        "POST",
        "/api/auth/totp/enroll/start",
        "{}",
        &[
            ("x-ua-test-ip", "203.0.113.250"),
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &session),
            ("x-csrf-token", &csrf),
        ],
    )
    .await;
    assert_eq!(status, 403, "{raw}");
    assert_eq!(json_body(&raw)["code"], "step_up_required");
    let current = now() / 30;
    let spare = if current > 0 {
        current - 1
    } else {
        current + 1
    };
    let (status, raw, _) = http(
        world.addr,
        "POST",
        "/api/auth/step-up/totp",
        &json!({"code": code_for(&world.secret, spare * 30)}).to_string(),
        &[
            ("x-ua-test-ip", "203.0.113.250"),
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &session),
            ("x-csrf-token", &csrf),
        ],
    )
    .await;
    assert_eq!(status, 204, "{raw}");
    let (status, raw, _) = http(
        world.addr,
        "POST",
        "/api/auth/staff",
        &json!({"login": "editor-1", "role": "editor", "password": PASSWORD}).to_string(),
        &[
            ("x-ua-test-ip", "203.0.113.250"),
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &session),
            ("x-csrf-token", &csrf),
        ],
    )
    .await;
    assert_eq!(status, 201, "{raw}");
    assert!(json_body(&raw).get("password").is_none());
    let editor_id = json_body(&raw)["id"].as_str().unwrap().to_owned();

    let (status, body, cookies) = login(&world, "editor-1", PASSWORD, "203.0.113.51").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "enroll");
    let (pending, pending_csrf) = pending_and_csrf(&body, &cookies);
    let (status, raw, _) = http(
        world.addr,
        "POST",
        "/api/auth/totp/enroll/start",
        "{}",
        &[
            ("x-ua-test-ip", "203.0.113.250"),
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &pending),
            ("x-csrf-token", &pending_csrf),
        ],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let uri = json_body(&raw)["otpauth_uri"].as_str().unwrap().to_owned();
    assert!(json_body(&raw)["qr_svg"].as_str().unwrap().contains("<svg"));
    let editor_secret = secret_from_uri(&uri);
    let (status, raw, editor_cookies) = http(
        world.addr,
        "POST",
        "/api/auth/totp/enroll/finish",
        &json!({"code": code_for(&editor_secret, now())}).to_string(),
        &[
            ("x-ua-test-ip", "203.0.113.250"),
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &pending),
            ("x-csrf-token", &pending_csrf),
        ],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let editor_session = pair(named(&editor_cookies, "__Host-ua_session").unwrap());
    let shown = json_body(&raw);
    assert_eq!(shown["recovery_codes"].as_array().unwrap().len(), 10);

    let (status, raw, _) = http(
        world.addr,
        "POST",
        &format!("/api/auth/staff/{editor_id}/role"),
        &json!({"role": "viewer"}).to_string(),
        &[
            ("x-ua-test-ip", "203.0.113.250"),
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &session),
            ("x-csrf-token", &csrf),
        ],
    )
    .await;
    assert_eq!(status, 204, "{raw}");
    let (status, _, _) = http(
        world.addr,
        "GET",
        "/api/session",
        "",
        &[("cookie", &editor_session)],
    )
    .await;
    assert_eq!(status, 401, "privilege change rotates the other session");
    let (_status, body, cookies) = login(&world, "editor-1", PASSWORD, "203.0.113.51").await;
    let (pending, pending_csrf) = pending_and_csrf(&body, &cookies);
    let (status, _, editor_cookies) = finish_totp(
        &world,
        &pending,
        &pending_csrf,
        &code_for(&editor_secret, now()),
        "203.0.113.51",
    )
    .await;
    if status == 401 {
        let current = now() / 30;
        let spare = if current > 0 {
            current - 1
        } else {
            current + 1
        };
        let (status, _, editor_cookies) = finish_totp(
            &world,
            &pending,
            &pending_csrf,
            &code_for(&editor_secret, spare * 30),
            "203.0.113.51",
        )
        .await;
        assert_eq!(status, 204);
        let editor_session = pair(named(&editor_cookies, "__Host-ua_session").unwrap());
        let (status, raw, _) = http(
            world.addr,
            "GET",
            "/api/session",
            "",
            &[("cookie", &editor_session)],
        )
        .await;
        assert_eq!(status, 200, "{raw}");
        assert_eq!(json_body(&raw)["role"], "viewer");
    } else {
        assert_eq!(status, 204);
        let editor_session = pair(named(&editor_cookies, "__Host-ua_session").unwrap());
        let (status, raw, _) = http(
            world.addr,
            "GET",
            "/api/session",
            "",
            &[("cookie", &editor_session)],
        )
        .await;
        assert_eq!(status, 200, "{raw}");
        assert_eq!(json_body(&raw)["role"], "viewer");
    }

    let audit: String = sqlx::query_scalar("SELECT coalesce(string_agg(actor || ' ' || capability || ' ' || resource || ' ' || result, E'\\n'), '') FROM audit_events")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(audit.contains("auth.login"));
    assert!(audit.contains("auth.enroll"));
    assert!(audit.contains("auth.staff"));
    assert!(!audit.contains(PASSWORD));
    assert!(!audit.contains(&uri));
    assert!(!audit.contains("otpauth"));
    for code in &world.material.recovery_codes {
        assert!(!audit.contains(code));
    }
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn ua_sa_bootstrap_cli_writes_secrets_once_and_not_to_stdout() {
    let database_url = ephemeral_database("boot").await;
    let dir = std::env::temp_dir().join(format!("ua-boot-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir(&dir).unwrap();
    let password_file = dir.join("password.txt");
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&password_file)
            .unwrap()
            .write_all(PASSWORD.as_bytes())
            .unwrap();
    }
    let bin = std::path::PathBuf::from(env!("CARGO_BIN_EXE_ua-staff-bootstrap"));
    assert!(bin.is_file(), "build ua-staff-bootstrap before this test");
    let output = std::process::Command::new(&bin)
        .args([
            "--login",
            "owner",
            "--password-file",
            password_file.to_str().unwrap(),
            "--sink-dir",
            dir.to_str().unwrap(),
        ])
        .env("UA_DATABASE_URL", &database_url)
        .env("UA_FACTOR_KEY", "ab".repeat(32))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stdout} {stderr}");
    assert!(!stdout.contains("otpauth://"), "{stdout}");
    assert!(!stdout.contains(PASSWORD), "{stdout}");
    assert!(stdout.contains("staff bootstrap created"));
    let otpauth = std::fs::read_to_string(dir.join("otpauth.txt")).unwrap();
    let recovery = std::fs::read_to_string(dir.join("recovery.txt")).unwrap();
    assert!(otpauth.contains("otpauth://totp/"));
    assert!(!stdout.contains(otpauth.trim()));
    assert!(!stdout.contains(recovery.lines().next().unwrap_or("missing")));
    let mode = std::fs::metadata(dir.join("otpauth.txt"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
    let again = std::process::Command::new(&bin)
        .args([
            "--login",
            "owner",
            "--password-file",
            password_file.to_str().unwrap(),
            "--sink-dir",
            dir.to_str().unwrap(),
        ])
        .env("UA_DATABASE_URL", &database_url)
        .env("UA_FACTOR_KEY", "ab".repeat(32))
        .output()
        .unwrap();
    assert_eq!(again.status.code(), Some(2));
    let _ = std::fs::remove_dir_all(&dir);
    drop_database(&database_url)
        .await
        .expect("database teardown");
}
