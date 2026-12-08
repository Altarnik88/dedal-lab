//! Stage 2 of the layout editor: guard reports gate publishing, releases are immutable and
//! restorable, the stylesheet reaches the storefront, history jumps to any point.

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
    site: std::net::SocketAddr,
    fixture_url: String,
    _fixture: site_rust::Running,
}

async fn boot() -> World {
    let database_url = ephemeral_database("layoutrel").await;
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
    let site_user_id: String =
        sqlx::query_scalar("SELECT site_user_id FROM staff_accounts WHERE login = 'owner'")
            .fetch_one(&pool)
            .await
            .unwrap();
    let key = SigningKey {
        id: "k".into(),
        secret: vec![0x11; 32],
        not_before: 0,
        not_after: i64::MAX / 2,
    };
    let fixture_url = ephemeral_database("layoutfx").await;
    let mut policy = demo_policy();
    let owner_grants = policy.get("owner").cloned().unwrap_or_default();
    policy.insert(site_user_id, owner_grants);
    let running = spawn(FixtureConfig {
        database_url: fixture_url.clone(),
        keys: vec![key.clone()],
        policy,
        protocol: "1.7.0".into(),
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
    let site: std::net::SocketAddr = running.base.trim_start_matches("http://").parse().unwrap();
    let outbound = FixtureClient::new(site, key).unwrap();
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
        site,
        fixture_url,
        _fixture: running,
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

fn set(node: &str, level: &str, key: &str, bp: &str, prop: &str, value: Value) -> Value {
    json!({"op": "set", "rule": {"node": node, "scope": {"level": level, "key": key}, "bp": bp, "set": {"prop": prop, "value": value}}})
}

async fn ops(
    world: &World,
    cookie: &str,
    csrf: &str,
    rev: i64,
    group: &str,
    list: Vec<Value>,
) -> (u16, Value) {
    call(
        world,
        "POST",
        "/api/editor/layout/ops",
        &json!({"rev": rev, "group": group, "ops": list}).to_string(),
        cookie,
        csrf,
    )
    .await
}

async fn snapshot(world: &World, cookie: &str, csrf: &str) -> Value {
    let (status, body) = call(world, "GET", "/api/editor/layout", "", cookie, csrf).await;
    assert_eq!(status, 200, "{body}");
    body
}

/// Reports a clean frame (or the given findings) for one sample at both widths.
async fn report(world: &World, cookie: &str, csrf: &str, sample: &str, findings: Value) {
    let now = snapshot(world, cookie, csrf).await;
    for width in [390, 1440] {
        let (status, body) = call(
            world,
            "POST",
            "/api/editor/layout/guard",
            &json!({"rev": now["rev"], "css_sha256": now["css_sha256"], "sample": sample, "width": width, "findings": findings}).to_string(),
            cookie,
            csrf,
        )
        .await;
        assert_eq!(status, 200, "{body}");
    }
}

async fn publish(world: &World, cookie: &str, csrf: &str, extra: Value) -> (u16, Value) {
    let now = snapshot(world, cookie, csrf).await;
    let mut body = json!({"rev": now["rev"]});
    if let (Some(target), Some(more)) = (body.as_object_mut(), extra.as_object()) {
        for (key, value) in more {
            target.insert(key.clone(), value.clone());
        }
    }
    call(
        world,
        "POST",
        "/api/editor/layout/releases",
        &body.to_string(),
        cookie,
        csrf,
    )
    .await
}

async fn site_get(world: &World, path: &str) -> (u16, String) {
    let (status, body, _) = http(world.site, "GET", path, "", &[]).await;
    (status, body)
}

async fn edit(world: &World, cookie: &str, csrf: &str, group: &str, list: Vec<Value>) -> Value {
    let rev = snapshot(world, cookie, csrf).await["rev"].as_i64().unwrap();
    let (status, body) = ops(world, cookie, csrf, rev, group, list).await;
    assert_eq!(status, 200, "{body}");
    body
}

async fn teardown(world: World) {
    let (bff, site) = (world.database_url.clone(), world.fixture_url.clone());
    drop(world);
    drop_database(&bff).await.ok();
    drop_database(&site).await.ok();
}

/// The adapter serves the slot catalog; the seed is only the fallback.
#[tokio::test]
async fn slots_come_from_the_adapter() {
    let world = boot().await;
    let (owner, csrf) = session(&world, "owner").await;
    let (status, slots) = call(&world, "GET", "/api/editor/layout/slots", "", &owner, &csrf).await;
    assert_eq!(status, 200, "{slots}");
    assert_eq!(slots["slots"]["pdp.buy"], "action");
    let now = snapshot(&world, &owner, &csrf).await;
    assert_eq!(now["slots_source"], "adapter", "{now}");
    let (status, raw) = site_get(&world, "/v1/templates/nope/slots").await;
    assert!(status == 401 || status == 404, "{status} {raw}");
    teardown(world).await;
}

/// Publish needs a fresh frame report per touched scope at 390 and 1440, then the stylesheet
/// reaches the storefront under its hash.
#[tokio::test]
async fn publish_needs_reports_and_delivers_css_to_the_storefront() {
    let world = boot().await;
    let (owner, csrf) = session(&world, "owner").await;
    edit(
        &world,
        &owner,
        &csrf,
        "split",
        vec![set("pdp.hero", "item", "03", "desktop", "split", json!(8))],
    )
    .await;
    let (status, blocked) = publish(&world, &owner, &csrf, json!({})).await;
    assert_eq!(status, 422, "{blocked}");
    assert_eq!(
        blocked["missing"],
        json!(["item 03 at 390", "item 03 at 1440"]),
        "{blocked}"
    );
    report(&world, &owner, &csrf, "goods|kitchen|03", json!([])).await;
    let (status, release) = publish(&world, &owner, &csrf, json!({})).await;
    assert_eq!(status, 200, "{release}");
    assert_eq!(release["number"], 1);
    assert_eq!(release["delivered"], true, "{release}");
    let sha = release["sha256"].as_str().unwrap().to_owned();
    let (_, home) = site_get(&world, "/").await;
    let slug = home
        .split("href=\"/product/")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_owned();
    let (status, page) = site_get(&world, &format!("/product/{slug}")).await;
    assert_eq!(status, 200);
    assert!(
        page.contains(&format!("href=\"/layout/{sha}.css\" data-ua-layout")),
        "{page}"
    );
    let (status, css) = site_get(&world, &format!("/layout/{sha}.css")).await;
    assert_eq!(status, 200);
    assert!(css.contains("--ua-l-a:8"), "{css}");
    let (status, again) = publish(&world, &owner, &csrf, json!({})).await;
    assert_eq!(status, 409, "nothing changed since release 1: {again}");
    teardown(world).await;
}

/// A hidden buy button is a static error; frame errors block; a weight error passes only with
/// the owner's confirmation.
#[tokio::test]
async fn guard_errors_block_publish() {
    let world = boot().await;
    let (owner, csrf) = session(&world, "owner").await;
    edit(
        &world,
        &owner,
        &csrf,
        "hide",
        vec![set(
            "pdp.buy",
            "item",
            "03",
            "phone",
            "visible",
            json!(false),
        )],
    )
    .await;
    report(&world, &owner, &csrf, "goods|kitchen|03", json!([])).await;
    let (status, blocked) = publish(&world, &owner, &csrf, json!({})).await;
    assert_eq!(status, 422, "{blocked}");
    assert_eq!(blocked["blocking"][0]["code"], "primary", "{blocked}");
    edit(
        &world,
        &owner,
        &csrf,
        "show",
        vec![json!({"op": "unset", "key": "pdp.buy|visible|item:03|phone"})],
    )
    .await;
    edit(
        &world,
        &owner,
        &csrf,
        "split",
        vec![set("pdp.hero", "item", "03", "desktop", "split", json!(8))],
    )
    .await;
    report(
        &world,
        &owner,
        &csrf,
        "goods|kitchen|03",
        json!([{"code": "weight", "level": "error", "node": "pdp.gallery", "detail": "737 KB"}]),
    )
    .await;
    let (status, heavy) = publish(&world, &owner, &csrf, json!({})).await;
    assert_eq!(status, 422, "{heavy}");
    assert_eq!(heavy["blocking"][0]["code"], "weight");
    let (status, confirmed) = publish(&world, &owner, &csrf, json!({"confirm_weight": true})).await;
    assert_eq!(status, 200, "{confirmed}");
    edit(
        &world,
        &owner,
        &csrf,
        "type",
        vec![set("pdp.title", "item", "03", "phone", "type", json!(6))],
    )
    .await;
    report(&world, &owner, &csrf, "goods|kitchen|03", json!([{"code": "overflow", "level": "error", "node": "pdp.title", "detail": "Blender 312 px > 300 px"}])).await;
    let (status, overflow) = publish(&world, &owner, &csrf, json!({"confirm_weight": true})).await;
    assert_eq!(status, 422, "{overflow}");
    assert_eq!(overflow["blocking"][0]["code"], "overflow");
    // a report for older CSS is refused
    let (status, old) = call(
        &world,
        "POST",
        "/api/editor/layout/guard",
        &json!({"rev": snapshot(&world, &owner, &csrf).await["rev"], "css_sha256": "0".repeat(64), "sample": "goods||03", "width": 390, "findings": []})
            .to_string(),
        &owner,
        &csrf,
    )
    .await;
    assert_eq!(status, 409, "{old}");
    teardown(world).await;
}

/// Releases are immutable; Restore makes a new release with the old rules and hash.
#[tokio::test]
async fn restore_creates_a_new_release_with_the_old_rules() {
    let world = boot().await;
    let (owner, csrf) = session(&world, "owner").await;
    edit(
        &world,
        &owner,
        &csrf,
        "split",
        vec![set("pdp.hero", "item", "03", "desktop", "split", json!(7))],
    )
    .await;
    report(&world, &owner, &csrf, "goods|kitchen|03", json!([])).await;
    let (_, one) = publish(&world, &owner, &csrf, json!({})).await;
    edit(
        &world,
        &owner,
        &csrf,
        "split",
        vec![set("pdp.hero", "item", "03", "desktop", "split", json!(9))],
    )
    .await;
    edit(
        &world,
        &owner,
        &csrf,
        "gap",
        vec![set(
            "pdp.hero",
            "template",
            "goods",
            "desktop",
            "gap",
            json!("2xl"),
        )],
    )
    .await;
    report(&world, &owner, &csrf, "goods|kitchen|03", json!([])).await;
    let (status, two) = publish(&world, &owner, &csrf, json!({})).await;
    assert_eq!(status, 200, "{two}");
    assert_eq!(two["number"], 2);
    let now = snapshot(&world, &owner, &csrf).await;
    let (status, restored) = call(
        &world,
        "POST",
        "/api/editor/layout/releases/1/restore",
        &json!({"rev": now["rev"]}).to_string(),
        &owner,
        &csrf,
    )
    .await;
    assert_eq!(status, 200, "{restored}");
    assert_eq!(restored["number"], 3);
    assert_eq!(restored["sha256"], one["sha256"]);
    assert_eq!(restored["created"], true);
    let after = snapshot(&world, &owner, &csrf).await;
    assert_eq!(
        after["css_sha256"], one["sha256"],
        "the draft is back at release 1"
    );
    assert_eq!(after["dirty"], false);
    let (status, page) = site_get(
        &world,
        &format!("/layout/{}.css", one["sha256"].as_str().unwrap()),
    )
    .await;
    assert_eq!(status, 200, "{page}");
    let (status, list) = call(
        &world,
        "GET",
        "/api/editor/layout/releases",
        "",
        &owner,
        &csrf,
    )
    .await;
    assert_eq!(status, 200, "{list}");
    let numbers: Vec<i64> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["number"].as_i64().unwrap())
        .collect();
    assert_eq!(numbers, vec![3, 2, 1]);
    assert_eq!(list["items"][0]["live"], true);
    assert_eq!(list["items"][0]["restored_from"], 1);
    let (status, same) = call(
        &world,
        "POST",
        "/api/editor/layout/releases/1/restore",
        &json!({"rev": after["rev"]}).to_string(),
        &owner,
        &csrf,
    )
    .await;
    assert_eq!(status, 200, "{same}");
    assert_eq!(
        same["created"], false,
        "restoring the live rules again is a no-op"
    );
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect(&world.database_url)
        .await
        .unwrap();
    let changed = sqlx::query("UPDATE ly_releases SET css = '' WHERE number = 1")
        .execute(&pool)
        .await;
    assert!(changed.is_err(), "releases are immutable");
    let deleted = sqlx::query("DELETE FROM ly_releases").execute(&pool).await;
    assert!(deleted.is_err(), "releases are immutable");
    pool.close().await;
    teardown(world).await;
}

/// History list, roll back to a point and forward again; undo of a step whose rule someone
/// else changed later is refused with names.
#[tokio::test]
async fn history_goto_and_undo_of_a_touched_step() {
    let world = boot().await;
    let (owner, csrf) = session(&world, "owner").await;
    let empty = snapshot(&world, &owner, &csrf).await;
    edit(
        &world,
        &owner,
        &csrf,
        "split",
        vec![set("pdp.hero", "item", "03", "desktop", "split", json!(7))],
    )
    .await;
    let first = snapshot(&world, &owner, &csrf).await;
    edit(
        &world,
        &owner,
        &csrf,
        "type",
        vec![set("pdp.title", "item", "03", "desktop", "type", json!(5))],
    )
    .await;
    edit(
        &world,
        &owner,
        &csrf,
        "gap",
        vec![set("pdp.hero", "item", "03", "desktop", "gap", json!("xl"))],
    )
    .await;
    let full = snapshot(&world, &owner, &csrf).await;
    let (status, history) = call(
        &world,
        "GET",
        "/api/editor/layout/history",
        "",
        &owner,
        &csrf,
    )
    .await;
    assert_eq!(status, 200, "{history}");
    let rows = history["items"].as_array().unwrap();
    assert_eq!(rows.len(), 3, "{history}");
    assert_eq!(rows[0]["current"], true);
    let oldest = rows[2]["id"].as_i64().unwrap();
    let (status, back) = call(
        &world,
        "POST",
        "/api/editor/layout/history/goto",
        &json!({"rev": full["rev"], "id": oldest}).to_string(),
        &owner,
        &csrf,
    )
    .await;
    assert_eq!(status, 200, "{back}");
    assert_eq!(back["css"], first["css"]);
    assert_eq!(back["history"], json!({"undo": 1, "redo": 2}));
    let (_, history) = call(
        &world,
        "GET",
        "/api/editor/layout/history",
        "",
        &owner,
        &csrf,
    )
    .await;
    assert_eq!(history["items"][0]["undone"], true);
    assert_eq!(history["items"][2]["current"], true);
    let (status, zero) = call(
        &world,
        "POST",
        "/api/editor/layout/history/goto",
        &json!({"rev": back["rev"], "id": 0}).to_string(),
        &owner,
        &csrf,
    )
    .await;
    assert_eq!(status, 200, "{zero}");
    assert_eq!(zero["css"], empty["css"]);
    let newest = rows[0]["id"].as_i64().unwrap();
    let (status, forward) = call(
        &world,
        "POST",
        "/api/editor/layout/history/goto",
        &json!({"rev": zero["rev"], "id": newest}).to_string(),
        &owner,
        &csrf,
    )
    .await;
    assert_eq!(status, 200, "{forward}");
    assert_eq!(forward["css"], full["css"]);
    let (admin, admin_csrf) = planted(&world.database_url, "admin").await;
    edit(
        &world,
        &admin,
        &admin_csrf,
        "gap-admin",
        vec![set(
            "pdp.hero",
            "item",
            "03",
            "desktop",
            "gap",
            json!("2xl"),
        )],
    )
    .await;
    let now = snapshot(&world, &owner, &csrf).await;
    let (status, refused) = call(
        &world,
        "POST",
        "/api/editor/layout/undo",
        &json!({"rev": now["rev"]}).to_string(),
        &owner,
        &csrf,
    )
    .await;
    assert_eq!(status, 409, "{refused}");
    assert!(
        refused["detail"]
            .as_str()
            .unwrap_or("")
            .contains("staff-admin"),
        "{refused}"
    );
    teardown(world).await;
}
