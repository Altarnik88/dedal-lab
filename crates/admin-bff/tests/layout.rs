//! Layout rules of the visual editor: stored by identity, revision-checked, validated on the
//! server, history on the server. Managers and requests without CSRF are rejected.

use adapter_client::FixtureClient;
use adapter_protocol::SigningKey;
use admin_bff::{bootstrap_owner, migrate, router_with_staff, StaffParams};
use admin_core::{base32_decode, totp_sha1};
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
    let database_url = ephemeral_database("layoutbff").await;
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

#[tokio::test]
async fn ops_upsert_by_identity() {
    let world = boot().await;
    let (owner, csrf) = session(&world, "owner").await;
    let (status, start) = call(&world, "GET", "/api/editor/layout", "", &owner, &csrf).await;
    assert_eq!(status, 200, "{start}");
    assert_eq!(start["rev"], 0);
    assert_eq!(start["rules"], json!([]));
    let (status, slots) = call(&world, "GET", "/api/editor/layout/slots", "", &owner, &csrf).await;
    assert_eq!(status, 200, "{slots}");
    assert_eq!(slots["slots"]["pdp.hero"], "row");
    assert_eq!(slots["slots"]["pdp.gallery"], "media");
    let (status, one) = ops(
        &world,
        &owner,
        &csrf,
        0,
        "a",
        vec![set("pdp.hero", "item", "03", "desktop", "split", json!(6))],
    )
    .await;
    assert_eq!(status, 200, "{one}");
    let (status, two) = ops(
        &world,
        &owner,
        &csrf,
        1,
        "b",
        vec![set("pdp.hero", "item", "03", "desktop", "split", json!(8))],
    )
    .await;
    assert_eq!(status, 200, "{two}");
    assert_eq!(two["rev"], 2);
    let rules = two["rules"].as_array().unwrap();
    assert_eq!(rules.len(), 1, "{two}");
    assert_eq!(rules[0]["set"]["value"], 8);
    let (status, three) = ops(
        &world,
        &owner,
        &csrf,
        2,
        "c",
        vec![set(
            "pdp.hero",
            "template",
            "goods",
            "desktop",
            "split",
            json!(5),
        )],
    )
    .await;
    assert_eq!(status, 200, "{three}");
    assert_eq!(
        three["rules"].as_array().unwrap().len(),
        2,
        "another scope is another identity"
    );
    let (status, four) = call(
        &world,
        "POST",
        "/api/editor/layout/ops",
        &json!({"rev": 3, "ops": [{"op": "unset", "key": "pdp.hero|split|template:goods|desktop"}]})
            .to_string(),
        &owner,
        &csrf,
    )
    .await;
    assert_eq!(status, 200, "{four}");
    assert_eq!(four["rules"].as_array().unwrap().len(), 1);
    // Server-side validation: nothing outside the grammar is stored.
    let (status, bad) = ops(
        &world,
        &owner,
        &csrf,
        4,
        "d",
        vec![set(
            "pdp.hero",
            "item",
            "03",
            "desktop",
            "gap",
            json!("1px;}body{display:none"),
        )],
    )
    .await;
    assert_eq!(status, 422, "{bad}");
    assert_eq!(bad["problems"][0]["code"], "value");
    let (status, bad) = ops(
        &world,
        &owner,
        &csrf,
        4,
        "d",
        vec![set(
            "pdp.hero",
            "item",
            "03\"]{x:y}",
            "desktop",
            "gap",
            json!("m"),
        )],
    )
    .await;
    assert_eq!(status, 422, "{bad}");
    let (status, bad) = ops(
        &world,
        &owner,
        &csrf,
        4,
        "d",
        vec![set("body", "item", "03", "desktop", "gap", json!("m"))],
    )
    .await;
    assert_eq!(status, 422, "{bad}");
    let (_, after) = call(&world, "GET", "/api/editor/layout", "", &owner, &csrf).await;
    assert_eq!(after["rev"], 4, "rejected writes do not move the revision");
    drop_database(&world.database_url).await.ok();
}

#[tokio::test]
async fn ops_stale_rev_is_409() {
    let world = boot().await;
    let (owner, csrf) = session(&world, "owner").await;
    let (status, _) = ops(
        &world,
        &owner,
        &csrf,
        0,
        "a",
        vec![set("pdp.hero", "item", "03", "desktop", "split", json!(7))],
    )
    .await;
    assert_eq!(status, 200);
    let (status, body) = ops(
        &world,
        &owner,
        &csrf,
        0,
        "b",
        vec![set("pdp.hero", "item", "03", "desktop", "split", json!(4))],
    )
    .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["rev"], 1);
    let (_, now) = call(&world, "GET", "/api/editor/layout", "", &owner, &csrf).await;
    assert_eq!(
        now["rules"][0]["set"]["value"], 7,
        "the stale write changed nothing"
    );
    drop_database(&world.database_url).await.ok();
}

