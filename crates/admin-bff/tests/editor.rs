//! Editor drafts stay in the admin database. The manager is rejected on the
//! server. Only the owner can publish.

use adapter_client::FixtureClient;
use adapter_protocol::SigningKey;
use admin_bff::{bootstrap_owner, migrate, router_with_staff, StaffParams};
use admin_core::{base32_decode, totp_sha1};
use base64::Engine;
use serde_json::{json, Value};
use site_rust::{drop_database, ephemeral_database};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const PASSWORD: &str = "local-fixture-pass-1";
const ORIGIN: &str = "https://localhost";

struct World {
    addr: std::net::SocketAddr,
    database_url: String,
    secret: Vec<u8>,
}

async fn boot() -> World {
    let database_url = ephemeral_database("editorbff").await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(4)
        .connect(&database_url)
        .await
        .unwrap();
    migrate(&pool).await.unwrap();
    let factor = [9_u8; 32];
    let material = bootstrap_owner(&pool, &factor, "owner", PASSWORD)
        .await
        .unwrap();
    let key = SigningKey {
        id: "k".into(),
        secret: vec![0x11; 32],
        not_before: 0,
        not_after: i64::MAX / 2,
    };
    let outbound = FixtureClient::new("127.0.0.1:9".parse().unwrap(), key).unwrap();
    let params = StaffParams {
        factor_key: factor,
        rp_id: "localhost".into(),
        origin: ORIGIN.into(),
        lockout_limit: 20,
        lockout_window_ms: 15 * 60 * 1000,
        session_ttl_secs: 30 * 60,
        step_up_ttl_secs: 300,
        pending_ttl_secs: 300,
        absolute_ttl_secs: 8 * 60 * 60,
        password_login: true,
        oauth: Vec::new(),
        overlap: None,
        client_ip_header: Some("x-ua-test-ip".into()),
        trusted_proxy_ips: Vec::new(),
    };
    let app = router_with_staff(pool, Arc::new(outbound), params)
        .await
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await;
    });
    World {
        addr,
        database_url,
        secret: secret_from_uri(&material.otpauth_uri),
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

fn code_for(secret: &[u8]) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    format!("{:06}", totp_sha1(secret, now, 30, 6))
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
    let raw = text.split("\r\n\r\n").nth(1).unwrap_or("").to_owned();
    (status, raw, cookies)
}

fn pair(set_cookie: &str) -> String {
    set_cookie.split(';').next().unwrap().to_owned()
}

fn json_body(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap_or(json!({}))
}

