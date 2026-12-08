//! Catalog 1.6 through the BFF and the in-memory storefront fixture.

use adapter_client::FixtureClient;
use adapter_protocol::SigningKey;
use admin_bff::{bootstrap_owner, migrate, router_with_staff, StaffParams};
use admin_core::{base32_decode, totp_sha1};
use serde_json::{json, Value};
use site_rust::{demo_policy, drop_database, ephemeral_database, spawn, FixtureConfig};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const PASSWORD: &str = "local-fixture-pass-1";
const ORIGIN: &str = "https://localhost";

struct World {
    addr: std::net::SocketAddr,
    database_url: String,
    secret: Vec<u8>,
    _fixture: site_rust::Running,
    fixture_url: String,
}

async fn boot() -> World {
    let database_url = ephemeral_database("catalogbff").await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(8)
        .connect(&database_url)
        .await
        .unwrap();
    migrate(&pool).await.unwrap();
    let factor = [9_u8; 32];
    let material = bootstrap_owner(&pool, &factor, "owner", PASSWORD)
        .await
        .unwrap();
    let totp = secret_from_uri(&material.otpauth_uri);
    let site_user_id: String =
        sqlx::query_scalar("SELECT site_user_id FROM staff_accounts WHERE login = 'owner'")
            .fetch_one(&pool)
            .await
            .unwrap();
    let fixture_url = ephemeral_database("catalogfx").await;
    let secret = vec![0x11; 32];
    let key = SigningKey {
        id: "k".into(),
        secret: secret.clone(),
        not_before: 0,
        not_after: i64::MAX / 2,
    };
    let mut policy = demo_policy();
    let mut owner_grants = policy.get("owner").cloned().unwrap_or_default();
    owner_grants.insert("staff.upsert".to_owned());
    policy.insert(site_user_id, owner_grants);
    let running = spawn(FixtureConfig {
        database_url: fixture_url.clone(),
        keys: vec![key.clone()],
        policy,
        protocol: "1.6.0".into(),
        publish_barrier: 0,
        fail_reservations: 0,
        media_barrier: 0,
        race_barrier: false,
        page_race: false,
        rate_limit: 8,
        captcha: "disabled".into(),
        submit_barrier: 0,
        decide_race: false,
    })
    .await;
    let fixture_addr: std::net::SocketAddr =
        running.base.trim_start_matches("http://").parse().unwrap();
    let outbound = FixtureClient::new(fixture_addr, key).unwrap();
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
        secret: totp,
        _fixture: running,
        fixture_url,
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

async fn next_code(secret: &[u8]) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let wait = 30 - (now % 30) + 1;
    tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
    code_for(secret)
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

async fn session(
    world: &World,
    login: &str,
    enrolled_secret: Option<&[u8]>,
) -> (String, String, Vec<u8>) {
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
        enrolled_secret.unwrap_or(&world.secret).to_vec()
    };
    let (status, raw, cookies) = http(
        world.addr,
        "POST",
        if body["status"] == "enroll" {
            "/api/auth/totp/enroll/finish"
        } else {
            "/api/auth/totp"
        },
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
    let session = pair(
        cookies
            .iter()
            .find(|cookie| cookie.starts_with("__Host-ua_session="))
            .unwrap(),
    );
    let (status, raw, _) = http(
        world.addr,
        "GET",
        "/api/session",
        "",
        &[("cookie", &session)],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let csrf = json_body(&raw)["csrf_token"].as_str().unwrap().to_owned();
    (session, csrf, secret)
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

#[tokio::test]
async fn catalog_three_live_cards_follow_the_protocol() {
    let world = boot().await;
    let (owner, owner_csrf, _) = session(&world, "owner", None).await;
    let (status, created) = call(
        &world,
        "POST",
        "/api/auth/staff",
        &json!({"login": "manager-1", "role": "manager", "password": PASSWORD}).to_string(),
        &owner,
        &owner_csrf,
    )
    .await;
    assert_eq!(status, 201, "{created}");
    let (status, created) = call(
        &world,
        "POST",
        "/api/auth/staff",
        &json!({"login": "admin-1", "role": "admin", "password": PASSWORD}).to_string(),
        &owner,
        &owner_csrf,
    )
    .await;
    assert_eq!(status, 201, "{created}");
    let (manager, manager_csrf, _) = session(&world, "manager-1", None).await;
    let (admin, admin_csrf, _) = session(&world, "admin-1", None).await;

    let (status, listed) = call(
        &world,
        "GET",
        "/api/catalog/items",
        "",
        &manager,
        &manager_csrf,
    )
    .await;
    assert_eq!(status, 200, "{listed}");
    let items = listed["items"].as_array().unwrap();
    assert_eq!(items.len(), 36);
    let by_sku = |sku: &str| items.iter().find(|item| item["sku"] == sku).unwrap();
    assert_eq!(by_sku("03")["name"], "Acme Hand Blender 600 W");
    assert_eq!(by_sku("03")["price"], 39);
    assert_eq!(by_sku("04")["name"], "Acme Coffee Grinder");
    assert_eq!(by_sku("04")["price"], 31);
    assert_eq!(by_sku("13")["name"], "Acme LED Desk Lamp");
    assert_eq!(by_sku("13")["price"], 37);
    assert_eq!(by_sku("03")["photo"], "assets/catalog/03.svg");
    for sku in ["09", "36"] {
        let photo = by_sku(sku)["photo"].as_str().unwrap();
        assert!(photo.starts_with("assets/catalog/"), "{photo}");
        assert!(!photo.contains("://"), "demo photos are local: {photo}");
    }
    let (status, grinder) = call(
        &world,
        "GET",
        "/api/catalog/items/04",
        "",
        &manager,
        &manager_csrf,
    )
    .await;
    assert_eq!(status, 200, "{grinder}");
    let qty = grinder["specs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|spec| spec["field"] == "warranty")
        .unwrap();
    assert_eq!(qty["label"], "Warranty");
    assert_eq!(qty["labels"]["ru"], "Гарантия");
    assert_eq!(qty["label_ru"], "Гарантия");
    assert_eq!(qty["value"], "24 months");
    let article = grinder["specs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|spec| spec["field"] == "article")
        .unwrap();
    assert_eq!(article["value"], "04");
    let (status, missing) = call(
        &world,
        "GET",
        "/api/products/p-kettle",
        "",
        &owner,
        &owner_csrf,
    )
    .await;
    assert_eq!(status, 404, "{missing}");

    let (status, denied) = call(
        &world,
        "PUT",
        "/api/catalog/items/04/draft",
        &json!({"base_revision": 1, "fields": {"kit": {"value": "Grinder, cleaning brush"}}, "role": "owner"}).to_string(),
        &manager,
        &manager_csrf,
    )
    .await;
    assert_eq!(status, 422, "{denied}");
    assert_eq!(denied["code"], "source_required");

    let (status, draft) = call(
        &world,
        "PUT",
        "/api/catalog/items/04/draft",
        &json!({"base_revision": 1, "fields": {"kit": {"value": "Grinder, cleaning brush", "source": "box photo, 21.11"}}}).to_string(),
        &manager,
        &manager_csrf,
    )
    .await;
    assert_eq!(status, 200, "{draft}");
    let id = draft["id"].as_str().unwrap();
    let (status, preview) = call(
        &world,
        "GET",
        &format!("/api/catalog/drafts/{id}/preview"),
        "",
        &manager,
        &manager_csrf,
    )
    .await;
    assert_eq!(status, 200, "{preview}");
    assert_eq!(preview["name"], "Acme Coffee Grinder");
    assert_eq!(preview["rows"].as_array().unwrap().len(), 1);
    assert_eq!(preview["rows"][0]["label"], "In the box");
    assert_eq!(preview["rows"][0]["label_ru"], "Комплектация");
    assert_eq!(
        preview["rows"][0]["before"],
        "Grinder, cleaning brush, quick start guide"
    );
    assert_eq!(preview["rows"][0]["after"], "Grinder, cleaning brush");

    let (status, forbidden) = call(
        &world,
        "PUT",
        "/api/catalog/items/03/draft",
        &json!({"base_revision": 1, "fields": {"price": {"value": 40}}, "role": "owner", "step_up_at": 1}).to_string(),
        &admin,
        &admin_csrf,
    )
    .await;
    assert_eq!(status, 403, "{forbidden}");

    let (status, priced) = call(
        &world,
        "PUT",
        "/api/catalog/items/03/draft",
        &json!({"base_revision": 1, "fields": {"price": {"value": 40}}, "role": "admin", "step_up_at": 1}).to_string(),
        &owner,
        &owner_csrf,
    )
    .await;
    assert_eq!(status, 200, "{priced}");
    let price_id = priced["id"].as_str().unwrap();
    let (status, price_preview) = call(
        &world,
        "GET",
        &format!("/api/catalog/drafts/{price_id}/preview"),
        "",
        &owner,
        &owner_csrf,
    )
    .await;
    assert_eq!(status, 200, "{price_preview}");
    assert_eq!(price_preview["rows"].as_array().unwrap().len(), 1);
    assert_eq!(price_preview["rows"][0]["label"], "Price");
    assert_eq!(price_preview["rows"][0]["label_ru"], "Цена");
    assert_eq!(price_preview["rows"][0]["before"], "$39");
    assert_eq!(price_preview["rows"][0]["after"], "$40");

    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    sqlx::query("UPDATE sessions SET step_up_until = 0")
        .execute(&pool)
        .await
        .unwrap();
    let (status, co2) = call(
        &world,
        "PUT",
        "/api/catalog/items/13/draft",
        &json!({"base_revision": 1, "fields": {"kit": {"value": "Lamp, USB-C cable, power adapter, quick start guide", "source": "box photo, 21.11"}}}).to_string(),
        &owner,
        &owner_csrf,
    )
    .await;
    assert_eq!(status, 200, "{co2}");
    let co2_id = co2["id"].as_str().unwrap();
    let (status, blocked) = call(
        &world,
        "POST",
        "/api/catalog/publications",
        &json!({"draft_ids": [co2_id], "step_up_at": 1, "role": "owner"}).to_string(),
        &owner,
        &owner_csrf,
    )
    .await;
    assert_eq!(status, 401, "{blocked}");
    assert_eq!(blocked["code"], "reauth_required");

    let (status, raw, _) = http(
        world.addr,
        "POST",
        "/api/auth/step-up/totp",
        &json!({"code": next_code(&world.secret).await}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &owner),
            ("x-csrf-token", &owner_csrf),
        ],
    )
    .await;
    assert_eq!(status, 204, "{raw}");
    let (status, published) = call(
        &world,
        "POST",
        "/api/catalog/publications",
        &json!({"draft_ids": [co2_id]}).to_string(),
        &owner,
        &owner_csrf,
    )
    .await;
    assert_eq!(status, 202, "{published}");
    let publication = published["publication_id"].as_str().unwrap();
    let mut live = String::new();
    for _ in 0..5 {
        let (status, body) = call(
            &world,
            "GET",
            &format!("/api/catalog/publications/{publication}"),
            "",
            &owner,
            &owner_csrf,
        )
        .await;
        assert_eq!(status, 200, "{body}");
        live = body["status"].as_str().unwrap().to_owned();
        if live == "live" {
            break;
        }
    }
    assert_eq!(live, "live");
    let (status, card) = call(
        &world,
        "GET",
        "/api/catalog/items/13",
        "",
        &owner,
        &owner_csrf,
    )
    .await;
    assert_eq!(status, 200, "{card}");
    let kit = card["specs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|spec| spec["field"] == "kit")
        .unwrap();
    assert_eq!(
        kit["value"],
        "Lamp, USB-C cable, power adapter, quick start guide"
    );
    let (status, rolled) = call(
        &world,
        "POST",
        &format!("/api/catalog/publications/{publication}/rollback"),
        "{}",
        &owner,
        &owner_csrf,
    )
    .await;
    assert_eq!(status, 202, "{rolled}");
    let rollback_id = rolled["publication_id"].as_str().unwrap();
    let mut restored = String::new();
    for _ in 0..5 {
        let (status, body) = call(
            &world,
            "GET",
            &format!("/api/catalog/publications/{rollback_id}"),
            "",
            &owner,
            &owner_csrf,
        )
        .await;
        assert_eq!(status, 200, "{body}");
        restored = body["status"].as_str().unwrap().to_owned();
        if restored == "live" {
            break;
        }
    }
    assert_eq!(restored, "live");
    let (status, card) = call(
        &world,
        "GET",
        "/api/catalog/items/13",
        "",
        &owner,
        &owner_csrf,
    )
    .await;
    let kit = card["specs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|spec| spec["field"] == "kit")
        .unwrap();
    assert_eq!(status, 200, "{card}");
    assert_eq!(kit["value"], "Lamp, USB-C cable, quick start guide");
    let audit: String = sqlx::query_scalar(
        "SELECT coalesce(string_agg(resource || ' ' || result, ','), '') FROM audit_events WHERE capability LIKE 'catalog.%'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(!audit.contains("3491"), "{audit}");
    assert!(!audit.contains("3 491"), "{audit}");
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
    drop_database(&world.fixture_url)
        .await
        .expect("database teardown");
}