#[tokio::test]
async fn manager_without_template_write_is_403() {
    let world = boot().await;
    let (manager, csrf) = planted(&world.database_url, "manager").await;
    for (method, path, body) in [
        ("GET", "/api/editor/layout", String::new()),
        ("GET", "/api/editor/layout/slots", String::new()),
        (
            "POST",
            "/api/editor/layout/ops",
            json!({"rev": 0, "ops": [set("pdp.hero", "item", "03", "desktop", "split", json!(8))]})
                .to_string(),
        ),
        (
            "POST",
            "/api/editor/layout/undo",
            json!({"rev": 0}).to_string(),
        ),
    ] {
        let (status, reply) = call(&world, method, path, &body, &manager, &csrf).await;
        assert_eq!(status, 403, "{path} {reply}");
    }
    drop_database(&world.database_url).await.ok();
}

#[tokio::test]
async fn ops_without_csrf_is_403() {
    let world = boot().await;
    let (owner, _csrf) = session(&world, "owner").await;
    let body =
        json!({"rev": 0, "ops": [set("pdp.hero", "item", "03", "desktop", "split", json!(8))]})
            .to_string();
    let (status, _, _) = http(
        world.addr,
        "POST",
        "/api/editor/layout/ops",
        &body,
        &[
            ("content-type", "application/json"),
            ("origin", ORIGIN),
            ("cookie", &owner),
        ],
    )
    .await;
    assert_eq!(status, 403);
    let (status, reply) = call(
        &world,
        "POST",
        "/api/editor/layout/ops",
        &body,
        &owner,
        "csrf-foreign",
    )
    .await;
    assert_eq!(status, 403, "{reply}");
    let (_, now) = call(&world, "GET", "/api/editor/layout", "", &owner, &_csrf).await;
    assert_eq!(now["rev"], 0);
    drop_database(&world.database_url).await.ok();
}