async fn session(world: &World, login: &str) -> (String, String) {
    let (status, raw, cookies) = http(
        world.addr,
        "POST",
        "/api/auth/login",
        &json!({"login": login, "password": PASSWORD}).to_string(),
        &[("content-type", "application/json"), ("origin", ORIGIN)],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let body = json_body(&raw);
    let pending = pair(
        cookies
            .iter()
            .find(|cookie| cookie.starts_with("__Host-ua_pending="))
            .unwrap(),
    );
    let csrf = body["csrf_token"].as_str().unwrap();
    let secret = if body["status"] == "enroll" {
        let (status, raw, _) = http(
            world.addr,
            "POST",
            "/api/auth/totp/enroll/start",
            "{}",
            &[
                ("content-type", "application/json"),
                ("origin", ORIGIN),
                ("cookie", &pending),
                ("x-csrf-token", csrf),
            ],
        )
        .await;
        assert_eq!(status, 200, "{raw}");
        secret_from_uri(json_body(&raw)["otpauth_uri"].as_str().unwrap())
    } else {
        world.secret.clone()
    };
    let path = if body["status"] == "enroll" {
        "/api/auth/totp/enroll/finish"
    } else {
        "/api/auth/totp"
    };
    let (status, raw, cookies) = http(
        world.addr,
        "POST",
        path,
        &json!({"code": code_for(&secret)}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &pending),
            ("x-csrf-token", csrf),
        ],
    )
    .await;
    assert_eq!(
        status,
        if body["status"] == "enroll" { 200 } else { 204 },
        "{raw}"
    );
    let cookie = pair(
        cookies
            .iter()
            .find(|item| item.starts_with("__Host-ua_session="))
            .unwrap(),
    );
    let (status, raw, _) = http(
        world.addr,
        "GET",
        "/api/session",
        "",
        &[("cookie", &cookie)],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    (
        cookie,
        json_body(&raw)["csrf_token"].as_str().unwrap().to_owned(),
    )
}

async fn call(
    world: &World,
    method: &str,
    path: &str,
    body: &str,
    cookie: &str,
    csrf: &str,
) -> (u16, Value) {
    let (status, raw, _) = http(
        world.addr,
        method,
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
    (status, json_body(&raw))
}

async fn planted(database_url: &str, role: &str) -> (String, String) {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect(database_url)
        .await
        .unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let csrf = format!("csrf-{role}");
    let expires = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
        + 3600;
    sqlx::query(
        "INSERT INTO sessions (id, actor, role, csrf_token, expires_at) VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(&id)
    .bind(format!("staff-{role}"))
    .bind(role)
    .bind(&csrf)
    .bind(expires)
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;
    (format!("__Host-ua_session={id}"), csrf)
}

fn draft() -> Value {
    json!({
        "element": "button",
        "scope": "product",
        "scope_key": "03",
        "props": {
            "model": "solid",
            "motion": "curtain",
            "curtain_color": "#C89B3C",
            "curtain_dir": "left",
            "duration_ms": 450,
            "hover_text": "#141413",
            "font": "Manrope",
            "font_size": 12,
            "text_color": "#FFFFFF",
            "width_390": 280,
            "height_390": 48,
            "width_1440": 360,
            "height_1440": 48
        }
    })
}

#[tokio::test]
async fn owner_publishes_button_css_and_manager_is_rejected() {
    let world = boot().await;
    let (owner, owner_csrf) = session(&world, "owner").await;
    let (status, cards) = call(&world, "GET", "/api/editor/cards", "", &owner, &owner_csrf).await;
    assert_eq!(status, 200, "{cards}");
    assert_eq!(cards["budget"]["good_kb"], 350);
    assert_eq!(cards["budget"]["heavy_kb"], 700);
    assert_eq!(cards["cards"][2]["price_amount"], 11);
    assert_eq!(cards["cards"][1]["name"], "Acme Ultrasonic Humidifier");
    assert_eq!(cards["places"]["button"], 36);

    let (status, saved) = call(
        &world,
        "PUT",
        "/api/editor/drafts",
        &draft().to_string(),
        &owner,
        &owner_csrf,
    )
    .await;
    assert_eq!(status, 200, "{saved}");
    assert!(saved["css"].as_str().unwrap().contains("data-sku=\"03\""));
    assert!(saved["css"].as_str().unwrap().contains("450ms"));
    assert!(saved["css"]
        .as_str()
        .unwrap()
        .contains("prefers-reduced-motion"));
    assert!(saved["css"].as_str().unwrap().contains("#C89B3C"));
    assert_eq!(saved["zones"][0]["zone_first"], "heavy");
    let (status, before) = call(&world, "GET", "/api/editor/drafts", "", &owner, &owner_csrf).await;
    assert_eq!(status, 200, "{before}");
    assert_eq!(
        before["pending"], 1,
        "a saved draft the live site lacks is pending"
    );

    let (status, published) = call(
        &world,
        "POST",
        "/api/editor/publications",
        "",
        &owner,
        &owner_csrf,
    )
    .await;
    assert_eq!(status, 200, "{published}");
    assert_eq!(published["number"], 1);
    let (status, after) = call(&world, "GET", "/api/editor/drafts", "", &owner, &owner_csrf).await;
    assert_eq!(status, 200, "{after}");
    assert_eq!(after["pending"], 0, "published drafts are clean");
    let (status, again) = call(
        &world,
        "POST",
        "/api/editor/publications",
        "",
        &owner,
        &owner_csrf,
    )
    .await;
    assert_eq!(status, 409, "{again}");
    assert_eq!(again["code"], "nothing_to_publish");

    let (status, rolled) = call(
        &world,
        "POST",
        "/api/editor/publications/rollback",
        "",
        &owner,
        &owner_csrf,
    )
    .await;
    assert_eq!(status, 200, "{rolled}");
    assert_eq!(rolled["rolled_back"], 1);
    let (status, rolled_drafts) =
        call(&world, "GET", "/api/editor/drafts", "", &owner, &owner_csrf).await;
    assert_eq!(status, 200, "{rolled_drafts}");
    assert_eq!(
        rolled_drafts["pending"], 1,
        "after a rollback the drafts are unpublished again"
    );

    let (manager, manager_csrf) = planted(&world.database_url, "manager").await;
    let (admin, admin_csrf) = planted(&world.database_url, "admin").await;

    let (status, denied) = call(
        &world,
        "GET",
        "/api/editor/drafts",
        "",
        &manager,
        &manager_csrf,
    )
    .await;
    assert_eq!(status, 403, "{denied}");
    let (status, _) = call(
        &world,
        "PUT",
        "/api/editor/drafts",
        &draft().to_string(),
        &manager,
        &manager_csrf,
    )
    .await;
    assert_eq!(status, 403);
    let (status, _) = call(
        &world,
        "POST",
        "/api/editor/publications",
        "",
        &manager,
        &manager_csrf,
    )
    .await;
    assert_eq!(status, 403);
    let (status, seen) = call(
        &world,
        "GET",
        "/api/editor/cards",
        "",
        &manager,
        &manager_csrf,
    )
    .await;
    assert_eq!(status, 200, "{seen}");

    let (status, _) = call(
        &world,
        "PUT",
        "/api/editor/drafts",
        &draft().to_string(),
        &admin,
        &admin_csrf,
    )
    .await;
    assert_eq!(status, 200);
    let (status, blocked) = call(
        &world,
        "POST",
        "/api/editor/publications",
        "",
        &admin,
        &admin_csrf,
    )
    .await;
    assert_eq!(status, 403, "{blocked}");

    drop_database(&world.database_url).await.ok();
}

fn tiny_png() -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==")
        .unwrap()
}

async fn exchange(
    addr: std::net::SocketAddr,
    method: &str,
    path: &str,
    body: &[u8],
    headers: &[(&str, &str)],
) -> (u16, String, Vec<u8>) {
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
    stream.write_all(body).await.unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    let split = buf.windows(4).position(|window| window == b"\r\n\r\n");
    let split = split.unwrap();
    let header = String::from_utf8_lossy(&buf[..split]).to_string();
    let status = header.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, header, buf[split + 4..].to_vec())
}

#[tokio::test]
async fn background_png_uploads_without_ffmpeg_and_svg_is_rejected() {
    let world = boot().await;
    let (owner, csrf) = session(&world, "owner").await;
    let (status, header, body) = exchange(
        world.addr,
        "POST",
        "/api/editor/resources/file?kind=background&name=Pole",
        &tiny_png(),
        &[
            ("content-type", "application/octet-stream"),
            ("origin", ORIGIN),
            ("cookie", &owner),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "bg-png-1"),
        ],
    )
    .await;
    let raw = String::from_utf8_lossy(&body).to_string();
    assert_eq!(status, 201, "{header}\n{raw}");
    let stored = json_body(&raw);
    let id = stored["id"].as_str().unwrap().to_owned();
    let variants: Vec<&str> = stored["meta"]["variants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item.as_str().unwrap())
        .collect();
    assert_eq!(variants, ["webp-1440", "webp-390", "png-1440", "png-390"]);
    assert!(!variants.iter().any(|role| role.contains("avif")));

    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect(&world.database_url)
        .await
        .unwrap();
    let roles: Vec<String> = sqlx::query_scalar(
        "SELECT role FROM ed_resource_files WHERE resource_id = $1 ORDER BY role",
    )
    .bind(&id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(roles, ["png-1440", "png-390", "webp-1440", "webp-390"]);
    let svg_body = br##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="#141413"/></svg>"##;
    let (status, _, body) = exchange(
        world.addr,
        "POST",
        "/api/editor/resources/file?kind=background&name=Vector",
        svg_body,
        &[
            ("content-type", "image/svg+xml"),
            ("origin", ORIGIN),
            ("cookie", &owner),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "bg-svg-1"),
        ],
    )
    .await;
    let raw = String::from_utf8_lossy(&body).to_string();
    assert_eq!(status, 415, "{raw}");
    assert_eq!(
        json_body(&raw)["detail"],
        "SVG is not accepted: upload a PNG, JPG or WebP"
    );
    let left: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ed_resources WHERE kind = 'background'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(left, 1);

    let mut draft = draft();
    draft["element"] = json!("section");
    draft["props"]["bg_image"] = json!(id);
    let (status, saved) = call(
        &world,
        "PUT",
        "/api/editor/drafts",
        &draft.to_string(),
        &owner,
        &csrf,
    )
    .await;
    assert_eq!(status, 200, "{saved}");
    let css = saved["css"].as_str().unwrap();
    let html = saved["background_html"].as_str().unwrap();
    assert!(css.contains("role=webp-1440"));
    assert!(!css.contains("avif"));
    assert!(!css.contains("image/avif"));
    assert!(html.contains("type=\"image/webp\""));
    assert!(html.contains(&format!("/api/editor/resources/{id}/file?role=png-1440")));
    assert!(!html.contains("image/avif"));
    assert!(!html.contains("srcset=\"\""));
    assert!(!html.contains("src=\"\""));

    let (status, header, bytes) = exchange(
        world.addr,
        "GET",
        &format!("/api/editor/resources/{id}/file?role=webp-1440"),
        b"",
        &[("cookie", &owner)],
    )
    .await;
    assert_eq!(status, 200, "{header}");
    assert!(header.to_ascii_lowercase().contains("image/webp"));
    assert!(!bytes.is_empty());
    let (status, _, body) = exchange(
        world.addr,
        "GET",
        &format!("/api/editor/resources/{id}/file?role=avif-1440"),
        b"",
        &[("cookie", &owner)],
    )
    .await;
    assert_eq!(status, 400, "{}", String::from_utf8_lossy(&body));
    pool.close().await;
    drop_database(&world.database_url).await.ok();
}