/// The shell posts `css` as is to the preview frame (`{type: "ed-css", css}`), where the bridge sets
/// it as the text of a `<style>`. It must be plain layered CSS that cannot close the element.
#[tokio::test]
async fn css_reaches_preview_message_shape() {
    let world = boot().await;
    let (owner, csrf) = session(&world, "owner").await;
    let (status, body) = ops(
        &world,
        &owner,
        &csrf,
        0,
        "split",
        vec![
            set("pdp.hero", "item", "03", "desktop", "split", json!(8)),
            set(
                "pdp.title",
                "template",
                "goods",
                "desktop",
                "type",
                json!(5),
            ),
        ],
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let css = body["css"].as_str().unwrap();
    assert!(css.starts_with("@property --ua-l-gap"), "{css}");
    assert!(css.contains("@layer ua-base, ua-template, ua-category, ua-item;"));
    assert!(css.contains("@container ua-page (min-width:768px){\n[data-ua-item=\"03\"] [data-ua-node=\"pdp.hero\"]{--ua-l-a:8;--ua-l-b:4}"), "{css}");
    assert!(
        css.contains(
            "[data-ua-template=\"goods\"] [data-ua-node=\"pdp.title\"]{--ua-l-fs:var(--ua-type-5,"
        ),
        "{css}"
    );
    assert!(!css.contains('<') && !css.contains("!important") && !css.contains("url("));
    let (_, again) = call(&world, "GET", "/api/editor/layout", "", &owner, &csrf).await;
    assert_eq!(
        again["css"], body["css"],
        "the stored draft compiles to the same bytes after reload"
    );
    drop_database(&world.database_url).await.ok();
}

/// Stage 2 history: one slider drag (one group, quick writes) is one undo step; undo and redo
/// restore byte-identical CSS and survive reload because they live in `ly_ops`.
#[tokio::test]
async fn slider_drag_is_one_undo_step_and_redo_reapplies() {
    let world = boot().await;
    let (owner, csrf) = session(&world, "owner").await;
    let (_, empty) = call(&world, "GET", "/api/editor/layout", "", &owner, &csrf).await;
    let mut rev = 0;
    for value in [6, 7, 8, 9, 8] {
        let (status, body) = ops(
            &world,
            &owner,
            &csrf,
            rev,
            "pdp.hero|split|item:03|desktop",
            vec![set(
                "pdp.hero",
                "item",
                "03",
                "desktop",
                "split",
                json!(value),
            )],
        )
        .await;
        assert_eq!(status, 200, "{body}");
        rev = body["rev"].as_i64().unwrap();
    }
    let (_, dragged) = call(&world, "GET", "/api/editor/layout", "", &owner, &csrf).await;
    assert_eq!(dragged["history"]["undo"], 1, "{dragged}");
    let (status, title) = ops(
        &world,
        &owner,
        &csrf,
        rev,
        "pdp.title|type|item:03|desktop",
        vec![set("pdp.title", "item", "03", "desktop", "type", json!(5))],
    )
    .await;
    assert_eq!(status, 200, "{title}");
    assert_eq!(title["history"]["undo"], 2, "another rule is another step");
    let (status, undone) = call(
        &world,
        "POST",
        "/api/editor/layout/undo",
        &json!({"rev": title["rev"]}).to_string(),
        &owner,
        &csrf,
    )
    .await;
    assert_eq!(status, 200, "{undone}");
    assert_eq!(undone["css"], dragged["css"]);
    let (status, undone) = call(
        &world,
        "POST",
        "/api/editor/layout/undo",
        &json!({"rev": undone["rev"]}).to_string(),
        &owner,
        &csrf,
    )
    .await;
    assert_eq!(status, 200, "{undone}");
    assert_eq!(
        undone["css"], empty["css"],
        "one undo returns to before the drag"
    );
    assert_eq!(undone["history"], json!({"undo": 0, "redo": 2}));
    let (status, redone) = call(
        &world,
        "POST",
        "/api/editor/layout/redo",
        &json!({"rev": undone["rev"]}).to_string(),
        &owner,
        &csrf,
    )
    .await;
    assert_eq!(status, 200, "{redone}");
    assert_eq!(redone["css"], dragged["css"]);
    let (status, stale) = call(
        &world,
        "POST",
        "/api/editor/layout/undo",
        &json!({"rev": 0}).to_string(),
        &owner,
        &csrf,
    )
    .await;
    assert_eq!(status, 409, "{stale}");
    // a new edit after undo drops the redo branch
    let (status, fresh) = ops(
        &world,
        &owner,
        &csrf,
        redone["rev"].as_i64().unwrap(),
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
    assert_eq!(status, 200, "{fresh}");
    assert_eq!(fresh["history"], json!({"undo": 2, "redo": 0}));
    drop_database(&world.database_url).await.ok();
}

/// ux-spec §6: writes of one group within 800 ms are one step; after a longer pause the same
/// group starts a new step, so two drags of the same handle are two undos.
#[tokio::test]
async fn same_group_after_a_pause_over_800_ms_is_a_new_step() {
    let world = boot().await;
    let (owner, csrf) = session(&world, "owner").await;
    let write = |value: i64, rev: i64| split_write(&world, &owner, &csrf, rev, value);
    let mut rev = 0;
    let body = write(7, rev).await;
    rev = body["rev"].as_i64().unwrap();
    let body = write(8, rev).await;
    assert_eq!(body["history"]["undo"], 1, "inside 800 ms: one step {body}");
    rev = body["rev"].as_i64().unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(
        admin_bff::layout::api::COALESCE_MS as u64 + 150,
    ))
    .await;
    let body = write(9, rev).await;
    assert_eq!(
        body["history"]["undo"], 2,
        "after the pause: a second step {body}"
    );
    let (status, undone) = call(
        &world,
        "POST",
        "/api/editor/layout/undo",
        &json!({"rev": body["rev"]}).to_string(),
        &owner,
        &csrf,
    )
    .await;
    assert_eq!(status, 200, "{undone}");
    assert_eq!(
        undone["rules"][0]["set"]["value"], 8,
        "undo goes back to the end of the first drag"
    );
    drop_database(&world.database_url).await.ok();
}

async fn split_write(world: &World, owner: &str, csrf: &str, rev: i64, value: i64) -> Value {
    let (status, body) = ops(
        world,
        owner,
        csrf,
        rev,
        "pdp.hero|split|item:03|desktop",
        vec![set(
            "pdp.hero",
            "item",
            "03",
            "desktop",
            "split",
            json!(value),
        )],
    )
    .await;
    assert_eq!(status, 200, "{body}");
    body
}
